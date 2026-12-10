pub mod dwindle;
mod grid;
pub mod scroll;

use smithay::utils::{Logical, Point, Rectangle, Size};

use crate::config::LayoutConfig;
use dwindle::DwindleTree;
use scroll::{ScrollOrientation, stateless_arrange as scroll_stateless_arrange};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Layout {
    #[default]
    Tile,
    Scroller,
    Grid,
    Monocle,
    Deck,
    CenterTile,
    RightTile,
    VerticalScroller,
    VerticalTile,
    VerticalGrid,
    VerticalDeck,
    Dwindle,
    Fair,
    VerticalFair,
}

impl Layout {
    pub(crate) const SUPPORTED: [Self; 14] = [
        Self::Tile,
        Self::Scroller,
        Self::Grid,
        Self::Monocle,
        Self::Deck,
        Self::CenterTile,
        Self::RightTile,
        Self::VerticalScroller,
        Self::VerticalTile,
        Self::VerticalGrid,
        Self::VerticalDeck,
        Self::Dwindle,
        Self::Fair,
        Self::VerticalFair,
    ];

    /// Looks up a ported layout by Mango's snake_case identifier.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::SUPPORTED
            .into_iter()
            .find(|layout| layout.ipc_fields().2 == name)
    }

    pub(crate) fn ipc_fields(self) -> (usize, &'static str, &'static str) {
        // Indices and names come from Mango 0.19.13's `layouts[]` table.
        match self {
            Self::Tile => (0, "T", "tile"),
            Self::Scroller => (1, "S", "scroller"),
            Self::Grid => (2, "G", "grid"),
            Self::Monocle => (3, "M", "monocle"),
            Self::Deck => (4, "D", "deck"),
            Self::CenterTile => (5, "CT", "center_tile"),
            Self::RightTile => (6, "RT", "right_tile"),
            Self::VerticalScroller => (7, "VS", "vertical_scroller"),
            Self::VerticalTile => (8, "VT", "vertical_tile"),
            Self::VerticalGrid => (9, "VG", "vertical_grid"),
            Self::VerticalDeck => (10, "VD", "vertical_deck"),
            Self::Dwindle => (11, "DW", "dwindle"),
            Self::Fair => (12, "F", "fair"),
            Self::VerticalFair => (13, "VF", "vertical_fair"),
        }
    }

    pub fn arrange(self, size: Size<i32, Logical>, count: usize) -> Vec<Rectangle<i32, Logical>> {
        self.arrange_with_config(size, count, &LayoutConfig::default())
    }

    pub fn arrange_with_config(
        self,
        size: Size<i32, Logical>,
        count: usize,
        config: &LayoutConfig,
    ) -> Vec<Rectangle<i32, Logical>> {
        if count == 0 || size.w <= 0 || size.h <= 0 {
            return Vec::new();
        }
        match self {
            Self::Scroller => {
                return scroll_stateless_arrange(
                    ScrollOrientation::Horizontal,
                    size,
                    count,
                    config,
                );
            }
            Self::VerticalScroller => {
                return scroll_stateless_arrange(ScrollOrientation::Vertical, size, count, config);
            }
            _ => {}
        }
        let vertical = matches!(
            self,
            Self::VerticalTile | Self::VerticalGrid | Self::VerticalDeck | Self::VerticalFair
        );
        let eff = compute_effective_area(
            size,
            count,
            config,
            self == Self::Monocle && config.monocle_no_gap,
            vertical,
            self == Self::VerticalTile,
        );
        let arranged_size = eff.arranged_size;
        let area = eff.area;
        let inner_main = eff.inner_main;
        let inner_cross = eff.inner_cross;
        let mfact = config.default_master_factor.clamp(0.1, 0.9);
        let nmaster = config.default_master_count;

        let mut tiles = match self {
            Self::Scroller | Self::VerticalScroller => unreachable!("handled above"),
            Self::Monocle => vec![area; count],
            Self::Tile | Self::RightTile | Self::VerticalTile => tile(
                area,
                arranged_size.w,
                count,
                inner_main,
                inner_cross,
                mfact,
                nmaster,
            ),
            Self::CenterTile => center_tile(
                area,
                arranged_size.w,
                count,
                inner_main,
                inner_cross,
                mfact,
                nmaster,
                config.center_master_overspread,
                config.center_when_single_stack,
            ),
            Self::Deck | Self::VerticalDeck => {
                deck(area, count, inner_main, inner_cross, mfact, nmaster)
            }
            Self::Grid | Self::VerticalGrid => {
                grid::grid(arranged_size, area, count, inner_main, inner_cross)
            }
            Self::Dwindle => {
                let mut tree = DwindleTree::new();
                for id in 0..count as u64 {
                    let prev_focus = id.checked_sub(1);
                    let prev_rect = prev_focus
                        .and_then(|anchor| {
                            tree.assign(area, inner_main, inner_cross)
                                .into_iter()
                                .find(|(cid, _)| *cid == anchor)
                                .map(|(_, rect)| rect)
                        })
                        .unwrap_or_default();
                    tree.insert_with_config(
                        id,
                        prev_focus,
                        prev_rect,
                        Point::default(),
                        config.dwindle_split_ratio,
                        config,
                    );
                }
                let mut rects = tree.assign(area, inner_main, inner_cross);
                rects.sort_by_key(|(id, _)| *id);
                rects.into_iter().map(|(_, rect)| rect).collect()
            }
            Self::Fair | Self::VerticalFair => {
                grid::fair(arranged_size, area, count, inner_main, inner_cross)
            }
        };

        if vertical {
            for rect in &mut tiles {
                *rect = Rectangle::new(
                    (rect.loc.y, rect.loc.x).into(),
                    (rect.size.h, rect.size.w).into(),
                );
            }
        } else if self == Self::RightTile {
            for rect in &mut tiles {
                rect.loc.x = size.w - rect.loc.x - rect.size.w;
            }
        }
        tiles
    }
}

