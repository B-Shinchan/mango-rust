//! Shared command dispatcher and child-process launcher matching Mango `0.19.13`.

use std::{
    env,
    ffi::OsStr,
    io,
    os::fd::AsFd,
    path::Path,
    process::{Command, Stdio},
};

use tracing::error;

use crate::{
    common::types::{Direction, MAX_TAGS},
    common::util::expand_tilde,
    layout::{Layout, dwindle::SplitDirectionMode, scroll::StackDirection},
    output_navigation::{MonitorTarget, cardinal_direction},
    tags::{TagDirection, TagSet},
    window_state::{AxisChange, Presentation},
};

/// Interactive pointer drag mode for `moveresize` (`curmove` / `curresize`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MoveResizeMode {
    CurMove,
    CurResize,
}

/// Dispatch actions shared between configured keybindings (`binding_parse.c`) and IPC (`ipc.c`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum DispatchAction {
    View(TagSet, bool),
    ComboView(TagSet),
    ViewAdjacent(TagDirection, bool),
    ViewInsert(bool),
    Retag(TagSet, bool),
    RetagSilent(TagSet),
    TagAdjacent(TagDirection),
    ViewCrossMonitor(TagSet, MonitorTarget),
    TagCrossMonitor(TagSet, MonitorTarget),
    Layout(Layout),
    SwitchLayout,
    Zoom,
    ExchangeClient(Direction),
    ExchangeStackClient(bool),
    MoveClient(Direction),
    CenterWin,
    FocusId(u64),
    FocusLast,
    FocusStack(bool),
    ResizeWin(AxisChange, AxisChange),
    MoveWin(AxisChange, AxisChange),
    MoveResize(MoveResizeMode),
    ToggleFloating,
    ToggleAllFloating,
    Minimize,
    RestoreMinimized,
    ToggleScratchpad,
    FocusDirection(Direction),
    FocusMonitor(MonitorTarget),
    SendToMonitor(MonitorTarget, bool),
    MasterFactor(f32),
    MasterCount(i32),
    SetProportion(f32),
    SwitchProportionPreset,
    ScrollerStack(StackDirection),
    DwindleSplitDir(SplitDirectionMode),
    DwindleToggleCurrentSplit,
    Close,
    SmartClose,
    TogglePresentation(Presentation),
    ToggleRenderBorder,
    SwitchKeyboardLayout,
    AdjustGaps(i32, i32, i32, i32),
    ToggleGaps,
    ResetGaps,
    ReloadConfig(Option<String>),
    SetOption(String, String),
    Spawn(String, bool),
    SpawnOnEmpty(String, TagSet),
    SetKeyMode(String),
    ChangeVt(i32),
    Quit,
    /// Recognized upstream dispatch function whose target WM subsystem is still pending.
    Unimplemented(&'static str),
}

/// Known upstream `parse_func_name` verbs whose runtime WM subsystem is pending in this port.
const PENDING_UPSTREAM_ACTIONS: &[&str] = &[
    "overcircle",
    "groupfocus",
    "focus_window_or_workspace",
    "groupjoin",
    "groupleave",
    "toggleglobal",
    "togglehdr",
    "toggleoverview",
    "enteroverview",
    "leaveoverview",
    "toggleworkspaceoverview",
    "enterworkspaceoverview",
    "leaveworkspaceoverview",
    "togglejump",
    "switcher",
    "toggle_trackpad_enable",
    "togglefakefullscreen",
    "toggleoverlay",
    "togglegroupbar",
    "create_virtual_output",
    "destroy_all_virtual_output",
    "smartmovewin",
    "smartresizewin",
    "toggle_named_scratchpad",
    "toggle_special_tag",
    "tag_special_tag",
    "tag_special_silent",
    "disable_monitor",
    "enable_monitor",
    "toggle_monitor",
    "sleep_monitor",
    "wakeup_monitor",
    "sleep_toggle_monitor",
];

fn split_trailing_client_target(rest: &str) -> Result<(&str, Option<u64>), &'static str> {
    let trimmed = rest.trim();
    if let Some((before, suffix)) = trimmed.rsplit_once(|c: char| c.is_ascii_whitespace())
        && let Some(id_str) = suffix.trim().strip_prefix("client,")
    {
        let id = id_str
            .trim()
            .parse::<u64>()
            .map_err(|_| "invalid client id")?;
        return Ok((before.trim(), Some(id)));
    }
    Ok((trimmed, None))
}

