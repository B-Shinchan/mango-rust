//! Schema, classification, and validation for Mango `0.19.13` configuration options.

mod window_rules;

pub(crate) use window_rules::parse_window_rule_pairs;

use crate::{
    common::types::MAX_TAGS,
    common::util::{parse_bool_int, parse_color},
    config::{
        LayoutConfig, TagRuleConfig,
        binding::KeyboardConfig,
        error_store::ConfigErrorStore,
        preset::{AnimationEasing, LayoutDescriptor},
    },
    layout::Layout,
};

pub(crate) struct AppliedTargets<'a> {
    pub(crate) layout: &'a mut LayoutConfig,
    pub(crate) keyboard: &'a mut KeyboardConfig,
    pub(crate) pointer: &'a mut crate::config::pointer::PointerConfig,
}

/// Whether a recognized configuration option is already applied at runtime or still deferred.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OptionHandling {
    /// Applied to compositor runtime behavior (`LayoutConfig` / initial `Desktop` tag state).
    Applied,
    /// Handled directly at config-parse time (`var`, `source`, `source_optional`).
    LoaderDirective,
    /// Recognized upstream option parsed cleanly, whose runtime subsystem is not yet wired.
    Deferred(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GlobalValueKind {
    Any,
    GapPx,
    BoolInt,
    MasterFactor,
    MasterCount,
    BorderPx,
    Color,
    CurveOrEasing,
    StringList,
}

#[derive(Clone, Copy)]
pub(crate) struct GlobalOptionSpec {
    pub(crate) name: &'static str,
    pub(crate) handling: OptionHandling,
    pub(crate) value_kind: GlobalValueKind,
}

const DEFER_ANIMATION: OptionHandling =
    OptionHandling::Deferred("window/layer/tag animations are not implemented yet");
const DEFER_WM: OptionHandling =
    OptionHandling::Deferred("advanced focus/workspace/scratchpad/bar behavior is pending");
const DEFER_RENDER: OptionHandling =
    OptionHandling::Deferred("borders, blur, shadows, opacity, and bar rendering are pending");
const DEFER_INPUT: OptionHandling =
    OptionHandling::Deferred("runtime cursor/libinput device configuration is pending");
const DEFER_OUTPUT: OptionHandling =
    OptionHandling::Deferred("HDR/VRR/tearing/DPMS output options are pending");
const DEFER_OVERVIEW: OptionHandling =
    OptionHandling::Deferred("overview and workspace overview UI are not implemented yet");
const DEFER_EXEC: OptionHandling =
    OptionHandling::Deferred("auto_reload_config file watcher is pending");

macro_rules! opt {
    ($name:expr, $handling:expr) => {
        GlobalOptionSpec {
            name: $name,
            handling: $handling,
            value_kind: GlobalValueKind::Any,
        }
    };
    ($name:expr, $handling:expr, $kind:expr) => {
        GlobalOptionSpec {
            name: $name,
            handling: $handling,
            value_kind: $kind,
        }
    };
}

/// Authoritative table of Mango `0.19.13` global options (`src/config/option_defs.c`).
pub(crate) const GLOBAL_OPTIONS: &[GlobalOptionSpec] = &[
    // Applied now (first end-to-end configuration slice)
    opt!(
        "gap_inner_horizontal",
        OptionHandling::Applied,
        GlobalValueKind::GapPx
    ),
    opt!(
        "gap_inner_vertical",
        OptionHandling::Applied,
        GlobalValueKind::GapPx
    ),
    opt!(
        "gap_outer_horizontal",
        OptionHandling::Applied,
        GlobalValueKind::GapPx
    ),
    opt!(
        "gap_outer_vertical",
        OptionHandling::Applied,
        GlobalValueKind::GapPx
    ),
    opt!(
        "smart_gaps",
        OptionHandling::Applied,
        GlobalValueKind::BoolInt
    ),
    opt!(
        "default_master_factor",
        OptionHandling::Applied,
        GlobalValueKind::MasterFactor
    ),
    opt!(
        "default_master_count",
        OptionHandling::Applied,
        GlobalValueKind::MasterCount
    ),
    opt!(
        "monocle_no_gap",
        OptionHandling::Applied,
        GlobalValueKind::BoolInt
    ),
    // Loader directives
    opt!("var", OptionHandling::LoaderDirective),
    opt!("source", OptionHandling::LoaderDirective),
    opt!("source_optional", OptionHandling::LoaderDirective),
    // Animations
    opt!("animations", DEFER_ANIMATION, GlobalValueKind::BoolInt),
    opt!(
        "layer_animations",
        DEFER_ANIMATION,
        GlobalValueKind::BoolInt
    ),
    opt!("animation_type_open", DEFER_ANIMATION),
    opt!("animation_type_close", DEFER_ANIMATION),
    opt!("layer_animation_type_open", DEFER_ANIMATION),
    opt!("layer_animation_type_close", DEFER_ANIMATION),
    opt!(
        "animation_fade_in",
        DEFER_ANIMATION,
        GlobalValueKind::BoolInt
    ),
    opt!(
        "animation_fade_out",
        DEFER_ANIMATION,
        GlobalValueKind::BoolInt
    ),
    opt!("tag_animation_direction", DEFER_ANIMATION),
    opt!("zoom_initial_ratio", DEFER_ANIMATION),
    opt!("zoom_end_ratio", DEFER_ANIMATION),
    opt!("fade_in_begin_opacity", DEFER_ANIMATION),
    opt!("fade_out_begin_opacity", DEFER_ANIMATION),
    opt!("animation_duration_move", DEFER_ANIMATION),
    opt!("animation_duration_open", DEFER_ANIMATION),
    opt!("animation_duration_tag", DEFER_ANIMATION),
    opt!("animation_duration_close", DEFER_ANIMATION),
    opt!("animation_duration_focus", DEFER_ANIMATION),
    opt!(
        "animation_duration_workspace_overview_open",
        DEFER_ANIMATION
    ),
    opt!(
        "animation_duration_workspace_overview_close",
        DEFER_ANIMATION
    ),
    opt!(
        "animation_duration_workspace_overview_move",
        DEFER_ANIMATION
    ),
    opt!(
        "animation_curve_move",
        DEFER_ANIMATION,
        GlobalValueKind::CurveOrEasing
    ),
    opt!(
        "animation_curve_open",
        DEFER_ANIMATION,
        GlobalValueKind::CurveOrEasing
    ),
    opt!(
        "animation_curve_tag",
        DEFER_ANIMATION,
        GlobalValueKind::CurveOrEasing
    ),
    opt!(
        "animation_curve_close",
        DEFER_ANIMATION,
        GlobalValueKind::CurveOrEasing
    ),
    opt!(
        "animation_curve_focus",
        DEFER_ANIMATION,
        GlobalValueKind::CurveOrEasing
    ),
    opt!(
        "animation_curve_opacity_fade_in",
        DEFER_ANIMATION,
        GlobalValueKind::CurveOrEasing
    ),
    opt!(
        "animation_curve_opacity_fade_out",
        DEFER_ANIMATION,
        GlobalValueKind::CurveOrEasing
    ),
    opt!(
        "animation_curve_workspace_overview_open",
        DEFER_ANIMATION,
        GlobalValueKind::CurveOrEasing
    ),
    opt!(
        "animation_curve_workspace_overview_close",
        DEFER_ANIMATION,
        GlobalValueKind::CurveOrEasing
    ),
    opt!(
        "animation_curve_workspace_overview_move",
        DEFER_ANIMATION,
        GlobalValueKind::CurveOrEasing
    ),
    // Scroller
    opt!("scroller_structs", OptionHandling::Applied),
    opt!("scroller_default_proportion", OptionHandling::Applied),
    opt!(
        "scroller_default_proportion_single",
        OptionHandling::Applied
    ),
    opt!(
        "scroller_ignore_proportion_single",
        OptionHandling::Applied,
        GlobalValueKind::BoolInt
    ),
    opt!(
        "scroller_focus_center",
        OptionHandling::Applied,
        GlobalValueKind::BoolInt
    ),
    opt!(
        "scroller_prefer_center",
        OptionHandling::Applied,
        GlobalValueKind::BoolInt
    ),
    opt!(
        "scroller_prefer_overspread",
        OptionHandling::Applied,
        GlobalValueKind::BoolInt
    ),
    opt!(
        "scroller_proportion_preset",
        OptionHandling::Applied,
        GlobalValueKind::StringList
    ),
    opt!(
        "edge_scroller_pointer_focus",
        OptionHandling::Applied,
        GlobalValueKind::BoolInt
    ),
    opt!("edge_scroller_focus_allow_speed", OptionHandling::Applied),
    // Dwindle
    opt!("dwindle_vertical_split", OptionHandling::Applied),
    opt!("dwindle_horizontal_split", OptionHandling::Applied),
    opt!(
        "dwindle_preserve_split",
        OptionHandling::Applied,
        GlobalValueKind::BoolInt
    ),
    opt!(
        "dwindle_smart_split",
        OptionHandling::Applied,
        GlobalValueKind::BoolInt
    ),
    opt!(
        "dwindle_drop_simple_split",
        OptionHandling::Applied,
        GlobalValueKind::BoolInt
    ),
    opt!(
        "dwindle_manual_split",
        OptionHandling::Applied,
        GlobalValueKind::BoolInt
    ),
    opt!("dwindle_split_ratio", OptionHandling::Applied),
    // Window / workspace management
    opt!(
        "circle_layout",
        OptionHandling::Applied,
        GlobalValueKind::StringList
    ),
    opt!(
        "new_is_master",
        OptionHandling::Applied,
        GlobalValueKind::BoolInt
    ),
    opt!("tag_num", OptionHandling::Applied),
    opt!(
        "tag_gather",
        OptionHandling::Applied,
        GlobalValueKind::BoolInt
    ),
    opt!(
        "center_master_overspread",
        OptionHandling::Applied,
        GlobalValueKind::BoolInt
    ),
    opt!(
        "center_when_single_stack",
        OptionHandling::Applied,
        GlobalValueKind::BoolInt
    ),
    opt!(
        "focus_cross_monitor",
        OptionHandling::Applied,
        GlobalValueKind::BoolInt
    ),
    opt!(
        "focus_direction_only_zone_overlap",
        OptionHandling::Applied,
        GlobalValueKind::BoolInt
    ),
    opt!(
        "exchange_cross_monitor",
        OptionHandling::Applied,
        GlobalValueKind::BoolInt
    ),
    opt!(
        "scratchpad_cross_monitor",
        DEFER_WM,
        GlobalValueKind::BoolInt
    ),
    opt!(
        "special_tag_cross_monitor",
        DEFER_WM,
        GlobalValueKind::BoolInt
    ),
    opt!(
        "focus_cross_tag",
        OptionHandling::Applied,
        GlobalValueKind::BoolInt
    ),
    opt!(
        "view_current_to_back",
        OptionHandling::Applied,
        GlobalValueKind::BoolInt
    ),
    opt!("single_scratchpad", DEFER_WM, GlobalValueKind::BoolInt),
    opt!("xwayland_persistence", DEFER_WM, GlobalValueKind::BoolInt),
    opt!("xwayland_ignore_scale", DEFER_WM, GlobalValueKind::BoolInt),
    opt!("sync_obj_enable", DEFER_OUTPUT, GlobalValueKind::BoolInt),
    opt!(
        "tag_carousel",
        OptionHandling::Applied,
        GlobalValueKind::BoolInt
    ),
    opt!("allow_tearing", DEFER_OUTPUT),
    opt!("hdr_depth", DEFER_OUTPUT),
    opt!(
        "allow_shortcuts_inhibit",
        DEFER_WM,
        GlobalValueKind::BoolInt
    ),
    opt!("disable_middle_paste", DEFER_WM, GlobalValueKind::BoolInt),
    opt!("allow_lock_transparent", DEFER_WM, GlobalValueKind::BoolInt),
    opt!("auto_reload_config", DEFER_EXEC, GlobalValueKind::BoolInt),
    opt!(
        "no_border_when_single",
        OptionHandling::Applied,
        GlobalValueKind::BoolInt
    ),
    opt!(
        "no_radius_when_single",
        DEFER_RENDER,
        GlobalValueKind::BoolInt
    ),
    opt!(
        "monocle_no_border",
        OptionHandling::Applied,
        GlobalValueKind::BoolInt
    ),
    opt!("monocle_no_radius", DEFER_RENDER, GlobalValueKind::BoolInt),
    opt!("snap_distance", DEFER_WM),
    opt!("enable_floating_snap", DEFER_WM, GlobalValueKind::BoolInt),
    opt!("float_full_to_top", DEFER_WM, GlobalValueKind::BoolInt),
    opt!("drag_tile_to_tile", DEFER_WM, GlobalValueKind::BoolInt),
    opt!("hotarea_size", DEFER_WM),
    opt!("hotarea_corner", DEFER_WM),
    opt!("enable_hotarea", DEFER_WM, GlobalValueKind::BoolInt),
    opt!(
        "hotarea_disable_on_fullscreen",
        DEFER_WM,
        GlobalValueKind::BoolInt
    ),
    opt!("jump_labels", DEFER_OVERVIEW),
    opt!("focus_on_activate", DEFER_WM, GlobalValueKind::BoolInt),
    opt!(
        "sloppy_focus",
        OptionHandling::Applied,
        GlobalValueKind::BoolInt
    ),
    opt!("warp_cursor", DEFER_WM, GlobalValueKind::BoolInt),
    opt!("drag_corner", DEFER_WM),
    opt!("drag_warp_cursor", DEFER_WM, GlobalValueKind::BoolInt),
    opt!("enable_border_resize", DEFER_WM, GlobalValueKind::BoolInt),
    opt!("border_resize_size", DEFER_WM),
    opt!("monocle_tab_mode", DEFER_WM, GlobalValueKind::BoolInt),
    opt!(
        "monocle_right_button_close",
        DEFER_WM,
        GlobalValueKind::BoolInt
    ),
    opt!("deck_tab_mode", DEFER_WM, GlobalValueKind::BoolInt),
    opt!("scratchpad_width_ratio", DEFER_WM),
    opt!("scratchpad_height_ratio", DEFER_WM),
    opt!("special_dim", DEFER_RENDER),
    opt!(
        "special_gap_inner_horizontal",
        DEFER_WM,
        GlobalValueKind::GapPx
    ),
    opt!(
        "special_gap_inner_vertical",
        DEFER_WM,
        GlobalValueKind::GapPx
    ),
    opt!(
        "special_gap_outer_horizontal",
        DEFER_WM,
        GlobalValueKind::GapPx
    ),
    opt!(
        "special_gap_outer_vertical",
        DEFER_WM,
        GlobalValueKind::GapPx
    ),
    // Overview & Workspace overview
    opt!("overview_gap_inner", DEFER_OVERVIEW, GlobalValueKind::GapPx),
    opt!("overview_gap_outer", DEFER_OVERVIEW, GlobalValueKind::GapPx),
    opt!("workspace_overview_focused_dim_opacity", DEFER_OVERVIEW),
    opt!("workspace_overview_unfocused_dim_opacity", DEFER_OVERVIEW),
    opt!("workspace_overview_border_width", DEFER_OVERVIEW),
    opt!(
        "workspace_overview_gap",
        DEFER_OVERVIEW,
        GlobalValueKind::GapPx
    ),
    opt!("workspace_overview_drag_threshold", DEFER_OVERVIEW),
    opt!(
        "workspace_overview_occupied_keep_seen_tags",
        DEFER_OVERVIEW,
        GlobalValueKind::BoolInt
    ),
    opt!("workspace_overview_scroll_direction", DEFER_OVERVIEW),
    opt!("workspace_overview_scroll_ratio", DEFER_OVERVIEW),
    opt!("workspace_overview_drag_scroll_speed", DEFER_OVERVIEW),
    opt!(
        "workspace_overview_scroll_decel_start_interval",
        DEFER_OVERVIEW
    ),
    opt!("workspace_overview_scroll_decel_gain", DEFER_OVERVIEW),
    opt!("overcircle_center_ratio", DEFER_OVERVIEW),
    // Render, blur, shadows, colors, decoration bars
    opt!("blur", DEFER_RENDER, GlobalValueKind::BoolInt),
    opt!("blur_layer", DEFER_RENDER, GlobalValueKind::BoolInt),
    opt!("blur_optimized", DEFER_RENDER, GlobalValueKind::BoolInt),
    opt!("border_radius", DEFER_RENDER),
    opt!("blur_params_num_passes", DEFER_RENDER),
    opt!("blur_params_radius", DEFER_RENDER),
    opt!("blur_params_noise", DEFER_RENDER),
    opt!("blur_params_brightness", DEFER_RENDER),
    opt!("blur_params_contrast", DEFER_RENDER),
    opt!("blur_params_saturation", DEFER_RENDER),
    opt!("shadows", OptionHandling::Applied, GlobalValueKind::BoolInt),
    opt!(
        "shadow_only_floating",
        OptionHandling::Applied,
        GlobalValueKind::BoolInt
    ),
    opt!("layer_shadows", DEFER_RENDER, GlobalValueKind::BoolInt),
    opt!("shadows_size", OptionHandling::Applied),
    opt!("shadows_blur", OptionHandling::Applied),
    opt!("shadows_position_x", OptionHandling::Applied),
    opt!("shadows_position_y", OptionHandling::Applied),
    opt!("focused_opacity", OptionHandling::Applied),
    opt!("unfocused_opacity", OptionHandling::Applied),
    opt!(
        "border_px",
        OptionHandling::Applied,
        GlobalValueKind::BorderPx
    ),
    opt!("group_bar_height", DEFER_RENDER),
    opt!("tab_bar_height", DEFER_RENDER),
    opt!("title_message_bar_height", DEFER_RENDER),
    opt!("title_message_bar_gap", DEFER_RENDER),
    opt!(
        "always_show_group_bar",
        DEFER_RENDER,
        GlobalValueKind::BoolInt
    ),
    opt!(
        "group_bar_close_button_enable",
        DEFER_RENDER,
        GlobalValueKind::BoolInt
    ),
    opt!("group_bar_button_size", DEFER_RENDER),
    opt!("group_bar_button_margin", DEFER_RENDER),
    opt!(
        "group_bar_button_color",
        DEFER_RENDER,
        GlobalValueKind::Color
    ),
    opt!(
        "root_color",
        OptionHandling::Applied,
        GlobalValueKind::Color
    ),
    opt!(
        "shadows_color",
        OptionHandling::Applied,
        GlobalValueKind::Color
    ),
    opt!(
        "dim_enable",
        OptionHandling::Applied,
        GlobalValueKind::BoolInt
    ),
    opt!(
        "dim_focused_color",
        OptionHandling::Applied,
        GlobalValueKind::Color
    ),
    opt!(
        "dim_unfocused_color",
        OptionHandling::Applied,
        GlobalValueKind::Color
    ),
    opt!(
        "border_color",
        OptionHandling::Applied,
        GlobalValueKind::Color
    ),
    opt!("drop_color", DEFER_RENDER, GlobalValueKind::Color),
    opt!("split_color", DEFER_RENDER, GlobalValueKind::Color),
    opt!(
        "focus_color",
        OptionHandling::Applied,
        GlobalValueKind::Color
    ),
    opt!(
        "maximized_screen_color",
        OptionHandling::Applied,
        GlobalValueKind::Color
    ),
    opt!(
        "urgent_color",
        OptionHandling::Applied,
        GlobalValueKind::Color
    ),
    opt!(
        "scratchpad_color",
        OptionHandling::Applied,
        GlobalValueKind::Color
    ),
    opt!("global_color", DEFER_RENDER, GlobalValueKind::Color),
    opt!("overlay_color", DEFER_RENDER, GlobalValueKind::Color),
    opt!("group_bar_decorate_font_desc", DEFER_RENDER),
    opt!(
        "group_bar_decorate_fg_color",
        DEFER_RENDER,
        GlobalValueKind::Color
    ),
    opt!(
        "group_bar_decorate_bg_color",
        DEFER_RENDER,
        GlobalValueKind::Color
    ),
    opt!(
        "group_bar_decorate_focus_fg_color",
        DEFER_RENDER,
        GlobalValueKind::Color
    ),
    opt!(
        "group_bar_decorate_focus_bg_color",
        DEFER_RENDER,
        GlobalValueKind::Color
    ),
    opt!(
        "group_bar_decorate_border_color",
        DEFER_RENDER,
        GlobalValueKind::Color
    ),
    opt!("group_bar_decorate_border_width", DEFER_RENDER),
    opt!("group_bar_decorate_corner_radius", DEFER_RENDER),
    opt!("group_bar_decorate_padding_x", DEFER_RENDER),
    opt!("group_bar_decorate_padding_y", DEFER_RENDER),
    opt!("tab_bar_decorate_font_desc", DEFER_RENDER),
    opt!(
        "tab_bar_decorate_fg_color",
        DEFER_RENDER,
        GlobalValueKind::Color
    ),
    opt!(
        "tab_bar_decorate_bg_color",
        DEFER_RENDER,
        GlobalValueKind::Color
    ),
    opt!(
        "tab_bar_decorate_focus_fg_color",
        DEFER_RENDER,
        GlobalValueKind::Color
    ),
    opt!(
        "tab_bar_decorate_focus_bg_color",
        DEFER_RENDER,
        GlobalValueKind::Color
    ),
    opt!(
        "tab_bar_decorate_border_color",
        DEFER_RENDER,
        GlobalValueKind::Color
    ),
    opt!("tab_bar_decorate_border_width", DEFER_RENDER),
    opt!("tab_bar_decorate_corner_radius", DEFER_RENDER),
    opt!("tab_bar_decorate_padding_x", DEFER_RENDER),
    opt!("tab_bar_decorate_padding_y", DEFER_RENDER),
    opt!("jump_label_decorate_font_desc", DEFER_OVERVIEW),
    opt!(
        "jump_label_decorate_fg_color",
        DEFER_OVERVIEW,
        GlobalValueKind::Color
    ),
    opt!(
        "jump_label_decorate_bg_color",
        DEFER_OVERVIEW,
        GlobalValueKind::Color
    ),
    opt!(
        "jump_label_decorate_focus_fg_color",
        DEFER_OVERVIEW,
        GlobalValueKind::Color
    ),
    opt!(
        "jump_label_decorate_focus_bg_color",
        DEFER_OVERVIEW,
        GlobalValueKind::Color
    ),
    opt!(
        "jump_label_decorate_border_color",
        DEFER_OVERVIEW,
        GlobalValueKind::Color
    ),
    opt!("jump_label_decorate_border_width", DEFER_OVERVIEW),
    opt!("jump_label_decorate_corner_radius", DEFER_OVERVIEW),
    opt!("jump_label_decorate_padding_x", DEFER_OVERVIEW),
    opt!("jump_label_decorate_padding_y", DEFER_OVERVIEW),
    opt!("title_message_bar_decorate_font_desc", DEFER_RENDER),
    opt!(
        "title_message_bar_decorate_fg_color",
        DEFER_RENDER,
        GlobalValueKind::Color
    ),
    opt!(
        "title_message_bar_decorate_bg_color",
        DEFER_RENDER,
        GlobalValueKind::Color
    ),
    opt!(
        "title_message_bar_decorate_focus_fg_color",
        DEFER_RENDER,
        GlobalValueKind::Color
    ),
    opt!(
        "title_message_bar_decorate_focus_bg_color",
        DEFER_RENDER,
        GlobalValueKind::Color
    ),
    opt!(
        "title_message_bar_decorate_border_color",
        DEFER_RENDER,
        GlobalValueKind::Color
    ),
    opt!("title_message_bar_decorate_border_width", DEFER_RENDER),
    opt!("title_message_bar_decorate_corner_radius", DEFER_RENDER),
    opt!("title_message_bar_decorate_padding_x", DEFER_RENDER),
    opt!("title_message_bar_decorate_padding_y", DEFER_RENDER),
    // Input, keyboard, pointer, gestures, idle inhibit
    opt!("xkb_rules_rules", OptionHandling::Applied),
    opt!("xkb_rules_model", OptionHandling::Applied),
    opt!("xkb_rules_layout", OptionHandling::Applied),
    opt!("xkb_rules_variant", OptionHandling::Applied),
    opt!("xkb_rules_options", OptionHandling::Applied),
    opt!("swipe_min_threshold", OptionHandling::Applied),
    opt!("gesture_live", DEFER_INPUT, GlobalValueKind::BoolInt),
    opt!("gesture_swipe_distance", DEFER_INPUT),
    opt!("gesture_swipe_cancel_ratio", DEFER_INPUT),
    opt!("gesture_swipe_min_speed_to_force", DEFER_INPUT),
    opt!("cursor_hide_timeout", DEFER_INPUT),
    opt!(
        "cursor_hide_on_keypress",
        DEFER_INPUT,
        GlobalValueKind::BoolInt
    ),
    opt!("axis_bind_apply_timeout", OptionHandling::Applied),
    opt!("numlock_on", DEFER_INPUT, GlobalValueKind::BoolInt),
    opt!(
        "idle_inhibit_ignore_visible",
        OptionHandling::Applied,
        GlobalValueKind::BoolInt
    ),
    opt!(
        "idle_inhibit_when_fullscreen",
        OptionHandling::Applied,
        GlobalValueKind::BoolInt
    ),
    opt!("repeat_rate", OptionHandling::Applied),
    opt!("repeat_delay", OptionHandling::Applied),
    opt!(
        "disable_trackpad",
        OptionHandling::Applied,
        GlobalValueKind::BoolInt
    ),
    opt!("touch_enable", DEFER_INPUT, GlobalValueKind::BoolInt),
    opt!(
        "touch_enable_mouse_emulation",
        DEFER_INPUT,
        GlobalValueKind::BoolInt
    ),
    opt!(
        "tap_to_click",
        OptionHandling::Applied,
        GlobalValueKind::BoolInt
    ),
    opt!(
        "tap_and_drag",
        OptionHandling::Applied,
        GlobalValueKind::BoolInt
    ),
    opt!(
        "drag_lock",
        OptionHandling::Applied,
        GlobalValueKind::BoolInt
    ),
    opt!(
        "mouse_natural_scrolling",
        OptionHandling::Applied,
        GlobalValueKind::BoolInt
    ),
    opt!(
        "trackpad_natural_scrolling",
        OptionHandling::Applied,
        GlobalValueKind::BoolInt
    ),
    opt!("cursor_size", DEFER_INPUT),
    opt!("cursor_theme", DEFER_INPUT),
    opt!("mouse_accel_profile", OptionHandling::Applied),
    opt!("mouse_accel_speed", OptionHandling::Applied),
    opt!("trackpad_accel_profile", OptionHandling::Applied),
    opt!("trackpad_accel_speed", OptionHandling::Applied),
    opt!(
        "mouse_left_handed",
        OptionHandling::Applied,
        GlobalValueKind::BoolInt
    ),
    opt!(
        "mouse_middle_button_emulation",
        OptionHandling::Applied,
        GlobalValueKind::BoolInt
    ),
    opt!("mouse_scroll_method", OptionHandling::Applied),
    opt!("mouse_scroll_button", OptionHandling::Applied),
    opt!("mouse_click_method", OptionHandling::Applied),
    opt!("mouse_send_events_mode", OptionHandling::Applied),
    opt!(
        "trackpad_left_handed",
        OptionHandling::Applied,
        GlobalValueKind::BoolInt
    ),
    opt!(
        "trackpad_middle_button_emulation",
        OptionHandling::Applied,
        GlobalValueKind::BoolInt
    ),
    opt!(
        "trackpad_disable_while_typing",
        OptionHandling::Applied,
        GlobalValueKind::BoolInt
    ),
    opt!("trackpad_scroll_method", OptionHandling::Applied),
    opt!("trackpad_scroll_button", OptionHandling::Applied),
    opt!("trackpad_click_method", OptionHandling::Applied),
    opt!("trackpad_send_events_mode", OptionHandling::Applied),
    opt!("send_events_mode", OptionHandling::Applied),
    opt!("button_map", OptionHandling::Applied),
    opt!("axis_scroll_factor", OptionHandling::Applied),
    opt!("trackpad_scroll_factor", OptionHandling::Applied),
    // Conf directive / environment / exec keys
    opt!("key_mode", OptionHandling::LoaderDirective),
    opt!("env", OptionHandling::LoaderDirective),
    opt!("exec", OptionHandling::LoaderDirective),
    opt!("exec_once", OptionHandling::LoaderDirective),
];

pub(crate) fn lookup_global_option(key: &str) -> Option<&'static GlobalOptionSpec> {
    GLOBAL_OPTIONS.iter().find(|spec| spec.name == key)
}

