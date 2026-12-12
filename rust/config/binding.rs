//! Keybinding parsing, XKB keymap resolution, and conflict detection matching Mango `0.19.13`.

use std::path::{Path, PathBuf};

use smithay::input::keyboard::{Keycode, Keysym, ModifiersState, XkbConfig, keysyms};
use xkbcommon::xkb;

use crate::{config::error_store::ConfigErrorStore, dispatch::DispatchAction};

/// Global XKB rules and repeat configuration (`config.xkb_rules_*`, `repeat_*`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyboardConfig {
    pub rules: String,
    pub model: String,
    pub layout: String,
    pub variant: String,
    pub options: Option<String>,
    pub repeat_rate: i32,
    pub repeat_delay: i32,
}

impl Default for KeyboardConfig {
    fn default() -> Self {
        Self {
            rules: String::new(),
            model: String::new(),
            layout: "us".to_owned(),
            variant: String::new(),
            options: None,
            repeat_rate: 25,
            repeat_delay: 600,
        }
    }
}

impl KeyboardConfig {
    /// Returns a borrowed `smithay` [`XkbConfig`] describing this keyboard setup.
    #[must_use]
    pub fn smithay_xkb_config(&self) -> XkbConfig<'_> {
        XkbConfig {
            rules: &self.rules,
            model: &self.model,
            layout: &self.layout,
            variant: &self.variant,
            options: self.options.clone(),
        }
    }

    /// Compiles an `xkb::Keymap` from these rules for binding resolution and validation.
    #[must_use]
    pub fn compile_keymap(&self) -> Option<xkb::Keymap> {
        let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        xkb::Keymap::new_from_names(
            &ctx,
            &self.rules,
            &self.model,
            &self.layout,
            &self.variant,
            self.options.clone(),
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        )
    }
}

/// Flags encoded on `bind[slrpcn]` or `[bind.<mode>.<flag>]`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BindFlags {
    pub sym: bool,
    pub lock: bool,
    pub release: bool,
    pub pass: bool,
    pub allow_conflict: bool,
    pub no_repeat: bool,
}

impl BindFlags {
    /// Parses compact flag letters from a `.conf` `bind<flags>` key suffix (`binding_parse.c:60`).
    pub fn from_conf_suffix(suffix: &str) -> Result<Self, String> {
        let mut flags = Self::default();
        for ch in suffix.chars() {
            match ch {
                's' => flags.sym = true,
                'l' => flags.lock = true,
                'r' => flags.release = true,
                'p' => flags.pass = true,
                'c' => flags.allow_conflict = true,
                'n' => flags.no_repeat = true,
                other => return Err(format!("unknown bind flag '{other}'")),
            }
        }
        Ok(flags)
    }

    /// Applies one TOML dotted sub-table flag word (`toml_parse.c:301`).
    pub fn apply_toml_word(&mut self, word: &str) -> Result<(), String> {
        match word {
            "sym" => self.sym = true,
            "lock" => self.lock = true,
            "release" => self.release = true,
            "pass" => self.pass = true,
            "conflict" => self.allow_conflict = true,
            "norepeat" => self.no_repeat = true,
            other => return Err(format!("unknown TOML bind flag '{other}'")),
        }
        Ok(())
    }
}

/// Modifier mask normalized like upstream `CLEANMASK(mask)` (`mask & ~WLR_MODIFIER_CAPS`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BindModifiers {
    pub logo: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub mod3: bool,
}

impl BindModifiers {
    /// Parses `+`-separated modifier tokens (`binding_parse.c:113`).
    pub fn parse(raw: &str) -> Result<Self, String> {
        let mut mods = Self::default();
        let mut matched = false;
        let lower = raw.to_ascii_lowercase();
        for token in lower.split('+').map(str::trim).filter(|t| !t.is_empty()) {
            if let Some(code_str) = token.strip_prefix("code:") {
                let code = code_str
                    .trim()
                    .parse::<u32>()
                    .map_err(|_| format!("invalid modifier keycode '{token}'"))?;
                match code {
                    133 | 134 => mods.logo = true,
                    37 | 105 => mods.ctrl = true,
                    50 | 62 => mods.shift = true,
                    64 | 108 => mods.alt = true,
                    _ => return Err(format!("unknown modifier keycode '{token}'")),
                }
                matched = true;
            } else {
                match token {
                    "super" | "super_l" | "super_r" => mods.logo = true,
                    "ctrl" | "ctrl_l" | "ctrl_r" => mods.ctrl = true,
                    "shift" | "shift_l" | "shift_r" => mods.shift = true,
                    "alt" | "alt_l" | "alt_r" => mods.alt = true,
                    "hyper" | "hyper_l" | "hyper_r" => mods.mod3 = true,
                    "none" => {}
                    other => return Err(format!("unknown modifier '{other}'")),
                }
                matched = true;
            }
        }
        if !matched {
            return Err(format!("empty or unknown modifier '{raw}'"));
        }
        Ok(mods)
    }