fn parse_tags_arg(s: &str) -> Result<TagSet, &'static str> {
    if s.trim() == "0" {
        Ok(TagSet::all(MAX_TAGS))
    } else {
        TagSet::parse(s).ok_or("invalid tags")
    }
}

fn check_optional_int(value: Option<&str>) -> Result<(), &'static str> {
    match value.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(()),
        Some(v) => v
            .parse::<i32>()
            .map(|_| ())
            .map_err(|_| "invalid optional argument"),
    }
}

impl DispatchAction {
    /// Returns the upstream action name if this action references a still-unimplemented WM subsystem.
    #[must_use]
    pub(crate) fn unimplemented_name(&self) -> Option<&'static str> {
        match self {
            Self::Unimplemented(name) => Some(name),
            _ => None,
        }
    }

    /// Parses one keybinding/config dispatch string (`<func>[,args...]`).
    pub(crate) fn parse_bind_parts(
        func_name: &str,
        raw_args: Option<&str>,
    ) -> Result<Self, &'static str> {
        let func = func_name.trim();
        if func.is_empty() {
            return Err("unknown function");
        }
        if let Some(&pending) = PENDING_UPSTREAM_ACTIONS.iter().find(|&&name| name == func) {
            return Ok(Self::Unimplemented(pending));
        }

        match func {
            "spawn" | "spawn_shell" => {
                let cmd = raw_args.unwrap_or("").trim();
                if cmd.is_empty() {
                    return Err("unknown function");
                }
                if func == "spawn" {
                    let _ = split_spawn_words(cmd, &[]).map_err(|_| "invalid spawn quoting")?;
                }
                Ok(Self::Spawn(cmd.to_owned(), func == "spawn_shell"))
            }
            "spawn_on_empty" => {
                let rest = raw_args.unwrap_or("").trim();
                let (cmd, tags_str) = rest.rsplit_once(',').ok_or("unknown function")?;
                let cmd = cmd.trim();
                if cmd.is_empty() {
                    return Err("unknown function");
                }
                Ok(Self::SpawnOnEmpty(
                    cmd.to_owned(),
                    parse_tags_arg(tags_str.trim())?,
                ))
            }
            "setoption" => {
                let rest = raw_args.unwrap_or("");
                let (key, value) = rest.split_once(',').ok_or("unknown function")?;
                Ok(Self::SetOption(
                    key.trim().to_owned(),
                    value.trim().to_owned(),
                ))
            }
            "load_config_file" => {
                let path = raw_args.unwrap_or("").trim();
                if path.is_empty() {
                    return Err("unknown function");
                }
                Ok(Self::ReloadConfig(Some(path.to_owned())))
            }
            "setkeymode" => {
                let mode = raw_args.unwrap_or("").trim();
                if mode.is_empty() {
                    return Err("invalid keymode");
                }
                Ok(Self::SetKeyMode(mode.to_owned()))
            }
            _ => {
                let mut tokens = vec![func];
                if let Some(args) = raw_args {
                    tokens.extend(args.split(',').map(str::trim));
                }
                while tokens.len() > 1 && tokens.last().is_some_and(|s| s.is_empty()) {
                    tokens.pop();
                }
                Self::parse_tokens(&tokens)
            }
        }
    }

    /// Parses one IPC dispatch body (`<func>[,args...] [client,<id>]`), rejecting unimplemented actions.
    pub(crate) fn parse_ipc_dispatch(
        raw_dispatch: &str,
    ) -> Result<(Self, Option<u64>), &'static str> {
        let (body, mut target_client) = split_trailing_client_target(raw_dispatch)?;
        if let Some((verb, arguments)) = body.split_once(',') {
            let verb = verb.trim();
            match verb {
                "spawn" | "spawn_shell" | "spawn_on_empty" | "setoption" | "load_config_file"
                | "setkeymode" => {
                    let action = Self::parse_bind_parts(verb, Some(arguments))?;
                    return if matches!(action, Self::Unimplemented(_)) {
                        Err("unknown function")
                    } else {
                        Ok((action, target_client))
                    };
                }
                "focusmon" | "tagmon" | "viewcrossmon" | "tagcrossmon" => {
                    let mut fields = vec![verb];
                    fields.extend(
                        arguments
                            .split(',')
                            .map(str::trim)
                            .filter(|field| !field.is_empty()),
                    );
                    if target_client.is_none()
                        && let [rest @ .., "client", id_str] = fields.as_slice()
                    {
                        target_client = Some(id_str.parse().map_err(|_| "invalid client id")?);
                        return Self::parse_tokens(rest).map(|a| (a, target_client));
                    }
                    return Self::parse_tokens(&fields).map(|a| (a, target_client));
                }
                _ => {}
            }
        }
        let tokens: Vec<_> = body
            .split(|ch: char| ch == ',' || ch.is_ascii_whitespace())
            .filter(|token| !token.is_empty())
            .collect();
        let slice = if target_client.is_none()
            && let [rest @ .., "client", id_str] = tokens.as_slice()
        {
            target_client = Some(id_str.parse().map_err(|_| "invalid client id")?);
            rest
        } else {
            tokens.as_slice()
        };
        Self::parse_tokens(slice).map(|action| (action, target_client))
    }

    fn parse_tokens(tokens: &[&str]) -> Result<Self, &'static str> {
        Ok(match tokens {
            ["view", tags] => Self::View(parse_tags_arg(tags)?, false),
            ["view", tags, flag] => {
                check_optional_int(Some(flag))?;
                Self::View(parse_tags_arg(tags)?, false)
            }
            ["toggleview", tags] => Self::View(parse_tags_arg(tags)?, true),
            ["comboview", tags] => Self::ComboView(parse_tags_arg(tags)?),
            ["tag", tags] => Self::Retag(parse_tags_arg(tags)?, false),
            ["tag", tags, flag] => {
                check_optional_int(Some(flag))?;
                Self::Retag(parse_tags_arg(tags)?, false)
            }
            ["toggletag", tags] => Self::Retag(parse_tags_arg(tags)?, true),
            ["tagsilent", tags] => Self::RetagSilent(parse_tags_arg(tags)?),
            ["viewtoleft"] => Self::ViewAdjacent(TagDirection::Previous, false),
            ["viewtoleft", flag] => {
                check_optional_int(Some(flag))?;
                Self::ViewAdjacent(TagDirection::Previous, false)
            }
            ["viewtoright"] => Self::ViewAdjacent(TagDirection::Next, false),
            ["viewtoright", flag] => {
                check_optional_int(Some(flag))?;
                Self::ViewAdjacent(TagDirection::Next, false)
            }
            ["viewtoleft_have_client" | "viewprev_have_client"] => {
                Self::ViewAdjacent(TagDirection::Previous, true)
            }
            ["viewtoleft_have_client" | "viewprev_have_client", flag] => {
                check_optional_int(Some(flag))?;
                Self::ViewAdjacent(TagDirection::Previous, true)
            }
            ["viewtoright_have_client" | "viewnext_have_client"] => {
                Self::ViewAdjacent(TagDirection::Next, true)
            }
            ["viewtoright_have_client" | "viewnext_have_client", flag] => {
                check_optional_int(Some(flag))?;
                Self::ViewAdjacent(TagDirection::Next, true)
            }
            ["tagtoleft"] => Self::TagAdjacent(TagDirection::Previous),
            ["tagtoleft", flag] => {
                check_optional_int(Some(flag))?;
                Self::TagAdjacent(TagDirection::Previous)
            }
            ["tagtoright"] => Self::TagAdjacent(TagDirection::Next),
            ["tagtoright", flag] => {
                check_optional_int(Some(flag))?;
                Self::TagAdjacent(TagDirection::Next)
            }
            ["view_insert", dir] => {
                let next = match dir.to_ascii_lowercase().as_str() {
                    "next" | "right" | "1" | "+1" => true,
                    "prev" | "previous" | "left" | "0" | "-1" => false,
                    _ => return Err("invalid view_insert direction"),
                };
                Self::ViewInsert(next)
            }
            ["view_insert"] => Self::ViewInsert(true),
            ["viewcrossmon", tags, target] => {
                Self::ViewCrossMonitor(parse_tags_arg(tags)?, MonitorTarget::parse(target)?)
            }
            ["tagcrossmon", tags, target] => {
                Self::TagCrossMonitor(parse_tags_arg(tags)?, MonitorTarget::parse(target)?)
            }
            ["setlayout", name] => {
                Self::Layout(Layout::from_name(name).ok_or("unsupported layout")?)
            }
            ["switch_layout"] => Self::SwitchLayout,
            ["switch_layout", flag] => {
                check_optional_int(Some(flag))?;
                Self::SwitchLayout
            }
            ["zoom"] => Self::Zoom,
            ["zoom", flag] => {
                check_optional_int(Some(flag))?;
                Self::Zoom
            }
            ["exchange_client", direction] => Self::ExchangeClient(
                cardinal_direction(direction).ok_or("invalid exchange direction")?,
            ),
            ["exchange_stack_client", direction] => {
                Self::ExchangeStackClient(!direction.eq_ignore_ascii_case("next"))
            }
            ["exchange_stack_client"] => Self::ExchangeStackClient(false),
            ["move_client", direction] => Self::MoveClient(
                cardinal_direction(direction).ok_or("invalid move_client direction")?,
            ),
            ["centerwin"] => Self::CenterWin,
            ["centerwin", flag] => {
                check_optional_int(Some(flag))?;
                Self::CenterWin
            }
            ["focusid", id] => Self::FocusId(id.parse().map_err(|_| "invalid client id")?),
            ["focuslast"] => Self::FocusLast,
            ["focuslast", flag] => {
                check_optional_int(Some(flag))?;
                Self::FocusLast
            }
            ["focusstack", direction] => {
                if direction.eq_ignore_ascii_case("next") {
                    Self::FocusStack(false)
                } else if direction.eq_ignore_ascii_case("prev")
                    || direction.eq_ignore_ascii_case("previous")
                {
                    Self::FocusStack(true)
                } else {
                    return Err("invalid focus direction");
                }
            }
            ["focusstack"] => Self::FocusStack(true),
            ["resizewin", width, height] => {
                Self::ResizeWin(AxisChange::parse(width)?, AxisChange::parse(height)?)
            }
            ["resizewin", width] => {
                Self::ResizeWin(AxisChange::parse(width)?, AxisChange::Relative(0))
            }
            ["movewin", x, y] => Self::MoveWin(AxisChange::parse(x)?, AxisChange::parse(y)?),
            ["movewin", x] => Self::MoveWin(AxisChange::parse(x)?, AxisChange::Relative(0)),
            ["moveresize", mode] => match mode.to_ascii_lowercase().as_str() {
                "curmove" | "move" => Self::MoveResize(MoveResizeMode::CurMove),
                "curresize" | "resize" => Self::MoveResize(MoveResizeMode::CurResize),
                _ => return Err("invalid moveresize mode"),
            },
            ["toggle_render_border"] => Self::ToggleRenderBorder,
            ["toggle_render_border", flag] => {
                check_optional_int(Some(flag))?;
                Self::ToggleRenderBorder
            }
            ["switch_keyboard_layout"] => Self::SwitchKeyboardLayout,
            ["switch_keyboard_layout", flag] => {
                check_optional_int(Some(flag))?;
                Self::SwitchKeyboardLayout
            }
            ["togglefloating"] => Self::ToggleFloating,
            ["togglefloating", flag] => {
                check_optional_int(Some(flag))?;
                Self::ToggleFloating
            }
            ["toggle_all_floating"] => Self::ToggleAllFloating,
            ["minimized"] => Self::Minimize,
            ["minimized", flag] => {
                check_optional_int(Some(flag))?;
                Self::Minimize
            }
            ["restore_minimized"] => Self::RestoreMinimized,
            ["restore_minimized", flag] => {
                check_optional_int(Some(flag))?;
                Self::RestoreMinimized
            }
            ["toggle_scratchpad"] => Self::ToggleScratchpad,
            ["focusdir", direction] => Self::FocusDirection(
                cardinal_direction(direction).ok_or("invalid focus direction")?,
            ),
            ["focusmon", target] => Self::FocusMonitor(MonitorTarget::parse(target)?),
            ["tagmon", target] | ["tagmon", target, "0"] => {
                Self::SendToMonitor(MonitorTarget::parse(target)?, false)
            }
            ["tagmon", target, "1"] => Self::SendToMonitor(MonitorTarget::parse(target)?, true),
            ["setmfact", adjustment] => {
                let value: f32 = adjustment.parse().map_err(|_| "invalid master factor")?;
                if !value.is_finite() {
                    return Err("invalid master factor");
                }
                Self::MasterFactor(value)
            }
            ["incnmaster", adjustment] => {
                Self::MasterCount(adjustment.parse().map_err(|_| "invalid master count")?)
            }
            ["set_proportion", proportion] => {
                let p = proportion
                    .parse::<f32>()
                    .map_err(|_| "invalid proportion")?;
                if !p.is_finite() {
                    return Err("invalid proportion");
                }
                Self::SetProportion(p)
            }
            ["switch_proportion_preset"] => Self::SwitchProportionPreset,
            ["switch_proportion_preset", dir] => {
                if dir.eq_ignore_ascii_case("next") || dir.eq_ignore_ascii_case("prev") {
                    Self::SwitchProportionPreset
                } else {
                    check_optional_int(Some(dir))?;
                    Self::SwitchProportionPreset
                }
            }
            ["scroller_stack", direction] => {
                let dir = match direction.to_ascii_lowercase().as_str() {
                    "left" => StackDirection::Left,
                    "right" => StackDirection::Right,
                    "up" => StackDirection::Up,
                    "down" => StackDirection::Down,
                    _ => return Err("invalid stack direction"),
                };
                Self::ScrollerStack(dir)
            }
            ["dwindle_toggle_split_direction"] => Self::DwindleSplitDir(SplitDirectionMode::Toggle),
            ["dwindle_split_horizontal"] => Self::DwindleSplitDir(SplitDirectionMode::Horizontal),
            ["dwindle_split_vertical"] => Self::DwindleSplitDir(SplitDirectionMode::Vertical),
            ["dwindle_toggle_current_split"] => Self::DwindleToggleCurrentSplit,
            ["killclient"] => Self::Close,
            ["killclient", flag] => {
                check_optional_int(Some(flag))?;
                Self::Close
            }
            ["smartkillclient"] => Self::SmartClose,
            ["togglefullscreen"] => Self::TogglePresentation(Presentation::Fullscreen),
            ["togglefullscreen", flag] => {
                check_optional_int(Some(flag))?;
                Self::TogglePresentation(Presentation::Fullscreen)
            }
            ["togglemaximizescreen"] => Self::TogglePresentation(Presentation::Maximized),
            ["togglemaximizescreen", flag] => {
                check_optional_int(Some(flag))?;
                Self::TogglePresentation(Presentation::Maximized)
            }
            [
                verb @ ("incgaps" | "incigaps" | "incogaps" | "incihgaps" | "incivgaps"
                | "incohgaps" | "incovgaps"),
                delta,
            ] => {
                let d: i32 = delta.parse().map_err(|_| "invalid gap delta")?;
                match *verb {
                    "incgaps" => Self::AdjustGaps(d, d, d, d),
                    "incigaps" => Self::AdjustGaps(0, 0, d, d),
                    "incogaps" => Self::AdjustGaps(d, d, 0, 0),
                    "incihgaps" => Self::AdjustGaps(0, 0, d, 0),
                    "incivgaps" => Self::AdjustGaps(0, 0, 0, d),
                    "incohgaps" => Self::AdjustGaps(d, 0, 0, 0),
                    _ => Self::AdjustGaps(0, d, 0, 0),
                }
            }
            ["togglegaps"] => Self::ToggleGaps,
            ["reset_gaps"] => Self::ResetGaps,
            ["reload_config"] => Self::ReloadConfig(None),
            ["quit"] => Self::Quit,
            ["quit", flag] => {
                check_optional_int(Some(flag))?;
                Self::Quit
            }
            ["setkeymode", mode] => Self::SetKeyMode((*mode).to_owned()),
            ["chvt", vt] => {
                let vt = vt.parse::<i32>().map_err(|_| "invalid vt number")?;
                if vt <= 0 {
                    return Err("invalid vt number");
                }
                Self::ChangeVt(vt)
            }
            _ => return Err("unknown function"),
        })
    }
}