/// Effective drawable box and inner gaps after outer gaps, `smart_gaps`, and axis rotation.
#[derive(Clone, Copy, Debug)]
pub(crate) struct EffectiveArea {
    pub(crate) arranged_size: Size<i32, Logical>,
    pub(crate) area: Rectangle<i32, Logical>,
    pub(crate) inner_main: i32,
    pub(crate) inner_cross: i32,
}

pub(crate) fn compute_effective_area(
    size: Size<i32, Logical>,
    count: usize,
    config: &LayoutConfig,
    no_outer_gap: bool,
    vertical: bool,
    vertical_tile_trailing_gap: bool,
) -> EffectiveArea {
    let arranged_size = if vertical {
        Size::from((size.h, size.w))
    } else {
        size
    };

    let zero_gaps = config.smart_gaps && count == 1;
    let (mut outer_h, mut outer_v, inner_h, inner_v) = if zero_gaps {
        (0, 0, 0, 0)
    } else {
        (
            config.gap_outer_horizontal.max(0),
            config.gap_outer_vertical.max(0),
            config.gap_inner_horizontal.max(0),
            config.gap_inner_vertical.max(0),
        )
    };
    if no_outer_gap {
        outer_h = 0;
        outer_v = 0;
    }

    let (outer_x, outer_y, trailing_y, inner_main, inner_cross) = if vertical {
        let ox = outer_v.min((arranged_size.w - 1) / 2);
        let oy = outer_h.min((arranged_size.h - 1) / 2);
        let ty = if vertical_tile_trailing_gap {
            inner_h.min(oy)
        } else {
            oy
        };
        (ox, oy, ty, inner_v, inner_h)
    } else {
        let ox = outer_h.min((arranged_size.w - 1) / 2);
        let oy = outer_v.min((arranged_size.h - 1) / 2);
        (ox, oy, oy, inner_h, inner_v)
    };

    let area = Rectangle::new(
        (outer_x, outer_y).into(),
        (
            arranged_size.w - 2 * outer_x,
            arranged_size.h - outer_y - trailing_y,
        )
            .into(),
    );
    EffectiveArea {
        arranged_size,
        area,
        inner_main,
        inner_cross,
    }
}