    /// Converts Smithay's [`ModifiersState`] ignoring CapsLock & NumLock.
    #[must_use]
    pub fn from_smithay(state: ModifiersState) -> Self {
        Self {
            logo: state.logo,
            ctrl: state.ctrl,
            alt: state.alt,
            shift: state.shift,
            mod3: state.iso_level5_shift,
        }
    }
}

/// Key target matched against keycode (`bind`) or keysym (`binds`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyMatch {
    Code {
        keysym: Option<Keysym>,
        keycodes: Vec<Keycode>,
    },
    Sym {
        keysym: Keysym,
        unresolved: bool,
    },
}

impl KeyMatch {
    /// Parses `code:<u32>` or case-insensitive XKB keysym name (`binding_parse.c:317`).
    pub fn parse(raw: &str, force_sym: bool) -> Result<Self, String> {
        let trimmed = raw.trim();
        if let Some(code_str) = trimmed.strip_prefix("code:") {
            let code = code_str
                .trim()
                .parse::<u32>()
                .map_err(|_| format!("invalid keycode '{trimmed}'"))?;
            if code == 0 {
                return Err(format!("invalid keycode '{trimmed}'"));
            }
            return Ok(Self::Code {
                keysym: None,
                keycodes: vec![Keycode::from(code)],
            });
        }
        let sym = xkb::keysym_from_name(trimmed, xkb::KEYSYM_CASE_INSENSITIVE);
        if sym.raw() == keysyms::KEY_NoSymbol {
            return Err(format!("unknown key '{trimmed}'"));
        }
        Ok(Self::Sym {
            keysym: sym,
            unresolved: !force_sym,
        })
    }

    /// Resolves keycodes in `primary` or `fallback` XKB keymap when not explicitly `Sym` (`binds`).
    pub fn resolve_layout(&mut self, primary: &xkb::Keymap, fallback: Option<&xkb::Keymap>) {
        let (sym, unresolved) = match self {
            Self::Sym { keysym, unresolved } if *unresolved => (*keysym, *unresolved),
            _ => return,
        };
        let mut keycodes = find_keycodes_for_keysym(primary, sym);
        if keycodes.is_empty()
            && let Some(fb) = fallback
        {
            keycodes = find_keycodes_for_keysym(fb, sym);
        }
        if !keycodes.is_empty() {
            *self = Self::Code {
                keysym: Some(sym),
                keycodes,
            };
        } else if unresolved {
            *self = Self::Sym {
                keysym: sym,
                unresolved: true,
            };
        }
    }

    /// Matches a pressed/released keycode + modified keysyms against this binding target.
    #[must_use]
    pub fn matches(&self, code: Keycode, syms: &[Keysym]) -> bool {
        match self {
            Self::Code { keycodes, .. } => keycodes.contains(&code),
            Self::Sym { keysym, .. } => {
                let target_lower = keysym_to_lower(*keysym);
                syms.iter().any(|&sym| keysym_to_lower(sym) == target_lower)
            }
        }
    }

    fn overlaps(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Sym { keysym: a, .. }, Self::Sym { keysym: b, .. }) => {
                keysym_to_lower(*a) == keysym_to_lower(*b)
            }
            (Self::Code { keycodes: a, .. }, Self::Code { keycodes: b, .. }) => {
                a.iter().any(|kc| b.contains(kc))
            }
            _ => false,
        }
    }
}