/// Safe POSIX-like word splitting (`spawn` uses direct `exec`, without invoking `/bin/sh`).
///
/// Handles single quotes, double quotes, backslash escapes, leading `~/` expansion, and `$VAR` /
/// `${VAR}` expansion from `extra_env` followed by process env. Unclosed quotes or trailing
/// backslashes fail validation early.
pub(crate) fn split_spawn_words(
    raw: &str,
    extra_env: &[(String, String)],
) -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut in_word = false;
    let mut chars = raw.chars().peekable();

    while let Some(ch) = chars.next() {
        match ch {
            c if c.is_whitespace() => {
                if in_word {
                    words.push(std::mem::take(&mut current));
                    in_word = false;
                }
            }
            '\'' => {
                in_word = true;
                let mut closed = false;
                for inner in chars.by_ref() {
                    if inner == '\'' {
                        closed = true;
                        break;
                    }
                    current.push(inner);
                }
                if !closed {
                    return Err("unclosed single quote in spawn command".to_owned());
                }
            }
            '"' => {
                in_word = true;
                let mut closed = false;
                while let Some(inner) = chars.next() {
                    match inner {
                        '"' => {
                            closed = true;
                            break;
                        }
                        '\\' => {
                            let Some(esc) = chars.next() else {
                                return Err("unclosed double quote in spawn command".to_owned());
                            };
                            if matches!(esc, '"' | '\\' | '$') {
                                current.push(esc);
                            } else {
                                current.push('\\');
                                current.push(esc);
                            }
                        }
                        '$' => expand_shell_var(&mut chars, &mut current, extra_env),
                        other => current.push(other),
                    }
                }
                if !closed {
                    return Err("unclosed double quote in spawn command".to_owned());
                }
            }
            '\\' => {
                in_word = true;
                let Some(esc) = chars.next() else {
                    return Err("trailing backslash in spawn command".to_owned());
                };
                current.push(esc);
            }
            '~' if !in_word && chars.peek().is_none_or(|&c| c == '/' || c.is_whitespace()) => {
                in_word = true;
                if let Some(rest_slash) = chars.peek().copied().filter(|&c| c == '/') {
                    chars.next();
                    current.push_str(&lookup_var("HOME", extra_env).unwrap_or_default());
                    current.push(rest_slash);
                } else {
                    current.push_str(&lookup_var("HOME", extra_env).unwrap_or("~".to_owned()));
                }
            }
            '$' => {
                in_word = true;
                expand_shell_var(&mut chars, &mut current, extra_env);
            }
            other => {
                in_word = true;
                current.push(other);
            }
        }
    }

    if in_word {
        words.push(current);
    }
    if words.is_empty() {
        return Err("empty command in spawn".to_owned());
    }
    Ok(words)
}

