mod grid;

use smithay::utils::{Logical, Rectangle, Size};

const OUTER_GAP: i32 = 10;
const INNER_GAP: i32 = 5;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum Layout {
    #[default]
    Tile,
    Grid,
    Monocle,
    Deck,
    CenterTile,
    RightTile,
    VerticalTile,
    VerticalGrid,
    VerticalDeck,
    Fair,
    VerticalFair,
}

impl Layout {
    pub(crate) const SUPPORTED: [Self; 11] = [
        Self::Tile,
        Self::Grid,
        Self::Monocle,
        Self::Deck,
        Self::CenterTile,
        Self::RightTile,
        Self::VerticalTile,
        Self::VerticalGrid,
        Self::VerticalDeck,
        Self::Fair,
        Self::VerticalFair,
    ];

    // Indices come from Mango's layout table and stay stable as layouts are ported.
    pub(crate) fn ipc_fields(self) -> (usize, &'static str, &'static str) {
        match self {
            Self::Tile => (0, "T", "tile"),
            Self::Grid => (2, "G", "grid"),
            Self::Monocle => (3, "M", "monocle"),
            Self::Deck => (4, "K", "deck"),
            Self::CenterTile => (5, "CT", "center_tile"),
            Self::RightTile => (6, "RT", "right_tile"),
            Self::VerticalTile => (8, "VT", "vertical_tile"),
            Self::VerticalGrid => (9, "VG", "vertical_grid"),
            Self::VerticalDeck => (10, "VK", "vertical_deck"),
            Self::Fair => (12, "F", "fair"),
            Self::VerticalFair => (13, "VF", "vertical_fair"),
        }
    }

    pub(crate) fn arrange(
        self,
        size: Size<i32, Logical>,
        count: usize,
    ) -> Vec<Rectangle<i32, Logical>> {
        if count == 0 || size.w <= 0 || size.h <= 0 {
            return Vec::new();
        }

        let vertical = matches!(
            self,
            Self::VerticalTile | Self::VerticalGrid | Self::VerticalDeck | Self::VerticalFair
        );
        let size = if vertical {
            (size.h, size.w).into()
        } else {
            size
        };
        let outer_x = OUTER_GAP.min((size.w - 1) / 2);
        let outer_y = OUTER_GAP.min((size.h - 1) / 2);
        // In upstream vertical_tile, the unweighted row calculation uses the
        // inner horizontal gap for the right margin.
        let trailing_y = if self == Self::VerticalTile {
            INNER_GAP.min(outer_y)
        } else {
            outer_y
        };
        let area = Rectangle::new(
            (outer_x, outer_y).into(),
            (size.w - 2 * outer_x, size.h - outer_y - trailing_y).into(),
        );
        let mut tiles = match self {
            Self::Monocle => vec![area; count],
            Self::Deck | Self::VerticalDeck => deck(area, count),
            Self::Grid | Self::VerticalGrid => grid::grid(size, area, count),
            Self::Fair | Self::VerticalFair => grid::fair(size, area, count),
            Self::CenterTile => center_tile(area, size.w, count),
            Self::Tile | Self::RightTile | Self::VerticalTile => {
                if count == 1 {
                    vec![area]
                } else {
                    tile(area, size.w, count)
                }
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

fn tile(
    area: Rectangle<i32, Logical>,
    output_width: i32,
    count: usize,
) -> Vec<Rectangle<i32, Logical>> {
    let mut tiles = Vec::with_capacity(count);
    let (stack_x, stack_width) = if area.size.w > 1 {
        let gap = INNER_GAP.min(area.size.w - 2);
        // Mango applies the master factor before subtracting the exterior gaps.
        let split = ((i64::from(output_width) + i64::from(gap)) * 55 / 100) as i32;
        let main = (split - gap).clamp(1, area.size.w - gap - 1);
        tiles.push(Rectangle::new(area.loc, (main, area.size.h).into()));
        (area.loc.x + main + gap, area.size.w - main - gap)
    } else {
        (area.loc.x, area.size.w)
    };

    let rows = count - tiles.len();
    let stack = Rectangle::new(
        (stack_x, area.loc.y).into(),
        (stack_width, area.size.h).into(),
    );
    tiles.extend(stack_rows(stack, rows));
    tiles
}

fn stack_rows(
    area: Rectangle<i32, Logical>,
    rows: usize,
) -> impl Iterator<Item = Rectangle<i32, Logical>> {
    let gap = inner_gap(area.size.h, rows);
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

fn center_tile(
    area: Rectangle<i32, Logical>,
    output_width: i32,
    count: usize,
) -> Vec<Rectangle<i32, Logical>> {
    if area.size.w < 3 {
        return tile(area, output_width, count);
    }

    let gap = inner_gap(area.size.w, 3);
    // Upstream uses the default f32 master factor in a double-width calculation.
    let master_width = (f64::from(area.size.w - gap) * f64::from(0.55_f32)) as i32;
    let master_width = master_width.clamp(1, area.size.w - 2 * gap - 2);
    let side_width = (area.size.w - master_width) / 2 - gap;
    let master_x = area.loc.x + side_width + gap;
    let master = Rectangle::new(
        (master_x, area.loc.y).into(),
        (master_width, area.size.h).into(),
    );
    let left = Rectangle::new(area.loc, (side_width, area.size.h).into());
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
    let stack_count = count - 1;
    let mut second = stack_rows(second, stack_count / 2);
    let mut tiles = Vec::with_capacity(count);
    tiles.push(master);
    for rect in stack_rows(first, stack_count.div_ceil(2)) {
        tiles.push(rect);
        tiles.extend(second.next());
    }
    tiles
}

fn inner_gap(length: i32, count: usize) -> i32 {
    if count <= 1 {
        return 0;
    }
    let count = count as i64;
    ((i64::from(length) - count) / (count - 1)).clamp(0, i64::from(INNER_GAP)) as i32
}

fn deck(area: Rectangle<i32, Logical>, count: usize) -> Vec<Rectangle<i32, Logical>> {
    if count == 1 || area.size.w == 1 {
        return vec![area; count];
    }

    let gap = INNER_GAP.min(area.size.w - 2);
    // Deck rounds the master size using the area inside the outer gaps.
    let master_width = ((i64::from(area.size.w) * 55 + 50) / 100) as i32;
    let master_width = master_width.clamp(1, area.size.w - gap - 1);
    let stack = Rectangle::new(
        (area.loc.x + master_width + gap, area.loc.y).into(),
        (area.size.w - master_width - gap, area.size.h).into(),
    );
    let mut tiles = vec![stack; count];
    tiles[0].loc = area.loc;
    tiles[0].size.w = master_width;
    tiles
}

#[cfg(test)]
mod tests {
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
                    for tile in tiles {
                        assert!(tile.loc.x >= 0 && tile.loc.y >= 0);
                        assert!(tile.size.w > 0 && tile.size.h > 0);
                        assert!(tile.loc.x + tile.size.w <= width);
                        assert!(tile.loc.y + tile.size.h <= height);
                    }
                }
            }
        }
    }

    #[test]
    fn empty_or_unavailable_outputs_have_no_tiles() {
        assert!(Layout::Tile.arrange((800, 600).into(), 0).is_empty());
        assert!(Layout::Tile.arrange((0, 600).into(), 2).is_empty());
    }
}