fn keysym_to_lower(sym: Keysym) -> Keysym {
    let raw = sym.raw();
    if (b'A' as u32..=b'Z' as u32).contains(&raw) {
        return Keysym::new(raw + 0x20);
    }
    let name = xkb::keysym_get_name(sym);
    let lowered = xkb::keysym_from_name(&name, xkb::KEYSYM_CASE_INSENSITIVE);
    if lowered.raw() == keysyms::KEY_NoSymbol {
        sym
    } else {
        lowered
    }
}

fn find_keycodes_for_keysym(keymap: &xkb::Keymap, sym: Keysym) -> Vec<Keycode> {
    let min_kc = keymap.min_keycode().raw();
    let max_kc = keymap.max_keycode().raw();
    let num_layouts = keymap.num_layouts();
    for layout in 0..num_layouts {
        let mut found = Vec::with_capacity(3);
        for raw_kc in min_kc..=max_kc {
            let kc = xkb::Keycode::from(raw_kc);
            let levels = keymap.num_levels_for_key(kc, layout);
            let mut matched = false;
            for level in 0..levels {
                if keymap
                    .key_get_syms_by_level(kc, layout, level)
                    .contains(&sym)
                {
                    matched = true;
                    break;
                }
            }
            if matched {
                found.push(Keycode::from(raw_kc));
                if found.len() >= 3 {
                    break;
                }
            }
        }
        if !found.is_empty() {
            return found;
        }
    }
    Vec::new()
}

/// Configured keyboard binding matching `KeyBinding` in `include/mango/config/parse.h`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct KeyBinding {
    pub(crate) mode: String,
    pub(crate) is_common_mode: bool,
    pub(crate) is_default_mode: bool,
    pub(crate) flags: BindFlags,
    pub(crate) mods: BindModifiers,
    pub(crate) key: KeyMatch,
    pub(crate) action: DispatchAction,
    pub(crate) file: Option<PathBuf>,
    pub(crate) line: usize,
}

impl KeyBinding {
    /// Returns whether this binding is active when runtime `key_mode` is `current_mode`.
    #[must_use]
    pub fn matches_mode(&self, current_mode: &str) -> bool {
        self.is_common_mode
            || (self.is_default_mode && current_mode == "default")
            || self.mode == current_mode
    }
}

/// Parses one `.conf` `bind[flags]=mod,key,func[,args...]` line (`option_defs.c:2081`).
pub(crate) fn parse_conf_key_binding(
    conf_key: &str,
    value: &str,
    active_keymode: &str,
    file: &Path,
    line: usize,
    raw_line: &str,
    errors: &mut ConfigErrorStore,
) -> Option<KeyBinding> {
    let file_str = file.to_string_lossy();
    let suffix = conf_key.strip_prefix("bind").unwrap_or("");
    let flags = match BindFlags::from_conf_suffix(suffix) {
        Ok(f) => f,
        Err(msg) => {
            errors.record_error(Some(&file_str), line, Some(raw_line), msg);
            return None;
        }
    };

    let mut parts = value.splitn(3, ',');
    let Some(raw_mod) = parts.next() else {
        errors.record_error(
            Some(&file_str),
            line,
            Some(raw_line),
            format!("malformed binding specification for key '{conf_key}'"),
        );
        return None;
    };
    let Some(raw_key) = parts.next() else {
        errors.record_error(
            Some(&file_str),
            line,
            Some(raw_line),
            format!("malformed binding specification for key '{conf_key}'"),
        );
        return None;
    };
    let Some(raw_dispatch) = parts.next() else {
        errors.record_error(
            Some(&file_str),
            line,
            Some(raw_line),
            format!("malformed binding specification for key '{conf_key}'"),
        );
        return None;
    };

    build_key_binding(
        flags,
        active_keymode,
        raw_mod.trim(),
        raw_key.trim(),
        raw_dispatch.trim(),
        file,
        line,
        raw_line,
        errors,
    )
}

/// Parses one TOML `[bind.<mode>...]` `"MOD+Key" = "func[,args...]"` entry (`toml_parse.c:467`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn parse_toml_key_binding(
    mode: &str,
    flags: BindFlags,
    key_combo: &str,
    action_value: &str,
    file: &Path,
    line: usize,
    raw_line: &str,
    errors: &mut ConfigErrorStore,
) -> Option<KeyBinding> {
    let file_str = file.to_string_lossy();
    let segs: Vec<&str> = key_combo
        .split('+')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if segs.is_empty() {
        errors.record_error(
            Some(&file_str),
            line,
            Some(raw_line),
            format!("empty TOML binding key '{key_combo}'"),
        );
        return None;
    }
    let (raw_mod, raw_key) = if segs.len() == 1 {
        ("none".to_owned(), segs[0])
    } else {
        (segs[..segs.len() - 1].join("+"), segs[segs.len() - 1])
    };

    build_key_binding(
        flags,
        mode,
        &raw_mod,
        raw_key,
        action_value.trim(),
        file,
        line,
        raw_line,
        errors,
    )
}