pub(crate) fn is_bind_conf_key(key: &str) -> bool {
    let suffix = key
        .strip_prefix("mousebind")
        .or_else(|| key.strip_prefix("axisbind"))
        .or_else(|| key.strip_prefix("switchbind"))
        .or_else(|| key.strip_prefix("gesturebind"))
        .or_else(|| key.strip_prefix("bind"));
    suffix.is_some_and(is_valid_bind_flag_suffix)
}

fn is_valid_bind_flag_suffix(flags: &str) -> bool {
    flags
        .chars()
        .all(|ch| matches!(ch, 's' | 'l' | 'r' | 'p' | 'c' | 'n'))
}

pub(crate) fn rule_defer_reason(rule_type: &str) -> Option<&'static str> {
    match rule_type {
        "layer_rule" | "monitor_rule" | "device_rule" => {
            Some("rule matching beyond tag_rule and window_rule is not implemented yet")
        }
        _ => None,
    }
}

pub(crate) fn comma_list_allows_toml_array(key: &str) -> bool {
    matches!(
        lookup_global_option(key).map(|spec| spec.value_kind),
        Some(GlobalValueKind::CurveOrEasing | GlobalValueKind::StringList)
    ) || matches!(key, "source" | "source_optional" | "exec" | "exec_once")
}

