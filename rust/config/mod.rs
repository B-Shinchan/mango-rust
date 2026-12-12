//! Mango configuration loading, option schema, validation, and runtime layout resolution.

pub mod binding;
pub mod error_store;
pub mod load;
pub mod preset;
pub mod schema;
pub mod variable_expand;

use std::{
    collections::BTreeMap,
    fmt,
    path::{Path, PathBuf},
};

use fancy_regex::Regex;

use crate::{common::types::ColorRgba, layout::Layout, tags::TagSet};
use binding::{
    AxisBinding, GestureBinding, KeyBinding, KeyboardConfig, MouseBinding, SwitchBinding,
    default_vt_bindings,
};
use error_store::ConfigErrorStore;
use load::ConfigLoadError;
use variable_expand::ConfigVarTable;

/// Detected configuration file syntax format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigSourceKind {
    Conf,
    Toml,
}

/// Visual appearance, borders, shadows, opacity, and dim colors matching Mango `0.19.13`.
#[derive(Clone, Debug, PartialEq)]
pub struct VisualConfig {
    pub border_px: i32,
    pub no_border_when_single: bool,
    pub monocle_no_border: bool,
    pub root_color: ColorRgba,
    pub border_color: ColorRgba,
    pub focus_color: ColorRgba,
    pub maximized_screen_color: ColorRgba,
    pub urgent_color: ColorRgba,
    pub scratchpad_color: ColorRgba,
    pub global_color: ColorRgba,
    pub overlay_color: ColorRgba,
    pub drop_color: ColorRgba,
    pub split_color: ColorRgba,
    pub focused_opacity: f32,
    pub unfocused_opacity: f32,
    pub shadows: bool,
    pub shadow_only_floating: bool,
    pub shadows_size: i32,
    pub shadows_blur: i32,
    pub shadows_position_x: i32,
    pub shadows_position_y: i32,
    pub shadows_color: ColorRgba,
    pub dim_enable: bool,
    pub dim_focused_color: ColorRgba,
    pub dim_unfocused_color: ColorRgba,
}

impl Default for VisualConfig {
    fn default() -> Self {
        Self {
            border_px: 4,
            no_border_when_single: false,
            monocle_no_border: false,
            root_color: ColorRgba::from_u32_rgba(0x201b_14ff),
            border_color: ColorRgba::from_u32_rgba(0x4444_44ff),
            focus_color: ColorRgba::from_u32_rgba(0xc9b8_90ff),
            maximized_screen_color: ColorRgba::from_u32_rgba(0x89aa_61ff),
            urgent_color: ColorRgba::from_u32_rgba(0xad40_1fff),
            scratchpad_color: ColorRgba::from_u32_rgba(0x516c_93ff),
            global_color: ColorRgba::from_u32_rgba(0xb153_a7ff),
            overlay_color: ColorRgba::from_u32_rgba(0x14a5_7cff),
            drop_color: ColorRgba::from_u32_rgba(0x8fba_7c55),
            split_color: ColorRgba::from_u32_rgba(0xeb44_1eff),
            focused_opacity: 1.0,
            unfocused_opacity: 1.0,
            shadows: false,
            shadow_only_floating: true,
            shadows_size: 10,
            shadows_blur: 15,
            shadows_position_x: 0,
            shadows_position_y: 0,
            shadows_color: ColorRgba::from_u32_rgba(0x0000_00ff),
            dim_enable: false,
            dim_focused_color: ColorRgba::from_u32_rgba(0x0000_0000),
            dim_unfocused_color: ColorRgba::from_u32_rgba(0x0000_0055),
        }
    }
}