#[allow(clippy::too_many_arguments)]
fn build_key_binding(
    flags: BindFlags,
    mode: &str,
    raw_mod: &str,
    raw_key: &str,
    raw_dispatch: &str,
    file: &Path,
    line: usize,
    raw_line: &str,
    errors: &mut ConfigErrorStore,
) -> Option<KeyBinding> {
    let file_str = file.to_string_lossy();
    let mods = match BindModifiers::parse(raw_mod) {
        Ok(m) => m,
        Err(msg) => {
            errors.record_error(
                Some(&file_str),
                line,
                Some(raw_line),
                format!("{msg} in key binding"),
            );
            return None;
        }
    };
    let key = match KeyMatch::parse(raw_key, flags.sym) {
        Ok(k) => k,
        Err(msg) => {
            errors.record_error(
                Some(&file_str),
                line,
                Some(raw_line),
                format!("{msg} in key binding"),
            );
            return None;
        }
    };
    let (func_name, raw_args) = match raw_dispatch.split_once(',') {
        Some((f, rest)) => (f.trim(), Some(rest)),
        None => (raw_dispatch.trim(), None),
    };
    let action = match DispatchAction::parse_bind_parts(func_name, raw_args) {
        Ok(a) => a,
        Err(msg) => {
            let reason = if msg == "unknown function" {
                format!("unknown dispatch in bind: '{func_name}'")
            } else {
                format!("invalid dispatch '{func_name}' in bind: {msg}")
            };
            errors.record_error(Some(&file_str), line, Some(raw_line), reason);
            return None;
        }
    };

    Some(KeyBinding {
        mode: mode.to_owned(),
        is_common_mode: mode == "common",
        is_default_mode: mode == "default",
        flags,
        mods,
        key,
        action,
        file: Some(file.to_path_buf()),
        line,
    })
}

/// Evdev mouse button trigger for `mousebind` (`binding_parse.c:167`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MouseButton(pub u32);

impl MouseButton {
    pub const LEFT: Self = Self(272);
    pub const RIGHT: Self = Self(273);
    pub const MIDDLE: Self = Self(274);
    pub const SIDE: Self = Self(275);
    pub const EXTRA: Self = Self(276);
    pub const FORWARD: Self = Self(277);
    pub const BACK: Self = Self(278);
    pub const TASK: Self = Self(279);

    pub fn parse(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        let lower = trimmed.to_ascii_lowercase();
        match lower.as_str() {
            "btn_left" | "left" => Ok(Self::LEFT),
            "btn_right" | "right" => Ok(Self::RIGHT),
            "btn_middle" | "middle" => Ok(Self::MIDDLE),
            "btn_side" | "side" => Ok(Self::SIDE),
            "btn_extra" | "extra" => Ok(Self::EXTRA),
            "btn_forward" | "forward" => Ok(Self::FORWARD),
            "btn_back" | "back" => Ok(Self::BACK),
            "btn_task" | "task" => Ok(Self::TASK),
            _ => {
                let code_str = lower.strip_prefix("code:").unwrap_or(&lower);
                let code = code_str
                    .trim()
                    .parse::<u32>()
                    .map_err(|_| format!("unknown mouse button '{trimmed}'"))?;
                if code == 0 {
                    return Err(format!("invalid mouse button '{trimmed}'"));
                }
                Ok(Self(code))
            }
        }
    }
}

/// Pointer scroll axis direction for `axisbind` (`binding_parse.c:195`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AxisDirection {
    Up,
    Down,
    Left,
    Right,
}

impl AxisDirection {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "up" => Ok(Self::Up),
            "down" => Ok(Self::Down),
            "left" => Ok(Self::Left),
            "right" => Ok(Self::Right),
            other => Err(format!("unknown axis direction '{other}'")),
        }
    }
}