fn tile(
    area: Rectangle<i32, Logical>,
    output_width: i32,
    count: usize,
    inner_main: i32,
    inner_cross: i32,
    mfact: f32,
    nmaster: usize,
) -> Vec<Rectangle<i32, Logical>> {
    let master_num = count.min(nmaster);
    if nmaster == 0 || count <= nmaster {
        return stack_rows(area, count, inner_cross).collect();
    }

    let mut tiles = Vec::with_capacity(count);
    let (main_area, stack_area) = if area.size.w > 1 {
        let gap = inner_main.min(area.size.w - 2);
        // Mango applies the master factor before subtracting the exterior gaps.
        let split = (f64::from(output_width + gap) * f64::from(mfact)) as i32;
        let main_w = (split - gap).clamp(1, area.size.w - gap - 1);
        let main = Rectangle::new(area.loc, (main_w, area.size.h).into());
        let stack = Rectangle::new(
            (area.loc.x + main_w + gap, area.loc.y).into(),
            (area.size.w - main_w - gap, area.size.h).into(),
        );
        (main, stack)
    } else {
        (area, area)
    };

    tiles.extend(stack_rows(main_area, master_num, inner_cross));
    tiles.extend(stack_rows(stack_area, count - master_num, inner_cross));
    tiles
}

fn stack_rows(
    area: Rectangle<i32, Logical>,
    rows: usize,
    max_gap: i32,
) -> impl Iterator<Item = Rectangle<i32, Logical>> {
    let gap = inner_gap(area.size.h, rows, max_gap);
    let mut top = area.loc.y;
    let mut remaining = i64::from(area.size.h) - i64::from(gap) * (rows as i64 - 1);
    (0..rows).map(move |row| {
        let row_height = (remaining / (rows - row) as i64) as i32;
        let rect = Rectangle::new(
            (area.loc.x, top).into(),
            (area.size.w, row_height.max(1)).into(),
        );
        top += row_height + gap;
        remaining -= i64::from(row_height);
        rect
    })
}

#[allow(clippy::too_many_arguments)]
fn center_tile(
    area: Rectangle<i32, Logical>,
    output_width: i32,
    count: usize,
    inner_main: i32,
    inner_cross: i32,
    mfact: f32,
    nmaster: usize,
    overspread: bool,
    center_when_single_stack: bool,
) -> Vec<Rectangle<i32, Logical>> {
    if area.size.w < 3 {
        return tile(
            area,
            output_width,
            count,
            inner_main,
            inner_cross,
            mfact,
            nmaster,
        );
    }

    let master_num = count.min(nmaster);
    if overspread && count <= nmaster {
        return stack_rows(area, master_num, inner_cross).collect();
    }

    let gap = inner_gap(area.size.w, 3, inner_main);
    let master_width = (f64::from(area.size.w - gap) * f64::from(mfact)) as i32;
    let master_width = if nmaster == 0 {
        0
    } else {
        master_width.clamp(1, (area.size.w - 2 * gap - 2).max(1))
    };

    if !center_when_single_stack && count == nmaster.saturating_add(1) {
        let master = Rectangle::new(area.loc, (master_width, area.size.h).into());
        let stack_w = (area.size.w - master_width - gap).max(1);
        let right = Rectangle::new(
            (area.loc.x + master_width + gap, area.loc.y).into(),
            (stack_w, area.size.h).into(),
        );
        let mut tiles = Vec::with_capacity(count);
        tiles.extend(stack_rows(master, master_num, inner_cross));
        tiles.push(right);
        return tiles;
    }

    let side_width = (area.size.w - master_width) / 2 - gap;
    let master_x = area.loc.x + side_width + gap;
    let master = Rectangle::new(
        (master_x, area.loc.y).into(),
        (master_width, area.size.h).into(),
    );

    let mut tiles = Vec::with_capacity(count);
    tiles.extend(stack_rows(master, master_num, inner_cross));
    if count <= nmaster {
        return tiles;
    }

    let left = Rectangle::new(area.loc, (side_width.max(1), area.size.h).into());
    let right = Rectangle::new(
        (master_x + master_width + gap, area.loc.y).into(),
        left.size,
    );

    // The first stack window goes on the right for an even total window count.
    let (first, second) = if count.is_multiple_of(2) {
        (right, left)
    } else {
        (left, right)
    };
    let stack_count = count - master_num;
    let mut second = stack_rows(second, stack_count / 2, inner_cross);
    for rect in stack_rows(first, stack_count.div_ceil(2), inner_cross) {
        tiles.push(rect);
        tiles.extend(second.next());
    }
    tiles
}