/// Runtime layout and gap parameters matching Mango `0.19.13` (`config.*` defaults).
#[derive(Clone, Debug, PartialEq)]
pub struct LayoutConfig {
    pub tag_count: usize,
    pub tag_carousel: bool,
    pub tag_gather: bool,
    pub view_current_to_back: bool,
    pub new_is_master: bool,
    pub center_master_overspread: bool,
    pub center_when_single_stack: bool,
    pub circle_layout: Vec<Layout>,
    pub focus_cross_monitor: bool,
    pub focus_direction_only_zone_overlap: bool,
    pub exchange_cross_monitor: bool,
    pub focus_cross_tag: bool,
    pub sloppy_focus: bool,
    pub focus_on_activate: bool,
    pub axis_bind_apply_timeout: u32,
    pub swipe_min_threshold: f64,
    pub idle_inhibit_ignore_visible: bool,
    pub idle_inhibit_when_fullscreen: bool,
    pub xkb_rules_layout: String,
    pub gap_inner_horizontal: i32,
    pub gap_inner_vertical: i32,
    pub gap_outer_horizontal: i32,
    pub gap_outer_vertical: i32,
    pub smart_gaps: bool,
    pub default_master_factor: f32,
    pub default_master_count: usize,
    pub monocle_no_gap: bool,
    pub scroller_structs: i32,
    pub scroller_default_proportion: f32,
    pub scroller_default_proportion_single: f32,
    pub scroller_ignore_proportion_single: bool,
    pub scroller_focus_center: bool,
    pub scroller_prefer_center: bool,
    pub scroller_prefer_overspread: bool,
    pub scroller_proportion_preset: Vec<f32>,
    pub edge_scroller_pointer_focus: bool,
    pub edge_scroller_focus_allow_speed: f32,
    pub dwindle_vertical_split: i32,
    pub dwindle_horizontal_split: i32,
    pub dwindle_preserve_split: bool,
    pub dwindle_smart_split: bool,
    pub dwindle_drop_simple_split: bool,
    pub dwindle_manual_split: bool,
    pub dwindle_split_ratio: f32,
}

impl Default for LayoutConfig {
    fn default() -> Self {
        Self {
            tag_count: 9,
            tag_carousel: false,
            tag_gather: false,
            view_current_to_back: false,
            new_is_master: true,
            center_master_overspread: false,
            center_when_single_stack: true,
            circle_layout: Vec::new(),
            focus_cross_monitor: false,
            focus_direction_only_zone_overlap: true,
            exchange_cross_monitor: false,
            focus_cross_tag: false,
            sloppy_focus: true,
            focus_on_activate: true,
            axis_bind_apply_timeout: 100,
            swipe_min_threshold: 1.0,
            idle_inhibit_ignore_visible: false,
            idle_inhibit_when_fullscreen: false,
            xkb_rules_layout: "us".to_owned(),
            gap_inner_horizontal: 5,
            gap_inner_vertical: 5,
            gap_outer_horizontal: 10,
            gap_outer_vertical: 10,
            smart_gaps: false,
            default_master_factor: 0.55,
            default_master_count: 1,
            monocle_no_gap: false,
            scroller_structs: 20,
            scroller_default_proportion: 0.9,
            scroller_default_proportion_single: 1.0,
            scroller_ignore_proportion_single: true,
            scroller_focus_center: false,
            scroller_prefer_center: false,
            scroller_prefer_overspread: true,
            scroller_proportion_preset: Vec::new(),
            edge_scroller_pointer_focus: true,
            edge_scroller_focus_allow_speed: 0.0,
            dwindle_vertical_split: 1,
            dwindle_horizontal_split: 1,
            dwindle_preserve_split: false,
            dwindle_smart_split: false,
            dwindle_drop_simple_split: true,
            dwindle_manual_split: false,
            dwindle_split_ratio: 0.5,
        }
    }
}

/// Parsed per-tag rule matching Mango `0.19.13` `ConfigTagRule`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TagRuleConfig {
    pub id: Option<u32>,
    pub id_wildcard: bool,
    pub layout_name: Option<String>,
    pub master_count: Option<usize>,
    pub master_factor: Option<f32>,
    pub scroller_default_proportion: Option<f32>,
    pub scroller_default_proportion_single: Option<f32>,
    pub scroller_ignore_proportion_single: Option<bool>,
    pub monitor_name: Option<String>,
    pub monitor_make: Option<String>,
    pub monitor_model: Option<String>,
    pub monitor_serial: Option<String>,
    pub no_render_border: Option<bool>,
    pub open_as_floating: Option<bool>,
    pub no_hide: Option<bool>,
}

/// Monitor identity used to match `tag_rule` entries against an active output.
#[derive(Clone, Copy, Debug, Default)]
pub struct MonitorMatch<'a> {
    pub name: &'a str,
    pub make: Option<&'a str>,
    pub model: Option<&'a str>,
    pub serial: Option<&'a str>,
}

/// Effective layout, master, and scroller defaults resolved for one tag slot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResolvedTagSettings {
    pub layout: Layout,
    pub master_count: usize,
    pub master_factor: f32,
    pub scroller_default_proportion: f32,
    pub scroller_default_proportion_single: f32,
    pub scroller_ignore_proportion_single: bool,
    pub open_as_floating: bool,
    pub no_render_border: bool,
}

/// Parsed valid option/rule/binding that cannot yet be applied by the Rust runtime.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnappliedOption {
    pub key: String,
    pub first_file: PathBuf,
    pub first_line: usize,
    pub reason: &'static str,
    pub count: usize,
}

