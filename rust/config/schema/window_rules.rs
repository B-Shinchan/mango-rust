use fancy_regex::Regex;

use super::{DeferredNote, RuleField, parse_ranged_f32, parse_strict_bool};
use crate::{
    common::types::MAX_TAGS,
    config::{WindowRuleConfig, error_store::ConfigErrorStore},
    tags::TagSet,
};

#[derive(Clone, Copy)]
enum WindowRuleValueKind {
    BoolInt,
    UnitFloat,
    NonEmpty,
    GlobalKeyBinding,
}

const DEFER_WIN_RULE_PLACEMENT: &str = "window_rule placement/size/monitor properties are pending";
const DEFER_WIN_RULE_STATE: &str =
    "window_rule presentation, scratchpad, global, and focus flags are pending";
const DEFER_WIN_RULE_VISUAL: &str =
    "window_rule borders, radius, blur, shadows, opacity, and animations are pending";
const DEFER_WIN_RULE_BEHAVIOR: &str = "window_rule scroller proportions, swallow, CSD, inhibit, tearing, and keybinding flags are pending";

const UNSUPPORTED_WINDOW_RULE_FIELDS: &[(&str, &str, WindowRuleValueKind, &str)] = &[
    (
        "monitor",
        "window_rule.monitor",
        WindowRuleValueKind::NonEmpty,
        DEFER_WIN_RULE_PLACEMENT,
    ),
    (
        "no_size_hint",
        "window_rule.no_size_hint",
        WindowRuleValueKind::BoolInt,
        DEFER_WIN_RULE_PLACEMENT,
    ),
    (
        "is_fake_fullscreen",
        "window_rule.is_fake_fullscreen",
        WindowRuleValueKind::BoolInt,
        DEFER_WIN_RULE_STATE,
    ),
    (
        "is_named_scratchpad",
        "window_rule.is_named_scratchpad",
        WindowRuleValueKind::BoolInt,
        DEFER_WIN_RULE_STATE,
    ),
    (
        "is_global",
        "window_rule.is_global",
        WindowRuleValueKind::BoolInt,
        DEFER_WIN_RULE_STATE,
    ),
    (
        "is_unmanaged_global",
        "window_rule.is_unmanaged_global",
        WindowRuleValueKind::BoolInt,
        DEFER_WIN_RULE_STATE,
    ),
    (
        "is_overlay",
        "window_rule.is_overlay",
        WindowRuleValueKind::BoolInt,
        DEFER_WIN_RULE_STATE,
    ),
    (
        "stay_focused",
        "window_rule.stay_focused",
        WindowRuleValueKind::BoolInt,
        DEFER_WIN_RULE_STATE,
    ),
    (
        "force_fake_maximize",
        "window_rule.force_fake_maximize",
        WindowRuleValueKind::BoolInt,
        DEFER_WIN_RULE_STATE,
    ),
    (
        "force_tiled_state",
        "window_rule.force_tiled_state",
        WindowRuleValueKind::BoolInt,
        DEFER_WIN_RULE_STATE,
    ),
    (
        "ignore_maximize",
        "window_rule.ignore_maximize",
        WindowRuleValueKind::BoolInt,
        DEFER_WIN_RULE_STATE,
    ),
    (
        "ignore_minimize",
        "window_rule.ignore_minimize",
        WindowRuleValueKind::BoolInt,
        DEFER_WIN_RULE_STATE,
    ),
    (
        "no_radius",
        "window_rule.no_radius",
        WindowRuleValueKind::BoolInt,
        DEFER_WIN_RULE_VISUAL,
    ),
    (
        "no_animation",
        "window_rule.no_animation",
        WindowRuleValueKind::BoolInt,
        DEFER_WIN_RULE_VISUAL,
    ),
    (
        "no_blur",
        "window_rule.no_blur",
        WindowRuleValueKind::BoolInt,
        DEFER_WIN_RULE_VISUAL,
    ),
    (
        "no_fade_in",
        "window_rule.no_fade_in",
        WindowRuleValueKind::BoolInt,
        DEFER_WIN_RULE_VISUAL,
    ),
    (
        "no_fade_out",
        "window_rule.no_fade_out",
        WindowRuleValueKind::BoolInt,
        DEFER_WIN_RULE_VISUAL,
    ),
    (
        "animation_type_open",
        "window_rule.animation_type_open",
        WindowRuleValueKind::NonEmpty,
        DEFER_WIN_RULE_VISUAL,
    ),
    (
        "animation_type_close",
        "window_rule.animation_type_close",
        WindowRuleValueKind::NonEmpty,
        DEFER_WIN_RULE_VISUAL,
    ),
    (
        "force_render",
        "window_rule.force_render",
        WindowRuleValueKind::BoolInt,
        DEFER_WIN_RULE_VISUAL,
    ),
    (
        "shield_when_capture",
        "window_rule.shield_when_capture",
        WindowRuleValueKind::BoolInt,
        DEFER_WIN_RULE_VISUAL,
    ),
    (
        "scroller_proportion",
        "window_rule.scroller_proportion",
        WindowRuleValueKind::UnitFloat,
        DEFER_WIN_RULE_BEHAVIOR,
    ),
    (
        "scroller_proportion_single",
        "window_rule.scroller_proportion_single",
        WindowRuleValueKind::UnitFloat,
        DEFER_WIN_RULE_BEHAVIOR,
    ),
    (
        "is_term",
        "window_rule.is_term",
        WindowRuleValueKind::BoolInt,
        DEFER_WIN_RULE_BEHAVIOR,
    ),
    (
        "no_swallow",
        "window_rule.no_swallow",
        WindowRuleValueKind::BoolInt,
        DEFER_WIN_RULE_BEHAVIOR,
    ),
    (
        "allow_shortcuts_inhibit",
        "window_rule.allow_shortcuts_inhibit",
        WindowRuleValueKind::BoolInt,
        DEFER_WIN_RULE_BEHAVIOR,
    ),
    (
        "confine_pointer",
        "window_rule.confine_pointer",
        WindowRuleValueKind::BoolInt,
        DEFER_WIN_RULE_BEHAVIOR,
    ),
    (
        "idle_inhibit_when_focus",
        "window_rule.idle_inhibit_when_focus",
        WindowRuleValueKind::BoolInt,
        DEFER_WIN_RULE_BEHAVIOR,
    ),
    (
        "vrr_only_fullscreen",
        "window_rule.vrr_only_fullscreen",
        WindowRuleValueKind::BoolInt,
        DEFER_WIN_RULE_BEHAVIOR,
    ),
    (
        "force_tearing",
        "window_rule.force_tearing",
        WindowRuleValueKind::BoolInt,
        DEFER_WIN_RULE_BEHAVIOR,
    ),
    (
        "global_key_binding",
        "window_rule.global_key_binding",
        WindowRuleValueKind::GlobalKeyBinding,
        DEFER_WIN_RULE_BEHAVIOR,
    ),
];