/// Trackpad swipe direction for `gesturebind` (`binding_parse.c:220`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GestureDirection {
    Up,
    Down,
    Left,
    Right,
}

impl GestureDirection {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "up" => Ok(Self::Up),
            "down" => Ok(Self::Down),
            "left" => Ok(Self::Left),
            "right" => Ok(Self::Right),
            other => Err(format!("unknown gesture direction '{other}'")),
        }
    }
}

/// Lid/tablet switch trigger for `switchbind` (`binding_parse.c:248`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SwitchEventKind {
    Fold,
    Unfold,
}

impl SwitchEventKind {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "fold" | "on" | "close" => Ok(Self::Fold),
            "unfold" | "off" | "open" => Ok(Self::Unfold),
            other => Err(format!("unknown switch event '{other}'")),
        }
    }
}

/// Configured mouse button binding (`mousebind`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MouseBinding {
    pub(crate) mode: String,
    pub(crate) is_common_mode: bool,
    pub(crate) is_default_mode: bool,
    pub(crate) mods: BindModifiers,
    pub(crate) button: MouseButton,
    pub(crate) action: DispatchAction,
    pub(crate) file: Option<PathBuf>,
    pub(crate) line: usize,
}

impl MouseBinding {
    #[must_use]
    pub fn matches_mode(&self, current_mode: &str) -> bool {
        self.is_common_mode
            || (self.is_default_mode && current_mode == "default")
            || self.mode == current_mode
    }
}

/// Configured scroll axis binding (`axisbind`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AxisBinding {
    pub(crate) mode: String,
    pub(crate) is_common_mode: bool,
    pub(crate) is_default_mode: bool,
    pub(crate) mods: BindModifiers,
    pub(crate) direction: AxisDirection,
    pub(crate) action: DispatchAction,
    pub(crate) file: Option<PathBuf>,
    pub(crate) line: usize,
}

impl AxisBinding {
    #[must_use]
    pub fn matches_mode(&self, current_mode: &str) -> bool {
        self.is_common_mode
            || (self.is_default_mode && current_mode == "default")
            || self.mode == current_mode
    }
}

/// Configured multi-finger trackpad swipe binding (`gesturebind`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct GestureBinding {
    pub(crate) mode: String,
    pub(crate) is_common_mode: bool,
    pub(crate) is_default_mode: bool,
    pub(crate) mods: BindModifiers,
    pub(crate) direction: GestureDirection,
    pub(crate) fingers: u32,
    pub(crate) action: DispatchAction,
    pub(crate) file: Option<PathBuf>,
    pub(crate) line: usize,
}

impl GestureBinding {
    #[must_use]
    pub fn matches_mode(&self, current_mode: &str) -> bool {
        self.is_common_mode
            || (self.is_default_mode && current_mode == "default")
            || self.mode == current_mode
    }
}

/// Configured hardware switch binding (`switchbind`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SwitchBinding {
    pub(crate) mode: String,
    pub(crate) is_common_mode: bool,
    pub(crate) is_default_mode: bool,
    pub(crate) event: SwitchEventKind,
    pub(crate) action: DispatchAction,
    pub(crate) file: Option<PathBuf>,
    pub(crate) line: usize,
}

impl SwitchBinding {
    #[must_use]
    pub fn matches_mode(&self, current_mode: &str) -> bool {
        self.is_common_mode
            || (self.is_default_mode && current_mode == "default")
            || self.mode == current_mode
    }
}

/// Parsed non-keyboard binding returned by [`parse_non_key_binding`].
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ParsedNonKeyBinding {
    Mouse(MouseBinding),
    Axis(AxisBinding),
    Gesture(GestureBinding),
    Switch(SwitchBinding),
}

impl ParsedNonKeyBinding {
    pub(crate) fn action(&self) -> &DispatchAction {
        match self {
            Self::Mouse(b) => &b.action,
            Self::Axis(b) => &b.action,
            Self::Gesture(b) => &b.action,
            Self::Switch(b) => &b.action,
        }
    }
}