/// Per-client window rule (`window_rule` or `window_rule_once`, `option_defs.c:1553`).
#[derive(Clone, Debug)]
pub struct WindowRuleConfig {
    pub once: bool,
    pub app_id: Option<String>,
    pub title: Option<String>,
    pub is_floating: Option<bool>,
    pub is_fullscreen: Option<bool>,
    pub is_maximized: Option<bool>,
    pub is_open_silent: Option<bool>,
    pub is_tag_silent: Option<bool>,
    pub no_focus: Option<bool>,
    pub no_border: Option<bool>,
    pub no_shadow: Option<bool>,
    pub no_force_center: Option<bool>,
    pub allow_csd: Option<bool>,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub offset_x: Option<i32>,
    pub offset_y: Option<i32>,
    pub focused_opacity: Option<f32>,
    pub unfocused_opacity: Option<f32>,
    pub tags_mask: Option<u32>,
    pub(crate) app_id_regex: Option<Regex>,
    pub(crate) title_regex: Option<Regex>,
}

impl PartialEq for WindowRuleConfig {
    fn eq(&self, other: &Self) -> bool {
        self.once == other.once
            && self.app_id == other.app_id
            && self.title == other.title
            && self.is_floating == other.is_floating
            && self.is_fullscreen == other.is_fullscreen
            && self.is_maximized == other.is_maximized
            && self.is_open_silent == other.is_open_silent
            && self.is_tag_silent == other.is_tag_silent
            && self.no_focus == other.no_focus
            && self.no_border == other.no_border
            && self.no_shadow == other.no_shadow
            && self.no_force_center == other.no_force_center
            && self.allow_csd == other.allow_csd
            && self.width == other.width
            && self.height == other.height
            && self.offset_x == other.offset_x
            && self.offset_y == other.offset_y
            && self.focused_opacity == other.focused_opacity
            && self.unfocused_opacity == other.unfocused_opacity
            && self.tags_mask == other.tags_mask
    }
}

impl WindowRuleConfig {
    /// Returns whether this rule matches a client's `(app_id, title)` (`client.c:1075`).
    #[must_use]
    pub fn matches(&self, app_id: Option<&str>, title: Option<&str>) -> bool {
        if self.app_id_regex.is_none() && self.title_regex.is_none() {
            return false;
        }
        let effective_app_id = app_id.filter(|s| !s.is_empty()).unwrap_or("broken");
        let effective_title = title.filter(|s| !s.is_empty()).unwrap_or("broken");
        if let Some(re) = &self.app_id_regex
            && !re.is_match(effective_app_id).unwrap_or(false)
        {
            return false;
        }
        if let Some(re) = &self.title_regex
            && !re.is_match(effective_title).unwrap_or(false)
        {
            return false;
        }
        true
    }

    /// Returns the rule's target [`TagSet`] constrained to `tag_count`.
    pub(crate) fn resolved_tags(&self, tag_count: usize) -> Option<TagSet> {
        self.tags_mask
            .and_then(TagSet::from_bits)
            .map(|tags| tags.restrict(tag_count))
    }
}

/// Pointer acceleration profile matching libinput `LIBINPUT_CONFIG_ACCEL_PROFILE_*`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccelProfileConfig {
    Flat,
    Adaptive,
}

/// Touchpad tap button mapping matching libinput `LIBINPUT_CONFIG_TAP_MAP_*`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TapButtonMapConfig {
    #[default]
    LeftRightMiddle,
    LeftMiddleRight,
}

/// Applied pointer, trackpad, and scroll hardware configuration (`assets/config.conf`).
#[derive(Clone, Debug, PartialEq)]
pub struct InputConfig {
    pub disable_trackpad: bool,
    pub tap_to_click: bool,
    pub tap_and_drag: bool,
    pub drag_lock: bool,
    pub trackpad_natural_scrolling: bool,
    pub trackpad_disable_while_typing: bool,
    pub trackpad_left_handed: bool,
    pub trackpad_middle_button_emulation: bool,
    pub trackpad_accel_profile: Option<AccelProfileConfig>,
    pub trackpad_accel_speed: f64,
    pub mouse_natural_scrolling: bool,
    pub mouse_left_handed: bool,
    pub mouse_middle_button_emulation: bool,
    pub mouse_accel_profile: Option<AccelProfileConfig>,
    pub mouse_accel_speed: f64,
    pub button_map: TapButtonMapConfig,
    pub axis_scroll_factor: f64,
    pub trackpad_scroll_factor: f64,
}