pub(crate) fn parse_and_apply_global(
    targets: AppliedTargets<'_>,
    spec: &GlobalOptionSpec,
    value: &str,
    file: &str,
    line: usize,
    raw_line: &str,
    errors: &mut ConfigErrorStore,
) -> Option<&'static str> {
    match spec.handling {
        OptionHandling::Applied => {
            let key = spec.name;
            let raw = value.trim();
            let raw = match key {
                "button_map" if raw.eq_ignore_ascii_case("lmr") => "1",
                "button_map" if raw.eq_ignore_ascii_case("lrm") => "0",
                "mouse_accel_profile" | "trackpad_accel_profile" => {
                    match raw.to_ascii_lowercase().as_str() {
                        "default" => "0",
                        "flat" => "1",
                        "adaptive" => "2",
                        _ => raw,
                    }
                }
                _ => raw,
            };
            match key {
                "disable_trackpad" => {
                    if let Some(v) = parse_strict_bool(key, raw, file, line, raw_line, errors) {
                        targets.pointer.disable_trackpad = v;
                    }
                }
                "send_events_mode" | "button_map" => {
                    let max = if key == "button_map" { 1 } else { 2 };
                    if let Some(v) =
                        parse_ranged_i32(key, raw, 0, max, file, line, raw_line, errors)
                    {
                        if key == "button_map" {
                            targets.pointer.button_map = v;
                        } else {
                            targets.pointer.send_events = v;
                        }
                    }
                }
                "mouse_scroll_method"
                | "trackpad_scroll_method"
                | "mouse_scroll_button"
                | "trackpad_scroll_button"
                | "mouse_click_method"
                | "trackpad_click_method"
                | "mouse_send_events_mode"
                | "trackpad_send_events_mode" => {
                    let (device, field) = key.split_once('_').expect("device option");
                    let settings = if device == "mouse" {
                        &mut targets.pointer.mouse
                    } else {
                        &mut targets.pointer.trackpad
                    };
                    let (min, max) = match field {
                        "scroll_button" => (272, 279),
                        "scroll_method" => (0, 4),
                        _ => (0, 2),
                    };
                    if let Some(v) =
                        parse_ranged_i32(key, raw, min, max, file, line, raw_line, errors)
                    {
                        match field {
                            "scroll_button" => settings.scroll_button = v as u32,
                            "scroll_method" if v == 3 => errors.record_error(
                                Some(file),
                                line,
                                Some(raw_line),
                                format!("{key} requires one scroll method (0, 1, 2 or 4)"),
                            ),
                            "scroll_method" => settings.scroll_method = v,
                            // The safe input 0.9 API only exposes ButtonAreas and Clickfinger.
                            "click_method" if v == 0 => {
                                return Some(
                                    "disabling physical click methods is unsupported by the libinput binding",
                                );
                            }
                            "click_method" => settings.click_method = v,
                            _ => settings.send_events = v,
                        }
                    }
                }
                "tap_to_click" => {
                    if let Some(v) = parse_strict_bool(key, raw, file, line, raw_line, errors) {
                        targets.pointer.tap = v;
                    }
                }
                "tap_and_drag" => {
                    if let Some(v) = parse_strict_bool(key, raw, file, line, raw_line, errors) {
                        targets.pointer.drag = v;
                    }
                }
                "drag_lock" => {
                    if let Some(v) = parse_strict_bool(key, raw, file, line, raw_line, errors) {
                        targets.pointer.lock = v;
                    }
                }
                "trackpad_disable_while_typing" => {
                    if let Some(v) = parse_strict_bool(key, raw, file, line, raw_line, errors) {
                        targets.pointer.dwt = v;
                    }
                }
                "mouse_natural_scrolling" => {
                    if let Some(v) = parse_strict_bool(key, raw, file, line, raw_line, errors) {
                        targets.pointer.mouse.natural = v;
                    }
                }
                "mouse_left_handed" => {
                    if let Some(v) = parse_strict_bool(key, raw, file, line, raw_line, errors) {
                        targets.pointer.mouse.left = v;
                    }
                }
                "mouse_middle_button_emulation" => {
                    if let Some(v) = parse_strict_bool(key, raw, file, line, raw_line, errors) {
                        targets.pointer.mouse.middle = v;
                    }
                }
                "axis_bind_apply_timeout" => {
                    if let Some(v) =
                        parse_ranged_i32(key, raw, 0, 1000, file, line, raw_line, errors)
                    {
                        targets.pointer.timeout_ms = v as u32;
                    }
                }
                "axis_scroll_factor" | "trackpad_scroll_factor" => {
                    if let Some(v) =
                        parse_ranged_f32(key, raw, 0.1, 10., file, line, raw_line, errors)
                    {
                        if key == "axis_scroll_factor" {
                            targets.pointer.wheel_factor = v;
                        } else {
                            targets.pointer.finger_factor = v;
                        }
                    }
                }
                "mouse_accel_speed" => {
                    if let Some(v) =
                        parse_ranged_f32(key, raw, -1.0, 1.0, file, line, raw_line, errors)
                    {
                        targets.pointer.mouse.speed = v;
                    }
                }
                "mouse_accel_profile" => {
                    if let Some(v) = parse_ranged_i32(key, raw, 0, 2, file, line, raw_line, errors)
                    {
                        targets.pointer.mouse.profile = v;
                    }
                }
                "trackpad_natural_scrolling" => {
                    if let Some(v) = parse_strict_bool(key, raw, file, line, raw_line, errors) {
                        targets.pointer.trackpad.natural = v;
                    }
                }
                "trackpad_left_handed" => {
                    if let Some(v) = parse_strict_bool(key, raw, file, line, raw_line, errors) {
                        targets.pointer.trackpad.left = v;
                    }
                }
                "trackpad_middle_button_emulation" => {
                    if let Some(v) = parse_strict_bool(key, raw, file, line, raw_line, errors) {
                        targets.pointer.trackpad.middle = v;
                    }
                }
                "trackpad_accel_speed" => {
                    if let Some(v) =
                        parse_ranged_f32(key, raw, -1.0, 1.0, file, line, raw_line, errors)
                    {
                        targets.pointer.trackpad.speed = v;
                    }
                }
                "trackpad_accel_profile" => {
                    if let Some(v) = parse_ranged_i32(key, raw, 0, 2, file, line, raw_line, errors)
                    {
                        targets.pointer.trackpad.profile = v;
                    }
                }
                _ => {
                    if !apply_keyboard_option(
                        targets.keyboard,
                        targets.layout,
                        spec.name,
                        value,
                        file,
                        line,
                        raw_line,
                        errors,
                    ) {
                        apply_layout_option(
                            targets.layout,
                            spec.name,
                            value,
                            file,
                            line,
                            raw_line,
                            errors,
                        );
                    }
                }
            }
            None
        }
        OptionHandling::LoaderDirective => None,
        OptionHandling::Deferred(reason) => {
            validate_deferred_value(spec, value, file, line, raw_line, errors);
            Some(reason)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_keyboard_option(
    keyboard: &mut KeyboardConfig,
    layout: &mut LayoutConfig,
    key: &str,
    value: &str,
    file: &str,
    line: usize,
    raw_line: &str,
    errors: &mut ConfigErrorStore,
) -> bool {
    let trimmed = value.trim();
    match key {
        "xkb_rules_rules" => keyboard.rules = trimmed.to_owned(),
        "xkb_rules_model" => keyboard.model = trimmed.to_owned(),
        "xkb_rules_layout" => {
            layout.xkb_rules_layout = trimmed.to_owned();
            keyboard.layout = trimmed.to_owned();
        }
        "xkb_rules_variant" => keyboard.variant = trimmed.to_owned(),
        "xkb_rules_options" => {
            keyboard.options = (!trimmed.is_empty()).then(|| trimmed.to_owned());
        }
        "repeat_rate" => {
            if let Some(rate) =
                parse_ranged_i32(key, trimmed, 1, 1000, file, line, raw_line, errors)
            {
                keyboard.repeat_rate = rate;
            }
        }
        "repeat_delay" => {
            if let Some(delay) =
                parse_ranged_i32(key, trimmed, 1, 20000, file, line, raw_line, errors)
            {
                keyboard.repeat_delay = delay;
            }
        }
        _ => return false,
    }
    true
}

fn apply_layout_option(
    layout: &mut LayoutConfig,
    key: &str,
    value: &str,
    file: &str,
    line: usize,
    raw_line: &str,
    errors: &mut ConfigErrorStore,
) {
    let trimmed = value.trim();
    match key {
        "tag_num" => {
            if let Some(count) = parse_ranged_i32(
                key,
                trimmed,
                1,
                MAX_TAGS as i32,
                file,
                line,
                raw_line,
                errors,
            ) {
                layout.tag_count = count as usize;
            }
        }
        "tag_carousel" => {
            if let Some(value) = parse_strict_bool(key, trimmed, file, line, raw_line, errors) {
                layout.tag_carousel = value;
            }
        }
        "tag_gather" => {
            if let Some(value) = parse_strict_bool(key, trimmed, file, line, raw_line, errors) {
                layout.tag_gather = value;
            }
        }
        "gap_inner_horizontal" => {
            if let Some(v) = parse_ranged_i32(key, trimmed, 0, 1000, file, line, raw_line, errors) {
                layout.gap_inner_horizontal = v;
            }
        }
        "gap_inner_vertical" => {
            if let Some(v) = parse_ranged_i32(key, trimmed, 0, 1000, file, line, raw_line, errors) {
                layout.gap_inner_vertical = v;
            }
        }
        "gap_outer_horizontal" => {
            if let Some(v) = parse_ranged_i32(key, trimmed, 0, 1000, file, line, raw_line, errors) {
                layout.gap_outer_horizontal = v;
            }
        }
        "gap_outer_vertical" => {
            if let Some(v) = parse_ranged_i32(key, trimmed, 0, 1000, file, line, raw_line, errors) {
                layout.gap_outer_vertical = v;
            }
        }
        "idle_inhibit_when_fullscreen" => {
            if let Some(v) = parse_strict_bool(key, trimmed, file, line, raw_line, errors) {
                layout.idle_inhibit_when_fullscreen = v;
            }
        }
        "idle_inhibit_ignore_visible" => {
            if let Some(v) = parse_strict_bool(key, trimmed, file, line, raw_line, errors) {
                layout.idle_inhibit_ignore_visible = v;
            }
        }
        "sloppy_focus" => {
            if let Some(v) = parse_strict_bool(key, trimmed, file, line, raw_line, errors) {
                layout.sloppy_focus = v;
            }
        }
        "swipe_min_threshold" => {
            if let Some(v) =
                parse_ranged_f32(key, trimmed, 0., 100000., file, line, raw_line, errors)
            {
                layout.swipe_min_threshold = f64::from(v);
            }
        }
        "shadows" => {
            if let Some(v) = parse_strict_bool(key, trimmed, file, line, raw_line, errors) {
                layout.shadows = v;
            }
        }
        "shadow_only_floating" => {
            if let Some(v) = parse_strict_bool(key, trimmed, file, line, raw_line, errors) {
                layout.shadow_only_floating = v;
            }
        }
        "shadows_size" => {
            if let Some(v) = parse_ranged_i32(key, trimmed, 0, 4096, file, line, raw_line, errors) {
                layout.shadows_size = v;
            }
        }
        "shadows_blur" => {
            if let Some(v) = parse_ranged_i32(key, trimmed, 0, 4096, file, line, raw_line, errors) {
                layout.shadows_blur = v;
            }
        }
        "shadows_position_x" => {
            if let Some(v) =
                parse_ranged_i32(key, trimmed, -4096, 4096, file, line, raw_line, errors)
            {
                layout.shadows_position_x = v;
            }
        }
        "shadows_position_y" => {
            if let Some(v) =
                parse_ranged_i32(key, trimmed, -4096, 4096, file, line, raw_line, errors)
            {
                layout.shadows_position_y = v;
            }
        }
        "border_px" => {
            if let Some(v) = parse_ranged_i32(key, trimmed, 0, 200, file, line, raw_line, errors) {
                layout.border_px = v;
            }
        }
        "dim_enable" => {
            if let Some(v) = parse_strict_bool(key, trimmed, file, line, raw_line, errors) {
                layout.dim_enable = v;
            }
        }
        "monocle_no_border" => {
            if let Some(v) = parse_strict_bool(key, trimmed, file, line, raw_line, errors) {
                layout.monocle_no_border = v;
            }
        }
        "no_border_when_single" => {
            if let Some(v) = parse_strict_bool(key, trimmed, file, line, raw_line, errors) {
                layout.no_border_when_single = v;
            }
        }
        "focused_opacity" => {
            if let Some(v) = parse_ranged_f32(key, trimmed, 0., 1., file, line, raw_line, errors) {
                layout.focused_opacity = v;
            }
        }
        "unfocused_opacity" => {
            if let Some(v) = parse_ranged_f32(key, trimmed, 0., 1., file, line, raw_line, errors) {
                layout.unfocused_opacity = v;
            }
        }
        "dim_focused_color" => {
            if let Some(c) =
                parse_color(trimmed).filter(|c| c.to_premultiplied().iter().all(|n| n.is_finite()))
            {
                layout.dim_focused_color = c;
            } else {
                errors.record_error(
                    Some(file),
                    line,
                    Some(raw_line),
                    format!("invalid color for '{key}'"),
                );
            }
        }
        "dim_unfocused_color" => {
            if let Some(c) =
                parse_color(trimmed).filter(|c| c.to_premultiplied().iter().all(|n| n.is_finite()))
            {
                layout.dim_unfocused_color = c;
            } else {
                errors.record_error(
                    Some(file),
                    line,
                    Some(raw_line),
                    format!("invalid color for '{key}'"),
                );
            }
        }
        "focus_color" | "root_color" => {
            if let Some(c) =
                parse_color(trimmed).filter(|c| c.to_premultiplied().iter().all(|n| n.is_finite()))
            {
                if key == "root_color" {
                    layout.root_color = c;
                } else {
                    layout.focus_color = c;
                }
            } else {
                errors.record_error(
                    Some(file),
                    line,
                    Some(raw_line),
                    format!("invalid color for '{key}'"),
                );
            }
        }
        "shadows_color" | "scratchpad_color" | "maximized_screen_color" | "border_color" => {
            if let Some(c) =
                parse_color(trimmed).filter(|c| c.to_premultiplied().iter().all(|n| n.is_finite()))
            {
                match key {
                    "shadows_color" => layout.shadows_color = c,
                    "scratchpad_color" => layout.scratchpad_color = c,
                    "maximized_screen_color" => layout.maximized_screen_color = c,
                    _ => layout.border_color = c,
                }
            } else {
                errors.record_error(
                    Some(file),
                    line,
                    Some(raw_line),
                    format!("invalid color for '{key}'"),
                );
            }
        }
        "urgent_color" => {
            if let Some(c) =
                parse_color(trimmed).filter(|c| c.to_premultiplied().iter().all(|n| n.is_finite()))
            {
                layout.urgent_color = c;
            } else {
                errors.record_error(
                    Some(file),
                    line,
                    Some(raw_line),
                    format!("invalid color for '{key}'"),
                );
            }
        }
        "smart_gaps" => {
            if let Some(v) = parse_strict_bool(key, trimmed, file, line, raw_line, errors) {
                layout.smart_gaps = v;
            }
        }
        "monocle_no_gap" => {
            if let Some(v) = parse_strict_bool(key, trimmed, file, line, raw_line, errors) {
                layout.monocle_no_gap = v;
            }
        }
        "default_master_factor" => {
            if let Some(v) = parse_ranged_f32(key, trimmed, 0.1, 0.9, file, line, raw_line, errors)
            {
                layout.default_master_factor = v;
            }
        }
        "default_master_count" => {
            if let Some(v) = parse_ranged_i32(key, trimmed, 1, 1000, file, line, raw_line, errors) {
                layout.default_master_count = v as usize;
            }
        }
        "scroller_structs" => {
            if let Some(v) = parse_ranged_i32(key, trimmed, 0, 1000, file, line, raw_line, errors) {
                layout.scroller_structs = v;
            }
        }
        "scroller_default_proportion" => {
            if let Some(v) = parse_ranged_f32(key, trimmed, 0.1, 1.0, file, line, raw_line, errors)
            {
                layout.scroller_default_proportion = v;
            }
        }
        "scroller_default_proportion_single" => {
            if let Some(v) = parse_ranged_f32(key, trimmed, 0.1, 1.0, file, line, raw_line, errors)
            {
                layout.scroller_default_proportion_single = v;
            }
        }
        "scroller_ignore_proportion_single" => {
            if let Some(v) = parse_strict_bool(key, trimmed, file, line, raw_line, errors) {
                layout.scroller_ignore_proportion_single = v;
            }
        }
        "scroller_focus_center" => {
            if let Some(v) = parse_strict_bool(key, trimmed, file, line, raw_line, errors) {
                layout.scroller_focus_center = v;
            }
        }
        "scroller_prefer_center" => {
            if let Some(v) = parse_strict_bool(key, trimmed, file, line, raw_line, errors) {
                layout.scroller_prefer_center = v;
            }
        }
        "scroller_prefer_overspread" => {
            if let Some(v) = parse_strict_bool(key, trimmed, file, line, raw_line, errors) {
                layout.scroller_prefer_overspread = v;
            }
        }
        "scroller_proportion_preset" => {
            let mut presets = Vec::new();
            let mut valid = true;
            for item in trimmed.split(',') {
                let token = item.trim();
                if token.is_empty() {
                    errors.record_error(
                        Some(file),
                        line,
                        Some(raw_line),
                        "empty float element in 'scroller_proportion_preset'",
                    );
                    valid = false;
                    break;
                }
                if let Some(v) =
                    parse_ranged_f32(key, token, 0.1, 1.0, file, line, raw_line, errors)
                {
                    presets.push(v);
                } else {
                    valid = false;
                    break;
                }
            }
            if valid {
                layout.scroller_proportion_preset = presets;
            }
        }
        "edge_scroller_pointer_focus" => {
            if let Some(v) = parse_strict_bool(key, trimmed, file, line, raw_line, errors) {
                layout.edge_scroller_pointer_focus = v;
            }
        }
        "edge_scroller_focus_allow_speed" => {
            if let Some(v) =
                parse_ranged_f32(key, trimmed, 0.0, 1000.0, file, line, raw_line, errors)
            {
                layout.edge_scroller_focus_allow_speed = v;
            }
        }
        "dwindle_vertical_split" => {
            if let Some(v) = parse_ranged_i32(key, trimmed, 0, 2, file, line, raw_line, errors) {
                layout.dwindle_vertical_split = v;
            }
        }
        "dwindle_horizontal_split" => {
            if let Some(v) = parse_ranged_i32(key, trimmed, 0, 2, file, line, raw_line, errors) {
                layout.dwindle_horizontal_split = v;
            }
        }
        "dwindle_preserve_split" => {
            if let Some(v) = parse_strict_bool(key, trimmed, file, line, raw_line, errors) {
                layout.dwindle_preserve_split = v;
            }
        }
        "dwindle_smart_split" => {
            if let Some(v) = parse_strict_bool(key, trimmed, file, line, raw_line, errors) {
                layout.dwindle_smart_split = v;
            }
        }
        "dwindle_drop_simple_split" => {
            if let Some(v) = parse_strict_bool(key, trimmed, file, line, raw_line, errors) {
                layout.dwindle_drop_simple_split = v;
            }
        }
        "dwindle_manual_split" => {
            if let Some(v) = parse_strict_bool(key, trimmed, file, line, raw_line, errors) {
                layout.dwindle_manual_split = v;
            }
        }
        "dwindle_split_ratio" => {
            if let Some(v) =
                parse_ranged_f32(key, trimmed, 0.05, 0.95, file, line, raw_line, errors)
            {
                layout.dwindle_split_ratio = v;
            }
        }
        "view_current_to_back" => {
            if let Some(v) = parse_strict_bool(key, trimmed, file, line, raw_line, errors) {
                layout.view_current_to_back = v;
            }
        }
        "new_is_master" => {
            if let Some(v) = parse_strict_bool(key, trimmed, file, line, raw_line, errors) {
                layout.new_is_master = v;
            }
        }
        "center_master_overspread" => {
            if let Some(v) = parse_strict_bool(key, trimmed, file, line, raw_line, errors) {
                layout.center_master_overspread = v;
            }
        }
        "center_when_single_stack" => {
            if let Some(v) = parse_strict_bool(key, trimmed, file, line, raw_line, errors) {
                layout.center_when_single_stack = v;
            }
        }
        "focus_cross_monitor" => {
            if let Some(v) = parse_strict_bool(key, trimmed, file, line, raw_line, errors) {
                layout.focus_cross_monitor = v;
            }
        }
        "focus_direction_only_zone_overlap" => {
            if let Some(v) = parse_strict_bool(key, trimmed, file, line, raw_line, errors) {
                layout.focus_direction_only_zone_overlap = v;
            }
        }
        "exchange_cross_monitor" => {
            if let Some(v) = parse_strict_bool(key, trimmed, file, line, raw_line, errors) {
                layout.exchange_cross_monitor = v;
            }
        }
        "focus_cross_tag" => {
            if let Some(v) = parse_strict_bool(key, trimmed, file, line, raw_line, errors) {
                layout.focus_cross_tag = v;
            }
        }
        "circle_layout" => {
            let mut list = Vec::new();
            let mut valid = true;
            for item in trimmed.split(',') {
                let token = item.trim();
                if token.is_empty() {
                    errors.record_error(
                        Some(file),
                        line,
                        Some(raw_line),
                        "empty layout element in 'circle_layout'",
                    );
                    valid = false;
                    break;
                }
                if let Some(l) = Layout::from_name(token) {
                    list.push(l);
                } else {
                    errors.record_error(
                        Some(file),
                        line,
                        Some(raw_line),
                        format!("unknown layout '{token}' in 'circle_layout'"),
                    );
                    valid = false;
                    break;
                }
            }
            if valid {
                layout.circle_layout = list;
            }
        }
        _ => {}
    }
}

fn validate_deferred_value(
    spec: &GlobalOptionSpec,
    value: &str,
    file: &str,
    line: usize,
    raw_line: &str,
    errors: &mut ConfigErrorStore,
) {
    let trimmed = value.trim();
    match spec.value_kind {
        GlobalValueKind::BoolInt => {
            let _ = parse_strict_bool(spec.name, trimmed, file, line, raw_line, errors);
        }
        GlobalValueKind::BorderPx => {
            let _ = parse_ranged_i32(spec.name, trimmed, 0, 200, file, line, raw_line, errors);
        }
        GlobalValueKind::GapPx => {
            let _ = parse_ranged_i32(spec.name, trimmed, 0, 1000, file, line, raw_line, errors);
        }
        GlobalValueKind::Color => {
            if parse_color(trimmed).is_none() {
                errors.record_error(
                    Some(file),
                    line,
                    Some(raw_line),
                    format!("invalid color value '{trimmed}' for key '{}'", spec.name),
                );
            }
        }
        GlobalValueKind::CurveOrEasing => {
            if trimmed.contains(',') {
                let parts: Vec<_> = trimmed.split(',').map(str::trim).collect();
                if parts.len() != 4
                    || parts
                        .iter()
                        .any(|p| p.parse::<f64>().ok().is_none_or(|f| !f.is_finite()))
                {
                    errors.record_error(
                        Some(file),
                        line,
                        Some(raw_line),
                        format!(
                            "invalid animation curve '{trimmed}' for key '{}' (expected 4 finite numbers or named easing)",
                            spec.name
                        ),
                    );
                }
            } else if AnimationEasing::from_name(trimmed).is_none() {
                errors.record_error(
                    Some(file),
                    line,
                    Some(raw_line),
                    format!(
                        "unknown animation easing '{trimmed}' for key '{}'",
                        spec.name
                    ),
                );
            }
        }
        GlobalValueKind::Any
        | GlobalValueKind::MasterFactor
        | GlobalValueKind::MasterCount
        | GlobalValueKind::StringList => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn parse_ranged_i32(
    key: &str,
    raw: &str,
    min: i32,
    max: i32,
    file: &str,
    line: usize,
    raw_line: &str,
    errors: &mut ConfigErrorStore,
) -> Option<i32> {
    let Ok(value) = raw.parse::<i32>() else {
        errors.record_error(
            Some(file),
            line,
            Some(raw_line),
            format!("invalid integer value '{raw}' for key '{key}'"),
        );
        return None;
    };
    if !(min..=max).contains(&value) {
        errors.record_error(
            Some(file),
            line,
            Some(raw_line),
            format!("value {value} out of range {min}..={max} for key '{key}'"),
        );
        return None;
    }
    Some(value)
}

#[allow(clippy::too_many_arguments)]
fn parse_ranged_f32(
    key: &str,
    raw: &str,
    min: f32,
    max: f32,
    file: &str,
    line: usize,
    raw_line: &str,
    errors: &mut ConfigErrorStore,
) -> Option<f32> {
    let Ok(value) = raw.parse::<f32>() else {
        errors.record_error(
            Some(file),
            line,
            Some(raw_line),
            format!("invalid float value '{raw}' for key '{key}'"),
        );
        return None;
    };
    if !value.is_finite() || value < min || value > max {
        errors.record_error(
            Some(file),
            line,
            Some(raw_line),
            format!("value '{raw}' out of range {min}..={max} for key '{key}'"),
        );
        return None;
    }
    Some(value)
}

fn parse_strict_bool(
    key: &str,
    raw: &str,
    file: &str,
    line: usize,
    raw_line: &str,
    errors: &mut ConfigErrorStore,
) -> Option<bool> {
    if matches!(raw, "0" | "1")
        || raw.eq_ignore_ascii_case("true")
        || raw.eq_ignore_ascii_case("false")
        || raw.eq_ignore_ascii_case("yes")
        || raw.eq_ignore_ascii_case("no")
        || raw.eq_ignore_ascii_case("on")
        || raw.eq_ignore_ascii_case("off")
    {
        return parse_bool_int(raw).map(|v| v != 0);
    }
    errors.record_error(
        Some(file),
        line,
        Some(raw_line),
        format!("invalid boolean value '{raw}' for key '{key}' (expected 0/1 or true/false)"),
    );
    None
}

pub(crate) struct RuleField<'a> {
    pub(crate) key: &'a str,
    pub(crate) value: &'a str,
    pub(crate) line: usize,
    pub(crate) raw_line: &'a str,
}

pub(crate) struct DeferredNote {
    pub(crate) key: &'static str,
    pub(crate) line: usize,
    pub(crate) reason: &'static str,
}

/// Validates and parses key-value pairs for a `tag_rule` (from `.conf` or `[[rule.tag_rule]]`).
pub(crate) fn parse_tag_rule_pairs(
    fields: &[RuleField<'_>],
    file: &str,
    errors: &mut ConfigErrorStore,
) -> Option<(TagRuleConfig, Vec<DeferredNote>)> {
    let mut rule = TagRuleConfig::default();
    let mut deferred_notes: Vec<DeferredNote> = Vec::new();
    let mut has_error = false;

    for field in fields {
        let key = field.key.trim();
        let val = field.value.trim();
        let line = field.line;
        let raw_line = field.raw_line;
        match key {
            "id" => {
                if val == "*" {
                    rule.id_wildcard = true;
                    rule.id = None;
                } else if let Some(id) = parse_ranged_i32(
                    "tag_rule.id",
                    val,
                    0,
                    MAX_TAGS as i32,
                    file,
                    line,
                    raw_line,
                    errors,
                ) {
                    rule.id_wildcard = false;
                    rule.id = Some(id as u32);
                    if id == 0 {
                        deferred_notes.push(DeferredNote {
                            key: "tag_rule.id(0)",
                            line,
                            reason: "scratchpad tag layout rules are not implemented yet",
                        });
                    }
                } else {
                    has_error = true;
                }
            }
            "layout_name" => {
                if let Some(desc) = LayoutDescriptor::by_name(val) {
                    rule.layout_name = Some(desc.name.to_owned());
                } else {
                    errors.record_error(
                        Some(file),
                        line,
                        Some(raw_line),
                        format!("unknown layout '{val}' for key 'tag_rule.layout_name'"),
                    );
                    has_error = true;
                }
            }
            "master_count" => {
                if let Some(n) = parse_ranged_i32(
                    "tag_rule.master_count",
                    val,
                    1,
                    99,
                    file,
                    line,
                    raw_line,
                    errors,
                ) {
                    rule.master_count = Some(n as usize);
                } else {
                    has_error = true;
                }
            }
            "master_factor" => {
                if let Some(m) = parse_ranged_f32(
                    "tag_rule.master_factor",
                    val,
                    0.1,
                    0.9,
                    file,
                    line,
                    raw_line,
                    errors,
                ) {
                    rule.master_factor = Some(m);
                } else {
                    has_error = true;
                }
            }
            "monitor_name" => rule.monitor_name = Some(val.to_owned()),
            "monitor_make" => rule.monitor_make = Some(val.to_owned()),
            "monitor_model" => rule.monitor_model = Some(val.to_owned()),
            "monitor_serial" => rule.monitor_serial = Some(val.to_owned()),
            "no_render_border" => {
                if let Some(b) = parse_strict_bool(
                    "tag_rule.no_render_border",
                    val,
                    file,
                    line,
                    raw_line,
                    errors,
                ) {
                    rule.no_render_border = Some(b);
                } else {
                    has_error = true;
                }
            }
            "open_as_floating" => {
                if let Some(b) = parse_strict_bool(
                    "tag_rule.open_as_floating",
                    val,
                    file,
                    line,
                    raw_line,
                    errors,
                ) {
                    rule.open_as_floating = Some(b);
                } else {
                    has_error = true;
                }
            }
            "no_hide" => {
                if let Some(b) =
                    parse_strict_bool("tag_rule.no_hide", val, file, line, raw_line, errors)
                {
                    rule.no_hide = Some(b);
                    deferred_notes.push(DeferredNote {
                        key: "tag_rule.no_hide",
                        line,
                        reason: "tag no_hide visibility behavior is not implemented yet",
                    });
                } else {
                    has_error = true;
                }
            }
            "scroller_default_proportion" => {
                if let Some(v) = parse_ranged_f32(
                    "tag_rule.scroller_default_proportion",
                    val,
                    0.0,
                    1.0,
                    file,
                    line,
                    raw_line,
                    errors,
                ) {
                    rule.scroller_default_proportion = Some(v);
                } else {
                    has_error = true;
                }
            }
            "scroller_default_proportion_single" => {
                if let Some(v) = parse_ranged_f32(
                    "tag_rule.scroller_default_proportion_single",
                    val,
                    0.0,
                    1.0,
                    file,
                    line,
                    raw_line,
                    errors,
                ) {
                    rule.scroller_default_proportion_single = Some(v);
                } else {
                    has_error = true;
                }
            }
            "scroller_ignore_proportion_single" => {
                if let Some(v) = parse_strict_bool(
                    "tag_rule.scroller_ignore_proportion_single",
                    val,
                    file,
                    line,
                    raw_line,
                    errors,
                ) {
                    rule.scroller_ignore_proportion_single = Some(v);
                } else {
                    has_error = true;
                }
            }
            other => {
                errors.record_error(
                    Some(file),
                    line,
                    Some(raw_line),
                    format!("unknown tag rule option '{other}' under key 'tag_rule'"),
                );
                has_error = true;
            }
        }
    }

    if has_error {
        None
    } else {
        Some((rule, deferred_notes))
    }
}
