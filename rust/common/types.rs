//! Core geometry, color, layer, direction, and animation identifiers matching Mango `0.19.13`.

/// Maximum number of numbered tags supported (`1..=31`, bit 31 reserved for special tag 0).
pub const MAX_TAGS: usize = 31;

/// Bitmask selecting the special scratchpad workspace (`tag0`).
pub const TAG0_MASK: u32 = 1u32 << 31;

/// Compute the active tag bitmask for `tag_num` (`1..=31`).
#[must_use]
pub const fn tag_mask(tag_num: u32) -> u32 {
    if tag_num == 0 {
        0
    } else if tag_num >= 31 {
        0x7fff_ffff
    } else {
        (1u32 << tag_num) - 1
    }
}

/// Signed integer axis-aligned rectangle matching C `struct wlr_box`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BoxI32 {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl BoxI32 {
    /// Returns a new rectangle.
    #[must_use]
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// Returns `true` when width or height is non-positive.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.width <= 0 || self.height <= 0
    }

    /// Returns `true` if logical point `(px, py)` lies inside this rectangle.
    #[must_use]
    pub const fn contains_point(self, px: i32, py: i32) -> bool {
        !self.is_empty()
            && px >= self.x
            && px < self.x.saturating_add(self.width)
            && py >= self.y
            && py < self.y.saturating_add(self.height)
    }

    /// Computes the intersection rectangle with `other`, returning an empty box if disjoint.
    #[must_use]
    pub fn intersect(self, other: Self) -> Self {
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        let x1 = self
            .x
            .saturating_add(self.width)
            .min(other.x.saturating_add(other.width));
        let y1 = self
            .y
            .saturating_add(self.height)
            .min(other.y.saturating_add(other.height));
        Self::new(x0, y0, (x1 - x0).max(0), (y1 - y0).max(0))
    }

    /// Clamps rectangle dimensions and origin so it stays within `bounds`.
    #[must_use]
    pub fn clamp_within(self, bounds: Self) -> Self {
        if bounds.is_empty() {
            return Self::default();
        }
        let width = self.width.clamp(1, bounds.width);
        let height = self.height.clamp(1, bounds.height);
        let max_x = bounds.x.saturating_add(bounds.width - width);
        let max_y = bounds.y.saturating_add(bounds.height - height);
        Self::new(
            self.x.clamp(bounds.x, max_x),
            self.y.clamp(bounds.y, max_y),
            width,
            height,
        )
    }

    /// Converts to a Smithay logical rectangle.
    #[must_use]
    pub fn to_smithay(self) -> smithay::utils::Rectangle<i32, smithay::utils::Logical> {
        smithay::utils::Rectangle::new((self.x, self.y).into(), (self.width, self.height).into())
    }

    /// Converts from a Smithay logical rectangle.
    #[must_use]
    pub fn from_smithay(rect: smithay::utils::Rectangle<i32, smithay::utils::Logical>) -> Self {
        Self::new(rect.loc.x, rect.loc.y, rect.size.w, rect.size.h)
    }
}

/// Non-premultiplied RGBA floating color (`0.0..=1.0` per channel).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ColorRgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl ColorRgba {
    /// Creates an RGBA color from `[0.0, 1.0]` channel values.
    #[must_use]
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    /// Creates an RGBA color from an `0xRRGGBBAA` 32-bit packed integer.
    #[must_use]
    pub fn from_u32_rgba(rgba: u32) -> Self {
        Self {
            r: ((rgba >> 24) & 0xff) as f32 / 255.0,
            g: ((rgba >> 16) & 0xff) as f32 / 255.0,
            b: ((rgba >> 8) & 0xff) as f32 / 255.0,
            a: (rgba & 0xff) as f32 / 255.0,
        }
    }

    /// Converts to `[r, g, b, a]` straight-alpha array.
    #[must_use]
    pub const fn to_array(self) -> [f32; 4] {
        [self.r, self.g, self.b, self.a]
    }

    /// Converts to premultiplied `[r*a, g*a, b*a, a]` array expected by SceneFX/GLES compositing.
    #[must_use]
    pub const fn to_premultiplied(self) -> [f32; 4] {
        [self.r * self.a, self.g * self.a, self.b * self.a, self.a]
    }

    /// Packs back to `0xRRGGBBAA`.
    #[must_use]
    pub fn to_u32_rgba(self) -> u32 {
        let ch = |v: f32| -> u32 { (v.clamp(0.0, 1.0) * 255.0).round() as u32 };
        (ch(self.r) << 24) | (ch(self.g) << 16) | (ch(self.b) << 8) | ch(self.a)
    }

    /// Formats as lowercase `#rrggbbaa`.
    #[must_use]
    pub fn to_hex_string(self) -> String {
        format!("#{:08x}", self.to_u32_rgba())
    }
}

/// Scene stacking layer buckets matching `enum SceneLayer` in C `types.h`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(usize)]
pub enum SceneLayer {
    Bg = 0,
    Bottom = 1,
    Tile = 2,
    Float = 3,
    Group = 4,
    Top = 5,
    Fullscreen = 6,
    SpecialOverlay = 7,
    FadeOut = 8,
    Lock = 9,
}

/// Total number of compositor scene layer trees.
pub const NUM_LAYERS: usize = 10;

/// Cardinal directions matching wlroots `WLR_DIRECTION_*` plus cycle/unset markers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Direction {
    Up,
    Down,
    Left,
    Right,
    Next,
    Prev,
    Unset,
}

/// Three-valued override used for window tearing or optional rule states.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TriState {
    #[default]
    Unspecified,
    Enabled,
    Disabled,
}

/// Animation phase category matching C `enum animation_type`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AnimationKind {
    None,
    Open,
    Move,
    Close,
    Tag,
    Focus,
    OpaFadeIn,
    OpaFadeOut,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_round_trips_rgba_channels() {
        let c = ColorRgba::from_u32_rgba(0x55aa_ee80);
        assert_eq!(c.to_u32_rgba(), 0x55aa_ee80);
        assert_eq!(c.to_hex_string(), "#55aaee80");
        let premul = c.to_premultiplied();
        assert!((premul[3] - (128.0 / 255.0)).abs() < 1e-4);
    }

    #[test]
    fn rect_intersection_and_clamp_behave_cleanly() {
        let screen = BoxI32::new(0, 0, 1920, 1080);
        let off = BoxI32::new(1800, 1000, 300, 200);
        assert_eq!(off.clamp_within(screen), BoxI32::new(1620, 880, 300, 200));
        assert_eq!(
            screen.intersect(off),
            BoxI32::new(1800, 1000, 120, 80)
        );
        assert!(BoxI32::new(2000, 0, 100, 100).intersect(screen).is_empty());
    }
}