/// Validates and parses key-value pairs for `window_rule` or `window_rule_once`.
pub(crate) fn parse_window_rule_pairs(
    fields: &[RuleField<'_>],
    once: bool,
    file: &str,
    errors: &mut ConfigErrorStore,
) -> Option<(WindowRuleConfig, Vec<DeferredNote>)> {
    let mut app_id: Option<String> = None;
    let mut app_id_regex: Option<Regex> = None;
    let mut title: Option<String> = None;
    let mut title_regex: Option<Regex> = None;
    let mut is_floating: Option<bool> = None;
    let mut is_fullscreen: Option<bool> = None;
    let mut is_maximized: Option<bool> = None;
    let mut is_open_silent: Option<bool> = None;
    let mut is_tag_silent: Option<bool> = None;
    let mut no_focus: Option<bool> = None;
    let mut no_border: Option<bool> = None;
    let mut no_shadow: Option<bool> = None;
    let mut no_force_center: Option<bool> = None;
    let mut activation_bypass = None;
    let mut allow_csd: Option<bool> = None;
    let mut width: Option<f32> = None;
    let mut height: Option<f32> = None;
    let mut offset_x: Option<i32> = None;
    let mut offset_y: Option<i32> = None;
    let mut focused_opacity: Option<f32> = None;
    let mut unfocused_opacity: Option<f32> = None;
    let mut tags_mask: Option<u32> = None;
    let mut deferred_notes: Vec<DeferredNote> = Vec::new();
    let mut has_error = false;
    let rule_name = if once {
        "window_rule_once"
    } else {
        "window_rule"
    };

    for field in fields {
        let key = field.key.trim();
        let val = field.value.trim();
        let line = field.line;
        let raw_line = field.raw_line;
        match key {
            "app_id" => match Regex::new(val) {
                Ok(re) => {
                    app_id = Some(val.to_owned());
                    app_id_regex = Some(re);
                }
                Err(err) => {
                    errors.record_error(
                        Some(file),
                        line,
                        Some(raw_line),
                        format!("invalid regex '{val}' for key 'window_rule.app_id': {err}"),
                    );
                    has_error = true;
                }
            },
            "title" => match Regex::new(val) {
                Ok(re) => {
                    title = Some(val.to_owned());
                    title_regex = Some(re);
                }
                Err(err) => {
                    errors.record_error(
                        Some(file),
                        line,
                        Some(raw_line),
                        format!("invalid regex '{val}' for key 'window_rule.title': {err}"),
                    );
                    has_error = true;
                }
            },
            "is_floating" | "is_fullscreen" | "is_maximized" | "is_open_silent"
            | "is_tag_silent" | "no_focus" | "no_border" | "no_shadow" | "no_force_center"
            | "activation_bypass" | "allow_csd" => {
                let (property, label) = match key {
                    "is_floating" => (&mut is_floating, "window_rule.is_floating"),
                    "is_fullscreen" => (&mut is_fullscreen, "window_rule.is_fullscreen"),
                    "is_maximized" => (&mut is_maximized, "window_rule.is_maximized"),
                    "is_open_silent" => (&mut is_open_silent, "window_rule.is_open_silent"),
                    "is_tag_silent" => (&mut is_tag_silent, "window_rule.is_tag_silent"),
                    "no_focus" => (&mut no_focus, "window_rule.no_focus"),
                    "no_border" => (&mut no_border, "window_rule.no_border"),
                    "no_shadow" => (&mut no_shadow, "window_rule.no_shadow"),
                    "no_force_center" => (&mut no_force_center, "window_rule.no_force_center"),
                    "activation_bypass" => {
                        (&mut activation_bypass, "window_rule.activation_bypass")
                    }
                    _ => (&mut allow_csd, "window_rule.allow_csd"),
                };
                if let Some(value) = parse_strict_bool(label, val, file, line, raw_line, errors) {
                    *property = Some(value);
                } else {
                    has_error = true;
                }
            }
            "width" | "height" => {
                let label = if key == "width" {
                    "window_rule.width"
                } else {
                    "window_rule.height"
                };
                match val.parse::<f32>() {
                    Ok(v) if v.is_finite() && v > 0.0 => {
                        if key == "width" {
                            width = Some(v);
                        } else {
                            height = Some(v);
                        }
                    }
                    _ => {
                        errors.record_error(
                            Some(file),
                            line,
                            Some(raw_line),
                            format!("invalid positive number '{val}' for key '{label}'"),
                        );
                        has_error = true;
                    }
                }
            }
            "offset_x" | "offset_y" => {
                let label = if key == "offset_x" {
                    "window_rule.offset_x"
                } else {
                    "window_rule.offset_y"
                };
                match val.parse::<i32>() {
                    Ok(v) => {
                        if key == "offset_x" {
                            offset_x = Some(v);
                        } else {
                            offset_y = Some(v);
                        }
                    }
                    Err(_) => {
                        errors.record_error(
                            Some(file),
                            line,
                            Some(raw_line),
                            format!("invalid integer value '{val}' for key '{label}'"),
                        );
                        has_error = true;
                    }
                }
            }
            "focused_opacity" | "unfocused_opacity" => {
                let label = if key == "focused_opacity" {
                    "window_rule.focused_opacity"
                } else {
                    "window_rule.unfocused_opacity"
                };
                if let Some(v) =
                    parse_ranged_f32(label, val, 0.0, 1.0, file, line, raw_line, errors)
                {
                    if key == "focused_opacity" {
                        focused_opacity = Some(v);
                    } else {
                        unfocused_opacity = Some(v);
                    }
                } else {
                    has_error = true;
                }
            }
            "tags" => {
                if val == "0" {
                    deferred_notes.push(DeferredNote {
                        key: "window_rule.tags(0)",
                        line,
                        reason: "scratchpad tag assignment (tags:0) in window_rule is pending",
                    });
                } else if let Some(parsed) = TagSet::parse(val) {
                    tags_mask = Some(tags_mask.unwrap_or(0) | parsed.bits());
                } else {
                    errors.record_error(
                        Some(file),
                        line,
                        Some(raw_line),
                        format!(
                            "invalid tag mask '{val}' for key 'window_rule.tags' (expected 0 or 1..={MAX_TAGS} separated by '|')"
                        ),
                    );
                    has_error = true;
                }
            }
            other => {
                if let Some((_, full_key, kind, reason)) = UNSUPPORTED_WINDOW_RULE_FIELDS
                    .iter()
                    .find(|&&(k, _, _, _)| k == other)
                {
                    let valid = match kind {
                        WindowRuleValueKind::BoolInt => {
                            parse_strict_bool(full_key, val, file, line, raw_line, errors).is_some()
                        }
                        WindowRuleValueKind::UnitFloat => {
                            parse_ranged_f32(full_key, val, 0.0, 1.0, file, line, raw_line, errors)
                                .is_some()
                        }
                        WindowRuleValueKind::NonEmpty => {
                            if val.is_empty() {
                                errors.record_error(
                                    Some(file),
                                    line,
                                    Some(raw_line),
                                    format!("empty value for key '{full_key}'"),
                                );
                                false
                            } else {
                                true
                            }
                        }
                        WindowRuleValueKind::GlobalKeyBinding => {
                            if val
                                .split_once('-')
                                .is_some_and(|(m, k)| !m.trim().is_empty() && !k.trim().is_empty())
                            {
                                true
                            } else {
                                errors.record_error(
                                    Some(file),
                                    line,
                                    Some(raw_line),
                                    format!(
                                        "invalid keybinding '{val}' for key '{full_key}' (expected MOD-KEY)"
                                    ),
                                );
                                false
                            }
                        }
                    };
                    if valid {
                        deferred_notes.push(DeferredNote {
                            key: full_key,
                            line,
                            reason,
                        });
                    } else {
                        has_error = true;
                    }
                } else {
                    errors.record_error(
                        Some(file),
                        line,
                        Some(raw_line),
                        format!("unknown window rule option '{other}' under key '{rule_name}'"),
                    );
                    has_error = true;
                }
            }
        }
    }

    if has_error {
        None
    } else {
        Some((
            WindowRuleConfig {
                once,
                app_id,
                title,
                is_floating,
                is_fullscreen,
                is_maximized,
                is_open_silent,
                is_tag_silent,
                no_focus,
                no_border,
                no_shadow,
                no_force_center,
                activation_bypass,
                allow_csd,
                width,
                height,
                offset_x,
                offset_y,
                focused_opacity,
                unfocused_opacity,
                tags_mask,
                app_id_regex,
                title_regex,
            },
            deferred_notes,
        ))
    }
}