impl Default for InputConfig {
    fn default() -> Self {
        Self {
            disable_trackpad: false,
            tap_to_click: true,
            tap_and_drag: true,
            drag_lock: true,
            trackpad_natural_scrolling: false,
            trackpad_disable_while_typing: true,
            trackpad_left_handed: false,
            trackpad_middle_button_emulation: false,
            trackpad_accel_profile: None,
            trackpad_accel_speed: 0.0,
            mouse_natural_scrolling: false,
            mouse_left_handed: false,
            mouse_middle_button_emulation: false,
            mouse_accel_profile: None,
            mouse_accel_speed: 0.0,
            button_map: TapButtonMapConfig::LeftRightMiddle,
            axis_scroll_factor: 1.0,
            trackpad_scroll_factor: 1.0,
        }
    }
}

/// Complete loaded configuration snapshot for compositor startup and `-p` validation.
#[derive(Clone, Debug)]
pub struct MangoConfig {
    pub source_path: Option<PathBuf>,
    pub loaded_files: Vec<PathBuf>,
    pub layout: LayoutConfig,
    pub visual: VisualConfig,
    pub input: InputConfig,
    pub keyboard: KeyboardConfig,
    pub(crate) key_bindings: Vec<KeyBinding>,
    pub(crate) mouse_bindings: Vec<MouseBinding>,
    pub(crate) axis_bindings: Vec<AxisBinding>,
    pub(crate) gesture_bindings: Vec<GestureBinding>,
    pub(crate) switch_bindings: Vec<SwitchBinding>,
    pub env: Vec<(String, String)>,
    pub exec: Vec<String>,
    pub exec_once: Vec<String>,
    pub tag_rules: Vec<TagRuleConfig>,
    pub window_rules: Vec<WindowRuleConfig>,
    pub vars: ConfigVarTable,
    pub errors: ConfigErrorStore,
    pub unapplied_options: Vec<UnappliedOption>,
}

impl Default for MangoConfig {
    fn default() -> Self {
        Self {
            source_path: None,
            loaded_files: Vec::new(),
            layout: LayoutConfig::default(),
            visual: VisualConfig::default(),
            input: InputConfig::default(),
            keyboard: KeyboardConfig::default(),
            key_bindings: default_vt_bindings(),
            mouse_bindings: Vec::new(),
            axis_bindings: Vec::new(),
            gesture_bindings: Vec::new(),
            switch_bindings: Vec::new(),
            env: Vec::new(),
            exec: Vec::new(),
            exec_once: Vec::new(),
            tag_rules: Vec::new(),
            window_rules: Vec::new(),
            vars: ConfigVarTable::new(),
            errors: ConfigErrorStore::new(),
            unapplied_options: Vec::new(),
        }
    }
}

impl MangoConfig {
    /// Resolves the default user or `/etc/mango` config file matching upstream lookup order.
    #[must_use]
    pub fn resolve_default_config_path() -> Option<PathBuf> {
        load::resolve_default_config_path()
    }

    /// Loads configuration from `-c <explicit>` or default search paths.
    ///
    /// When no `-c` path is provided and no config file exists in user or `/etc/mango`
    /// directories, falls back cleanly to built-in upstream defaults.
    pub fn load(explicit_path: Option<&Path>) -> Result<Self, ConfigLoadError> {
        load::load_config(explicit_path, false)
    }

    /// Loads configuration specifically for `-p` validation (requires at least one file to exist).
    pub fn load_for_check(explicit_path: Option<&Path>) -> Result<Self, ConfigLoadError> {
        load::load_config(explicit_path, true)
    }

    /// Applies a single global option at runtime (`setoption,<key>,<value>`).
    pub fn apply_runtime_option(&mut self, key: &str, value: &str) -> Result<(), String> {
        let Some(spec) = schema::lookup_global_option(key) else {
            return Err(format!("unknown option '{key}'"));
        };
        if spec.handling != schema::OptionHandling::Applied {
            return Err(format!("option '{key}' cannot be applied at runtime"));
        }
        let mut errors = ConfigErrorStore::new();
        let _ = schema::parse_and_apply_global(
            schema::AppliedTargets {
                layout: &mut self.layout,
                visual: &mut self.visual,
                input: &mut self.input,
                keyboard: &mut self.keyboard,
            },
            spec,
            value,
            "<setoption>",
            1,
            &format!("{key}={value}"),
            &mut errors,
        );
        if errors.has_errors() {
            return Err(errors.format_detailed_report());
        }
        Ok(())
    }