fn expand_shell_var(
    chars: &mut std::iter::Peekable<std::str::Chars<'_>>,
    out: &mut String,
    extra_env: &[(String, String)],
) {
    match chars.peek().copied() {
        Some('{') => {
            chars.next();
            let mut name = String::new();
            let mut closed = false;
            for ch in chars.by_ref() {
                if ch == '}' {
                    closed = true;
                    break;
                }
                name.push(ch);
            }
            if !closed {
                out.push_str("${");
                out.push_str(&name);
                return;
            }
            if let Some(val) = lookup_var(&name, extra_env) {
                out.push_str(&val);
            }
        }
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {
            let mut name = String::new();
            while let Some(&c) = chars.peek() {
                if c.is_ascii_alphanumeric() || c == '_' {
                    name.push(c);
                    chars.next();
                } else {
                    break;
                }
            }
            if let Some(val) = lookup_var(&name, extra_env) {
                out.push_str(&val);
            }
        }
        _ => out.push('$'),
    }
}

fn lookup_var(name: &str, extra_env: &[(String, String)]) -> Option<String> {
    extra_env
        .iter()
        .rev()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.clone())
        .or_else(|| env::var(name).ok())
}

/// Spawns a child command with compositor session variables, stderr redirection, and reaper thread.
pub(crate) fn spawn_configured_command(
    mut cmd: Command,
    wayland_display: Option<&OsStr>,
    ipc_path: Option<&Path>,
    x11_display: Option<&OsStr>,
    extra_env: &[(String, String)],
    label: &str,
) -> io::Result<()> {
    let mut has_explicit_display = false;
    let mut has_explicit_session_type = false;
    let mut has_explicit_current_desktop = false;
    for (k, v) in extra_env {
        if k == "DISPLAY" {
            has_explicit_display = true;
        } else if k == "XDG_SESSION_TYPE" {
            has_explicit_session_type = true;
        } else if k == "XDG_CURRENT_DESKTOP" {
            has_explicit_current_desktop = true;
        }
        cmd.env(k, v);
    }
    if !has_explicit_display {
        if let Some(display) = x11_display {
            cmd.env("DISPLAY", display);
        } else {
            cmd.env_remove("DISPLAY");
        }
    }
    cmd.env_remove("WAYLAND_SOCKET");
    if let Some(sock) = wayland_display {
        cmd.env("WAYLAND_DISPLAY", sock);
        if !has_explicit_session_type {
            cmd.env("XDG_SESSION_TYPE", "wayland");
        }
        if !has_explicit_current_desktop && env::var_os("XDG_CURRENT_DESKTOP").is_none() {
            cmd.env("XDG_CURRENT_DESKTOP", "mango");
        }
    }
    if let Some(ipc) = ipc_path {
        cmd.env("MANGO_INSTANCE_SIGNATURE", ipc);
    }

    let child_stdout = io::stderr()
        .as_fd()
        .try_clone_to_owned()
        .map(Stdio::from)
        .unwrap_or_else(|_| Stdio::null());
    cmd.stdout(child_stdout);

    let mut child = cmd
        .spawn()
        .map_err(|err| io::Error::new(err.kind(), format!("{label}: {err}")))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Executes `spawn` (word-split direct process launch, no intermediate shell).
pub(crate) fn launch_spawn(
    raw: &str,
    wayland_display: Option<&OsStr>,
    ipc_path: Option<&Path>,
    x11_display: Option<&OsStr>,
    extra_env: &[(String, String)],
) {
    let words = match split_spawn_words(raw, extra_env) {
        Ok(words) => words,
        Err(err) => {
            error!("mango: spawn word split failed for '{raw}': {err}");
            return;
        }
    };
    let program = expand_tilde(&words[0]);
    let mut cmd = Command::new(&program);
    cmd.args(&words[1..]);
    if let Err(err) = spawn_configured_command(
        cmd,
        wayland_display,
        ipc_path,
        x11_display,
        extra_env,
        &format!("spawn '{}'", words[0]),
    ) {
        error!("mango: {err}");
    }
}

/// Executes `spawn_shell` (`/bin/sh -c <cmd>`, falling back to `sh` / `bash` if `/bin/sh` is absent).
pub(crate) fn launch_spawn_shell(
    raw: &str,
    wayland_display: Option<&OsStr>,
    ipc_path: Option<&Path>,
    x11_display: Option<&OsStr>,
    extra_env: &[(String, String)],
) {
    for shell in ["/bin/sh", "sh", "bash"] {
        let mut cmd = Command::new(shell);
        cmd.args(["-c", raw]);
        match spawn_configured_command(
            cmd,
            wayland_display,
            ipc_path,
            x11_display,
            extra_env,
            &format!("spawn_shell {shell} '{raw}'"),
        ) {
            Ok(()) => return,
            Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
            Err(err) => {
                error!("mango: {err}");
                return;
            }
        }
    }
    error!("mango: spawn_shell failed: no POSIX shell binary found");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_spawn_words_handles_quotes_escapes_and_env() {
        let extra = vec![
            ("FOO".to_owned(), "hello world".to_owned()),
            ("HOME".to_owned(), "/home/tester".to_owned()),
        ];
        assert_eq!(
            split_spawn_words("foot --title \"my $FOO\" 'lit $FOO' one\\ two", &extra).unwrap(),
            vec!["foot", "--title", "my hello world", "lit $FOO", "one two"]
        );
        assert_eq!(
            split_spawn_words("~/bin/app --flag=\"\"", &extra).unwrap(),
            vec!["/home/tester/bin/app", "--flag="]
        );
        assert_eq!(
            split_spawn_words("echo hi && touch /tmp/x | cat", &[]).unwrap(),
            vec!["echo", "hi", "&&", "touch", "/tmp/x", "|", "cat"]
        );
        assert!(split_spawn_words("echo 'unclosed", &[]).is_err());
        assert!(split_spawn_words("echo \"unclosed", &[]).is_err());
        assert!(split_spawn_words("   ", &[]).is_err());
    }

    #[test]
    fn parses_shared_bind_and_ipc_actions() {
        assert_eq!(
            DispatchAction::parse_bind_parts("view", Some("1,0")).unwrap(),
            DispatchAction::View(TagSet::FIRST, false)
        );
        assert_eq!(
            DispatchAction::parse_bind_parts("view", Some("0")).unwrap(),
            DispatchAction::View(TagSet::all(MAX_TAGS), false)
        );
        assert_eq!(
            DispatchAction::parse_bind_parts("killclient", Some("")).unwrap(),
            DispatchAction::Close
        );
        assert_eq!(
            DispatchAction::parse_bind_parts("setkeymode", Some("resize")).unwrap(),
            DispatchAction::SetKeyMode("resize".to_owned())
        );
        assert_eq!(
            DispatchAction::parse_bind_parts("toggleoverview", None).unwrap(),
            DispatchAction::Unimplemented("toggleoverview")
        );
        assert_eq!(
            DispatchAction::parse_ipc_dispatch("toggleoverview").unwrap_err(),
            "unknown function"
        );
        assert_eq!(
            DispatchAction::parse_ipc_dispatch("movewin,+20,-10 client,4").unwrap(),
            (
                DispatchAction::MoveWin(AxisChange::Relative(20), AxisChange::Relative(-10)),
                Some(4)
            )
        );
        assert_eq!(
            DispatchAction::parse_ipc_dispatch("reload_config").unwrap(),
            (DispatchAction::ReloadConfig(None), None)
        );
        assert_eq!(
            DispatchAction::parse_ipc_dispatch("spawn,weston-simple-shm --arg 'x y'").unwrap(),
            (
                DispatchAction::Spawn("weston-simple-shm --arg 'x y'".to_owned(), false),
                None
            )
        );
    }

    #[test]
    fn spawn_and_spawn_shell_preserve_upstream_argument_semantics() {
        let dir = tempfile::tempdir().unwrap();
        let spawn_out = dir.path().join("spawn.txt");
        let shell_out = dir.path().join("shell.txt");
        let shell_flag = shell_out.with_extension("flag");
        let extra_out = dir.path().join("should_not_exist.txt");

        let direct_cmd = format!(
            "sh -c 'out=$1; tmp=$out.tmp; shift; printf \"%s\\n\" \"$@\" > \"$tmp\" && mv \"$tmp\" \"$out\"' _ {} 'two words' && echo ignored > {}",
            spawn_out.display(),
            extra_out.display()
        );
        launch_spawn(&direct_cmd, None, None, None, &[]);

        let shell_cmd = format!(
            "sh -c 'out=$1; tmp=$out.tmp; shift; printf \"%s\\n\" \"$@\" > \"$tmp\" && mv \"$tmp\" \"$out\"' _ {} first && printf ok > {}.tmp && mv {}.tmp {}",
            shell_out.display(),
            shell_flag.display(),
            shell_flag.display(),
            shell_flag.display()
        );
        launch_spawn_shell(&shell_cmd, None, None, None, &[]);

        for _ in 0..100 {
            if spawn_out.exists() && shell_flag.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }

        let spawn_lines: Vec<String> = std::fs::read_to_string(&spawn_out)
            .unwrap()
            .lines()
            .map(ToOwned::to_owned)
            .collect();
        assert_eq!(
            spawn_lines,
            vec![
                "two words",
                "&&",
                "echo",
                "ignored",
                ">",
                extra_out.to_str().unwrap()
            ]
        );
        assert!(!extra_out.exists());

        let shell_lines: Vec<String> = std::fs::read_to_string(&shell_out)
            .unwrap()
            .lines()
            .map(ToOwned::to_owned)
            .collect();
        assert_eq!(shell_lines, vec!["first"]);
        assert_eq!(std::fs::read_to_string(&shell_flag).unwrap(), "ok");
    }
}
