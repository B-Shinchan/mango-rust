//! Layout table, default tag names, and animation curve / easing definitions matching C `preset.c`.

use crate::common::types::MAX_TAGS;

/// Built-in default tag labels (`"1"` .. `"31"`).
pub const PRESET_TAGS: [&str; MAX_TAGS] = [
    "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15", "16", "17",
    "18", "19", "20", "21", "22", "23", "24", "25", "26", "27", "28", "29", "30", "31",
];

/// Fallback XKB rules matching `xkb_fallback_rules` in C `preset.c`.
pub const XKB_FALLBACK_LAYOUT: &str = "us";

/// Numeric layout identifiers matching `enum` in `include/mango/layout/layout.h`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum LayoutId {
    Tile = 0,
    Scroller = 1,
    Grid = 2,
    Monocle = 3,
    Deck = 4,
    CenterTile = 5,
    VerticalScroller = 6,
    VerticalTile = 7,
    VerticalGrid = 8,
    VerticalDeck = 9,
    RightTile = 10,
    Dwindle = 11,
    Fair = 12,
    VerticalFair = 13,
}

/// Metadata for a single shipped window layout entry matching `layouts[]` in `src/layout/arrange.c`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayoutDescriptor {
    pub id: LayoutId,
    pub symbol: &'static str,
    pub name: &'static str,
}

/// Ordered table of all 14 layouts matching `Layout layouts[14]` in C `src/layout/arrange.c`.
/// Note: `RightTile` occupies index 6 (between `CenterTile` and `VerticalScroller`),
/// affecting layout cycling order via `switch_layout`.
pub const LAYOUTS: [LayoutDescriptor; 14] = [
    LayoutDescriptor {
        id: LayoutId::Tile,
        symbol: "T",
        name: "tile",
    },
    LayoutDescriptor {
        id: LayoutId::Scroller,
        symbol: "S",
        name: "scroller",
    },
    LayoutDescriptor {
        id: LayoutId::Grid,
        symbol: "G",
        name: "grid",
    },
    LayoutDescriptor {
        id: LayoutId::Monocle,
        symbol: "M",
        name: "monocle",
    },
    LayoutDescriptor {
        id: LayoutId::Deck,
        symbol: "K",
        name: "deck",
    },
    LayoutDescriptor {
        id: LayoutId::CenterTile,
        symbol: "CT",
        name: "center_tile",
    },
    LayoutDescriptor {
        id: LayoutId::RightTile,
        symbol: "RT",
        name: "right_tile",
    },
    LayoutDescriptor {
        id: LayoutId::VerticalScroller,
        symbol: "VS",
        name: "vertical_scroller",
    },
    LayoutDescriptor {
        id: LayoutId::VerticalTile,
        symbol: "VT",
        name: "vertical_tile",
    },
    LayoutDescriptor {
        id: LayoutId::VerticalGrid,
        symbol: "VG",
        name: "vertical_grid",
    },
    LayoutDescriptor {
        id: LayoutId::VerticalDeck,
        symbol: "VK",
        name: "vertical_deck",
    },
    LayoutDescriptor {
        id: LayoutId::Dwindle,
        symbol: "DW",
        name: "dwindle",
    },
    LayoutDescriptor {
        id: LayoutId::Fair,
        symbol: "F",
        name: "fair",
    },
    LayoutDescriptor {
        id: LayoutId::VerticalFair,
        symbol: "VF",
        name: "vertical_fair",
    },
];

impl LayoutDescriptor {
    /// Looks up a layout descriptor by canonical config/IPC name (`"tile"`, `"dwindle"`, etc.).
    #[must_use]
    pub fn by_name(name: &str) -> Option<&'static Self> {
        LAYOUTS.iter().find(|entry| entry.name == name)
    }

    /// Looks up a layout descriptor by `LayoutId`.
    #[must_use]
    pub fn by_id(id: LayoutId) -> &'static Self {
        LAYOUTS
            .iter()
            .find(|entry| entry.id == id)
            .expect("all LayoutId variants exist in LAYOUTS")
    }

    /// Returns the index within the `LAYOUTS` cycling table.
    #[must_use]
    pub fn cycle_index(id: LayoutId) -> usize {
        LAYOUTS
            .iter()
            .position(|entry| entry.id == id)
            .expect("all LayoutId variants exist in LAYOUTS")
    }
}

/// Client/layer open and close animation modes matching `ANIM_TYPE_*`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AnimationEffectType {
    #[default]
    Unset,
    None,
    Fade,
    Slide,
    Zoom,
    Unknown,
}

impl AnimationEffectType {
    /// Parses a string animation type matching `animation_type_from_string()`.
    #[must_use]
    pub fn from_config_str(value: &str) -> Self {
        match value {
            "" => Self::Unset,
            "none" => Self::None,
            "fade" => Self::Fade,
            "slide" => Self::Slide,
            "zoom" => Self::Zoom,
            _ => Self::Unknown,
        }
    }
}