    /// Resolves the initial `Layout`, master count, and master factor for 1-based `tag_number`.
    #[must_use]
    pub fn resolve_tag_settings(
        &self,
        tag_number: usize,
        monitor: Option<MonitorMatch<'_>>,
    ) -> ResolvedTagSettings {
        let mut resolved = ResolvedTagSettings {
            layout: Layout::default(),
            master_count: self.layout.default_master_count,
            master_factor: self.layout.default_master_factor,
            scroller_default_proportion: self.layout.scroller_default_proportion,
            scroller_default_proportion_single: self.layout.scroller_default_proportion_single,
            scroller_ignore_proportion_single: self.layout.scroller_ignore_proportion_single,
            open_as_floating: false,
            no_render_border: false,
        };
        if !(1..=self.layout.tag_count).contains(&tag_number) {
            return resolved;
        }

        for rule in &self.tag_rules {
            if !rule.matches_tag(tag_number) || !rule.matches_monitor(monitor) {
                continue;
            }
            if let Some(name) = rule.layout_name.as_deref()
                && let Some(layout) = Layout::from_name(name)
            {
                resolved.layout = layout;
            }
            if let Some(count) = rule.master_count {
                resolved.master_count = count;
            }
            if let Some(factor) = rule.master_factor {
                resolved.master_factor = factor;
            }
            if let Some(prop) = rule.scroller_default_proportion
                && prop > 0.0
            {
                resolved.scroller_default_proportion = prop;
            }
            if let Some(prop) = rule.scroller_default_proportion_single
                && prop > 0.0
            {
                resolved.scroller_default_proportion_single = prop;
            }
            if let Some(ignore) = rule.scroller_ignore_proportion_single {
                resolved.scroller_ignore_proportion_single = ignore;
            }
            if let Some(open_float) = rule.open_as_floating {
                resolved.open_as_floating = open_float;
            }
            if let Some(no_border) = rule.no_render_border {
                resolved.no_render_border = no_border;
            }
        }
        resolved
    }

    /// Formats a deterministic human-readable report of parsed options not applied at runtime yet.
    #[must_use]
    pub fn format_unapplied_summary(&self) -> Option<String> {
        if self.unapplied_options.is_empty() {
            return None;
        }
        let mut by_reason: BTreeMap<&'static str, Vec<&UnappliedOption>> = BTreeMap::new();
        for item in &self.unapplied_options {
            by_reason.entry(item.reason).or_default().push(item);
        }

        let total_keys: usize = self.unapplied_options.len();
        let mut out = format!(
            "{total_keys} parsed option key(s) have no runtime implementation yet and were not applied:"
        );
        for (reason, items) in by_reason {
            let names: Vec<String> = items
                .iter()
                .map(|item| {
                    if item.count > 1 {
                        format!(
                            "{} ({}:{} x{})",
                            item.key,
                            item.first_file.display(),
                            item.first_line,
                            item.count
                        )
                    } else {
                        format!(
                            "{} ({}:{})",
                            item.key,
                            item.first_file.display(),
                            item.first_line
                        )
                    }
                })
                .collect();
            out.push_str(&format!("\n  - {reason}: {}", names.join(", ")));
        }
        Some(out)
    }
}

impl fmt::Display for LayoutConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "gappih={} gappiv={} gappoh={} gappov={} smart_gaps={} mfact={:.2} nmaster={} monocle_no_gap={} scroller_prop={:.2} dwindle_ratio={:.2}",
            self.gap_inner_horizontal,
            self.gap_inner_vertical,
            self.gap_outer_horizontal,
            self.gap_outer_vertical,
            self.smart_gaps,
            self.default_master_factor,
            self.default_master_count,
            self.monocle_no_gap,
            self.scroller_default_proportion,
            self.dwindle_split_ratio
        )
    }
}

impl TagRuleConfig {
    fn matches_tag(&self, tag_number: usize) -> bool {
        self.id_wildcard || self.id == Some(tag_number as u32)
    }

    fn matches_monitor(&self, monitor: Option<MonitorMatch<'_>>) -> bool {
        let Some(mon) = monitor else {
            return self.monitor_name.is_none()
                && self.monitor_make.is_none()
                && self.monitor_model.is_none()
                && self.monitor_serial.is_none();
        };
        if let Some(pattern) = self.monitor_name.as_deref() {
            let matched = Regex::new(pattern)
                .ok()
                .and_then(|re| re.is_match(mon.name).ok())
                .unwrap_or_else(|| pattern == mon.name);
            if !matched {
                return false;
            }
        }
        if let Some(expected) = self.monitor_make.as_deref()
            && mon.make != Some(expected)
        {
            return false;
        }
        if let Some(expected) = self.monitor_model.as_deref()
            && mon.model != Some(expected)
        {
            return false;
        }
        if let Some(expected) = self.monitor_serial.as_deref()
            && mon.serial != Some(expected)
        {
            return false;
        }
        true
    }
}