/// Parses and validates `mousebind`/`axisbind`/`switchbind`/`gesturebind` into runtime bindings.
#[allow(clippy::too_many_arguments)]
pub(crate) fn parse_non_key_binding(
    base_kind: &str,
    mode: &str,
    raw_value: &str,
    file: &Path,
    line: usize,
    raw_line: &str,
    errors: &mut ConfigErrorStore,
) -> Option<ParsedNonKeyBinding> {
    let file_str = file.to_string_lossy();
    let (mod_str, rest_after_mod) = match base_kind {
        "switchbind" => ("none", raw_value),
        _ => {
            let Some((m, r)) = raw_value.split_once(',') else {
                errors.record_error(
                    Some(&file_str),
                    line,
                    Some(raw_line),
                    format!("malformed {base_kind} specification '{raw_value}'"),
                );
                return None;
            };
            (m.trim(), r)
        }
    };

    let mods = match BindModifiers::parse(mod_str) {
        Ok(m) => m,
        Err(msg) => {
            errors.record_error(
                Some(&file_str),
                line,
                Some(raw_line),
                format!("{msg} in {base_kind}"),
            );
            return None;
        }
    };

    let parse_action =
        |dispatch_str: &str, errors: &mut ConfigErrorStore| -> Option<DispatchAction> {
            let (func_name, raw_args) = match dispatch_str.split_once(',') {
                Some((f, r)) => (f.trim(), Some(r)),
                None => (dispatch_str.trim(), None),
            };
            match DispatchAction::parse_bind_parts(func_name, raw_args) {
                Ok(action) => Some(action),
                Err(msg) => {
                    errors.record_error(
                        Some(&file_str),
                        line,
                        Some(raw_line),
                        format!("invalid dispatch '{func_name}' in {base_kind}: {msg}"),
                    );
                    None
                }
            }
        };

    let is_common_mode = mode == "common";
    let is_default_mode = mode == "default";

    match base_kind {
        "mousebind" => {
            let Some((trigger, d)) = rest_after_mod.split_once(',') else {
                errors.record_error(
                    Some(&file_str),
                    line,
                    Some(raw_line),
                    format!("malformed mousebind specification '{raw_value}'"),
                );
                return None;
            };
            let button = match MouseButton::parse(trigger) {
                Ok(btn) => btn,
                Err(msg) => {
                    errors.record_error(Some(&file_str), line, Some(raw_line), msg);
                    return None;
                }
            };
            let action = parse_action(d.trim(), errors)?;
            Some(ParsedNonKeyBinding::Mouse(MouseBinding {
                mode: mode.to_owned(),
                is_common_mode,
                is_default_mode,
                mods,
                button,
                action,
                file: Some(file.to_path_buf()),
                line,
            }))
        }
        "axisbind" => {
            let Some((trigger, d)) = rest_after_mod.split_once(',') else {
                errors.record_error(
                    Some(&file_str),
                    line,
                    Some(raw_line),
                    format!("malformed axisbind specification '{raw_value}'"),
                );
                return None;
            };
            let direction = match AxisDirection::parse(trigger) {
                Ok(dir) => dir,
                Err(msg) => {
                    errors.record_error(Some(&file_str), line, Some(raw_line), msg);
                    return None;
                }
            };
            let action = parse_action(d.trim(), errors)?;
            Some(ParsedNonKeyBinding::Axis(AxisBinding {
                mode: mode.to_owned(),
                is_common_mode,
                is_default_mode,
                mods,
                direction,
                action,
                file: Some(file.to_path_buf()),
                line,
            }))
        }
        "switchbind" => {
            let Some((trigger, d)) = rest_after_mod.split_once(',') else {
                errors.record_error(
                    Some(&file_str),
                    line,
                    Some(raw_line),
                    format!("malformed switchbind specification '{raw_value}'"),
                );
                return None;
            };
            let event = match SwitchEventKind::parse(trigger) {
                Ok(ev) => ev,
                Err(msg) => {
                    errors.record_error(Some(&file_str), line, Some(raw_line), msg);
                    return None;
                }
            };
            let action = parse_action(d.trim(), errors)?;
            Some(ParsedNonKeyBinding::Switch(SwitchBinding {
                mode: mode.to_owned(),
                is_common_mode,
                is_default_mode,
                event,
                action,
                file: Some(file.to_path_buf()),
                line,
            }))
        }
        "gesturebind" => {
            let mut parts = rest_after_mod.splitn(3, ',');
            let (Some(dir_raw), Some(fingers_raw), Some(d)) =
                (parts.next(), parts.next(), parts.next())
            else {
                errors.record_error(
                    Some(&file_str),
                    line,
                    Some(raw_line),
                    format!("malformed gesturebind specification '{raw_value}'"),
                );
                return None;
            };
            let direction = match GestureDirection::parse(dir_raw) {
                Ok(dir) => dir,
                Err(msg) => {
                    errors.record_error(Some(&file_str), line, Some(raw_line), msg);
                    return None;
                }
            };
            let fingers = match fingers_raw.trim().parse::<u32>() {
                Ok(n) if (2..=10).contains(&n) => n,
                _ => {
                    errors.record_error(
                        Some(&file_str),
                        line,
                        Some(raw_line),
                        format!("invalid gesture finger count in '{raw_value}'"),
                    );
                    return None;
                }
            };
            let action = parse_action(d.trim(), errors)?;
            Some(ParsedNonKeyBinding::Gesture(GestureBinding {
                mode: mode.to_owned(),
                is_common_mode,
                is_default_mode,
                mods,
                direction,
                fingers,
                action,
                file: Some(file.to_path_buf()),
                line,
            }))
        }
        _ => None,
    }
}