pub(super) fn inner_gap(length: i32, count: usize, max_gap: i32) -> i32 {
    if count <= 1 {
        return 0;
    }
    let count = count as i64;
    ((i64::from(length) - count) / (count - 1)).clamp(0, i64::from(max_gap.max(0))) as i32
}

fn deck(
    area: Rectangle<i32, Logical>,
    count: usize,
    inner_main: i32,
    inner_cross: i32,
    mfact: f32,
    nmaster: usize,
) -> Vec<Rectangle<i32, Logical>> {
    if area.size.w == 1 {
        return vec![area; count];
    }
    if nmaster == 0 {
        let gap = inner_main.clamp(0, area.size.w - 1);
        let stack = Rectangle::new(
            (area.loc.x + gap, area.loc.y).into(),
            (area.size.w - gap, area.size.h).into(),
        );
        return vec![stack; count];
    }
    let master_num = count.min(nmaster);
    if count <= nmaster {
        return stack_rows(area, master_num, inner_cross).collect();
    }

    let gap = inner_main.min(area.size.w - 2);
    // Deck rounds the master size using the area inside the outer gaps.
    let master_width = (f64::from(area.size.w) * f64::from(mfact)).round() as i32;
    let master_width = master_width.clamp(1, area.size.w - gap - 1);
    let master_area = Rectangle::new(area.loc, (master_width, area.size.h).into());
    let stack = Rectangle::new(
        (area.loc.x + master_width + gap, area.loc.y).into(),
        (area.size.w - master_width - gap, area.size.h).into(),
    );
    let mut tiles: Vec<_> = stack_rows(master_area, master_num, inner_cross).collect();
    tiles.extend(std::iter::repeat_n(stack, count - master_num));
    tiles
}

#[cfg(test)]
mod tests {
    use crate::config::LayoutConfig;

    use super::Layout;

    #[test]
    fn tile_places_one_main_window_and_splits_the_stack() {
        // Expected geometry for Mango 0.19.13 with default gaps and one master.
        let tiles = Layout::Tile.arrange((1280, 800).into(), 3);

        assert_eq!(tiles[0].loc, (10, 10).into());
        assert_eq!(tiles[0].size, (701, 780).into());
        assert_eq!(tiles[1].loc, (716, 10).into());
        assert_eq!(tiles[1].size, (554, 387).into());
        assert_eq!(tiles[2].loc, (716, 402).into());
        assert_eq!(tiles[2].size, (554, 388).into());
    }

    #[test]
    fn monocle_gives_each_window_the_same_geometry() {
        let single = Layout::Tile.arrange((1280, 800).into(), 1)[0];
        assert_eq!(
            Layout::Monocle.arrange((1280, 800).into(), 3),
            vec![single; 3]
        );
    }

    #[test]
    fn right_and_vertical_tiles_follow_upstream_default_geometry() {
        assert_eq!(
            geometry(Layout::RightTile, 3),
            [(569, 10, 701, 780), (10, 10, 554, 387), (10, 402, 554, 388)]
        );
        assert_eq!(
            geometry(Layout::VerticalTile, 3),
            [
                (10, 10, 1265, 437),
                (10, 452, 630, 338),
                (645, 452, 630, 338)
            ]
        );
        assert_eq!(geometry(Layout::VerticalTile, 1), [(10, 10, 1265, 780)]);
    }

    #[test]
    fn decks_round_the_master_size_and_overlay_the_stack() {
        assert_eq!(
            geometry(Layout::Deck, 3),
            [(10, 10, 693, 780), (708, 10, 562, 780), (708, 10, 562, 780)]
        );
        assert_eq!(
            geometry(Layout::VerticalDeck, 3),
            [
                (10, 10, 1260, 429),
                (10, 444, 1260, 346),
                (10, 444, 1260, 346)
            ]
        );
        assert_eq!(geometry(Layout::VerticalDeck, 1), [(10, 10, 1260, 780)]);
        assert_eq!(Layout::Deck.arrange((1281, 800).into(), 2)[0].size.w, 694);
    }