/// Named easing functions matching `enum animation_easing` in `include/mango/animation/common.h`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AnimationEasing {
    Linear,
    EaseInSine,
    EaseOutSine,
    EaseInOutSine,
    EaseInQuad,
    EaseOutQuad,
    EaseInOutQuad,
    EaseInCubic,
    EaseOutCubic,
    EaseInOutCubic,
    EaseInQuart,
    EaseOutQuart,
    EaseInOutQuart,
    EaseInQuint,
    EaseOutQuint,
    EaseInOutQuint,
    EaseInExpo,
    EaseOutExpo,
    EaseInOutExpo,
    EaseInCirc,
    EaseOutCirc,
    EaseInOutCirc,
    EaseInBack,
    EaseOutBack,
    EaseInOutBack,
    EaseInElastic,
    EaseOutElastic,
    EaseInOutElastic,
    EaseInBounce,
    EaseOutBounce,
    EaseInOutBounce,
    Snappy,
}

impl AnimationEasing {
    /// Parses case-insensitively with C's underscore/hyphen stripping (`parse_named_easing`).
    #[must_use]
    pub fn from_name(raw: &str) -> Option<Self> {
        let normalized: String = raw
            .chars()
            .filter(|c| *c != '_' && *c != '-' && !c.is_ascii_whitespace())
            .map(|c| c.to_ascii_lowercase())
            .collect();
        match normalized.as_str() {
            "linear" => Some(Self::Linear),
            "easeinsine" => Some(Self::EaseInSine),
            "easeoutsine" => Some(Self::EaseOutSine),
            "easeinoutsine" => Some(Self::EaseInOutSine),
            "easeinquad" => Some(Self::EaseInQuad),
            "easeoutquad" | "quad" => Some(Self::EaseOutQuad),
            "easeinoutquad" => Some(Self::EaseInOutQuad),
            "easeincubic" | "easein" => Some(Self::EaseInCubic),
            "easeoutcubic" | "cubic" | "ease" | "easeout" => Some(Self::EaseOutCubic),
            "easeinoutcubic" | "easeinout" => Some(Self::EaseInOutCubic),
            "easeinquart" => Some(Self::EaseInQuart),
            "easeoutquart" | "quart" => Some(Self::EaseOutQuart),
            "easeinoutquart" => Some(Self::EaseInOutQuart),
            "easeinquint" => Some(Self::EaseInQuint),
            "easeoutquint" | "quint" => Some(Self::EaseOutQuint),
            "easeinoutquint" => Some(Self::EaseInOutQuint),
            "easeinexpo" => Some(Self::EaseInExpo),
            "easeoutexpo" | "expo" => Some(Self::EaseOutExpo),
            "easeinoutexpo" => Some(Self::EaseInOutExpo),
            "easeincirc" => Some(Self::EaseInCirc),
            "easeoutcirc" | "circ" => Some(Self::EaseOutCirc),
            "easeinoutcirc" => Some(Self::EaseInOutCirc),
            "easeinback" => Some(Self::EaseInBack),
            "easeoutback" | "back" | "overshoot" => Some(Self::EaseOutBack),
            "easeinoutback" => Some(Self::EaseInOutBack),
            "easeinelastic" => Some(Self::EaseInElastic),
            "easeoutelastic" | "elastic" => Some(Self::EaseOutElastic),
            "easeinoutelastic" => Some(Self::EaseInOutElastic),
            "easeinbounce" => Some(Self::EaseInBounce),
            "easeoutbounce" | "bounce" => Some(Self::EaseOutBounce),
            "easeinoutbounce" => Some(Self::EaseInOutBounce),
            "snappy" | "default" => Some(Self::Snappy),
            _ => None,
        }
    }
}

/// Parametric animation timing curve (either cubic-bezier control points or a named easing).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AnimationCurve {
    Bezier([f64; 4]),
    Named(AnimationEasing),
}

impl Default for AnimationCurve {
    fn default() -> Self {
        Self::Bezier([0.46, 1.0, 0.29, 0.99])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_cycle_order_preserves_right_tile_position() {
        assert_eq!(LAYOUTS.len(), 14);
        assert_eq!(LAYOUTS[6].id, LayoutId::RightTile);
        assert_eq!(LAYOUTS[6].name, "right_tile");
        assert_eq!(LAYOUTS[6].symbol, "RT");
    }

    #[test]
    fn easing_names_normalize_separators() {
        assert_eq!(
            AnimationEasing::from_name("ease_out-cubic"),
            Some(AnimationEasing::EaseOutCubic)
        );
        assert_eq!(
            AnimationEasing::from_name("SNAPPY"),
            Some(AnimationEasing::Snappy)
        );
        assert_eq!(AnimationEasing::from_name("unknown"), None);
    }
}