/// Resolves binding keycodes against the configured XKB keymap and flags conflicts (`load.c:423-427`).
pub(crate) fn resolve_and_check_conflicts(
    bindings: &mut [KeyBinding],
    keyboard: &KeyboardConfig,
    errors: &mut ConfigErrorStore,
) {
    let fallback_keymap = KeyboardConfig {
        layout: "us".to_owned(),
        ..Default::default()
    }
    .compile_keymap();

    let configured_keymap = keyboard.compile_keymap();
    if configured_keymap.is_none() {
        errors.record_error(
            None,
            0,
            None,
            format!(
                "invalid xkb_rules_* layout (rules='{}', model='{}', layout='{}', variant='{}')",
                keyboard.rules, keyboard.model, keyboard.layout, keyboard.variant
            ),
        );
    }

    if let Some(primary) = configured_keymap.as_ref().or(fallback_keymap.as_ref()) {
        for binding in bindings.iter_mut() {
            binding
                .key
                .resolve_layout(primary, fallback_keymap.as_ref());
        }
    }

    for i in 0..bindings.len() {
        if bindings[i].line == 0 {
            continue;
        }
        for j in (i + 1)..bindings.len() {
            if bindings[j].line == 0 {
                continue;
            }
            let a = &bindings[i];
            let b = &bindings[j];
            if a.mods != b.mods || !a.key.overlaps(&b.key) {
                continue;
            }
            let mode_overlap = a.mode == b.mode || a.is_common_mode || b.is_common_mode;
            let allow_conflict = a.flags.allow_conflict && b.flags.allow_conflict;
            if mode_overlap && !allow_conflict {
                let mode_label = if a.is_common_mode || b.is_common_mode {
                    "common"
                } else {
                    a.mode.as_str()
                };
                let first_loc = match (&a.file, a.line) {
                    (Some(path), line) => format!("{}:{}", path.display(), line),
                    (None, _) => "(built-in)".to_owned(),
                };
                errors.record_error(
                    b.file.as_deref().and_then(|p| p.to_str()),
                    b.line,
                    None,
                    format!("key binding conflict in keymode '{mode_label}' with {first_loc}"),
                );
            }
        }
    }
}

/// Built-in VT switching bindings appended after user keybindings (`load.c:67`).
#[must_use]
pub(crate) fn default_vt_bindings() -> Vec<KeyBinding> {
    let ctrl_alt = BindModifiers {
        ctrl: true,
        alt: true,
        ..Default::default()
    };
    let flags = BindFlags {
        sym: true,
        lock: true,
        ..Default::default()
    };
    let mut out = Vec::with_capacity(12);
    for vt in 1..=12u32 {
        out.push(KeyBinding {
            mode: "common".to_owned(),
            is_common_mode: true,
            is_default_mode: false,
            flags,
            mods: ctrl_alt,
            key: KeyMatch::Sym {
                keysym: Keysym::new(keysyms::KEY_XF86Switch_VT_1 + (vt - 1)),
                unresolved: false,
            },
            action: DispatchAction::ChangeVt(vt as i32),
            file: None,
            line: 0,
        });
    }
    out
}