    #[test]
    fn center_tile_keeps_the_master_centered_and_alternates_stacks() {
        assert_eq!(geometry(Layout::CenterTile, 1), [(295, 10, 690, 780)]);
        assert_eq!(
            geometry(Layout::CenterTile, 2),
            [(295, 10, 690, 780), (990, 10, 280, 780)]
        );
        assert_eq!(
            geometry(Layout::CenterTile, 3),
            [(295, 10, 690, 780), (10, 10, 280, 780), (990, 10, 280, 780)]
        );
        assert_eq!(
            geometry(Layout::CenterTile, 4),
            [
                (295, 10, 690, 780),
                (990, 10, 280, 387),
                (10, 10, 280, 780),
                (990, 402, 280, 388)
            ]
        );

        let overspread_cfg = LayoutConfig {
            center_master_overspread: true,
            center_when_single_stack: false,
            ..LayoutConfig::default()
        };
        let single = Layout::CenterTile.arrange_with_config((1280, 800).into(), 1, &overspread_cfg);
        assert_eq!(
            single[0],
            smithay::utils::Rectangle::new((10, 10).into(), (1260, 780).into())
        );
        let two = Layout::CenterTile.arrange_with_config((1280, 800).into(), 2, &overspread_cfg);
        assert_eq!(
            two[0],
            smithay::utils::Rectangle::new((10, 10).into(), (690, 780).into())
        );
        assert_eq!(
            two[1],
            smithay::utils::Rectangle::new((705, 10).into(), (565, 780).into())
        );
    }

    #[test]
    fn grid_centers_partial_rows_and_preserves_small_window_count_rules() {
        assert_eq!(geometry(Layout::Grid, 1), [(73, 49, 1134, 702)]);
        assert_eq!(
            geometry(Layout::Grid, 2),
            [(10, 156, 627, 507), (642, 156, 627, 507)]
        );
        assert_eq!(
            geometry(Layout::Grid, 5),
            [
                (10, 10, 416, 387),
                (431, 10, 416, 387),
                (853, 10, 416, 387),
                (220, 402, 416, 387),
                (642, 402, 416, 387)
            ]
        );
        assert_eq!(
            geometry(Layout::VerticalGrid, 3),
            [
                (10, 10, 627, 387),
                (10, 402, 627, 387),
                (642, 206, 627, 387)
            ]
        );
    }

    #[test]
    fn fair_fills_each_column_with_extra_windows_in_the_last_columns() {
        assert_eq!(
            geometry(Layout::Fair, 5),
            [
                (10, 10, 416, 780),
                (431, 10, 416, 387),
                (431, 402, 416, 387),
                (853, 10, 416, 387),
                (853, 402, 416, 387)
            ]
        );
        assert_eq!(
            geometry(Layout::VerticalFair, 3),
            [
                (10, 10, 1260, 387),
                (10, 402, 627, 387),
                (642, 402, 627, 387)
            ]
        );
    }

    #[test]
    fn custom_gaps_smart_gaps_and_master_settings_change_geometry() {
        let cfg = LayoutConfig {
            gap_inner_horizontal: 20,
            gap_inner_vertical: 16,
            gap_outer_horizontal: 40,
            gap_outer_vertical: 30,
            smart_gaps: true,
            default_master_factor: 0.6,
            default_master_count: 1,
            monocle_no_gap: false,
            ..LayoutConfig::default()
        };
        // smart_gaps removes all gaps when a single tiled client is visible.
        assert_eq!(
            Layout::Tile.arrange_with_config((1280, 800).into(), 1, &cfg)[0],
            smithay::utils::Rectangle::new((0, 0).into(), (1280, 800).into())
        );

        // Two windows apply outer_h=40, outer_v=30, inner_h=20, mfact=0.6:
        // split = floor((1280 + 20) * 0.6) = 780, master_w = 780 - 20 = 760
        // stack_x = 40 + 760 + 20 = 820, stack_w = 1200 - 760 - 20 = 420
        let two = Layout::Tile.arrange_with_config((1280, 800).into(), 2, &cfg);
        assert_eq!(
            two[0],
            smithay::utils::Rectangle::new((40, 30).into(), (760, 740).into())
        );
        assert_eq!(
            two[1],
            smithay::utils::Rectangle::new((820, 30).into(), (420, 740).into())
        );
    }

    fn geometry(layout: Layout, count: usize) -> Vec<(i32, i32, i32, i32)> {
        layout
            .arrange((1280, 800).into(), count)
            .into_iter()
            .map(|rect| (rect.loc.x, rect.loc.y, rect.size.w, rect.size.h))
            .collect()
    }

    #[test]
    fn tiny_outputs_keep_every_window_inside_the_output() {
        for layout in Layout::SUPPORTED {
            for width in 1..=24 {
                for height in 1..=24 {
                    let tiles = layout.arrange((width, height).into(), 20);
                    assert_eq!(tiles.len(), 20);
                    for (idx, tile) in tiles.iter().enumerate() {
                        assert!(tile.size.w > 0 && tile.size.h > 0);
                        match layout {
                            Layout::Scroller => {
                                assert!(tile.loc.y >= 0 && tile.loc.y + tile.size.h <= height);
                                if idx == 0 {
                                    assert!(tile.loc.x >= 0 && tile.loc.x + tile.size.w <= width);
                                }
                            }
                            Layout::VerticalScroller => {
                                assert!(tile.loc.x >= 0 && tile.loc.x + tile.size.w <= width);
                                if idx == 0 {
                                    assert!(tile.loc.y >= 0 && tile.loc.y + tile.size.h <= height);
                                }
                            }
                            _ => {
                                assert!(tile.loc.x >= 0 && tile.loc.y >= 0);
                                assert!(tile.loc.x + tile.size.w <= width);
                                assert!(tile.loc.y + tile.size.h <= height);
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn scroller_and_vertical_scroller_ipc_metadata_and_stateless_fallback() {
        assert_eq!(Layout::Tile.ipc_fields(), (0, "T", "tile"));
        assert_eq!(Layout::from_name("scroller"), Some(Layout::Scroller));
        assert_eq!(Layout::Scroller.ipc_fields(), (1, "S", "scroller"));
        assert_eq!(
            Layout::from_name("vertical_scroller"),
            Some(Layout::VerticalScroller)
        );
        assert_eq!(
            Layout::VerticalScroller.ipc_fields(),
            (7, "VS", "vertical_scroller")
        );

        let horiz = Layout::Scroller.arrange((1280, 800).into(), 3);
        assert_eq!(horiz.len(), 3);
        assert!(horiz[0].loc.x < horiz[1].loc.x && horiz[1].loc.x < horiz[2].loc.x);
        assert_eq!(horiz[0].loc.y, horiz[1].loc.y);

        let vert = Layout::VerticalScroller.arrange((1280, 800).into(), 3);
        assert_eq!(vert.len(), 3);
        assert!(vert[0].loc.y < vert[1].loc.y && vert[1].loc.y < vert[2].loc.y);
        assert_eq!(vert[0].loc.x, vert[1].loc.x);
    }

    #[test]
    fn dwindle_ipc_metadata_and_stateless_fallback_geometry() {
        assert_eq!(Layout::from_name("dwindle"), Some(Layout::Dwindle));
        assert_eq!(Layout::Dwindle.ipc_fields(), (11, "DW", "dwindle"));
        let rects = Layout::Dwindle.arrange((1280, 800).into(), 3);
        assert_eq!(rects.len(), 3);
        // First window fills left half, second and third split right half vertically.
        assert_eq!(rects[0].loc.x, 10);
        assert_eq!(rects[0].size.h, 780);
        assert_eq!(rects[1].loc.x, rects[2].loc.x);
        assert!(rects[1].loc.y < rects[2].loc.y);
    }

    #[test]
    fn empty_or_unavailable_outputs_have_no_tiles() {
        assert!(Layout::Tile.arrange((800, 600).into(), 0).is_empty());
        assert!(Layout::Tile.arrange((0, 600).into(), 2).is_empty());
    }
}
