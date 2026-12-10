use smithay::utils::{Logical, Rectangle, Size};

const OUTER_GAP: i32 = 10;
const INNER_GAP: i32 = 5;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum Layout {
    #[default]
    Tile,
    Monocle,
}

impl Layout {
    pub(crate) const SUPPORTED: [Self; 2] = [Self::Tile, Self::Monocle];

    // Indices come from Mango's layout table and stay stable as layouts are ported.
    pub(crate) fn ipc_fields(self) -> (usize, &'static str, &'static str) {
        match self {
            Self::Tile => (0, "T", "tile"),
            Self::Monocle => (3, "M", "monocle"),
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

        let outer_x = OUTER_GAP.min((size.w - 1) / 2);
        let outer_y = OUTER_GAP.min((size.h - 1) / 2);
        let width = size.w - 2 * outer_x;
        let height = size.h - 2 * outer_y;
        let area = Rectangle::new((outer_x, outer_y).into(), (width, height).into());
        if self == Self::Monocle || count == 1 {
            return vec![area; count];
        }

        let mut tiles = Vec::with_capacity(count);
        let (stack_x, stack_width) = if width > 1 {
            let gap = INNER_GAP.min(width - 2);
            // Mango applies the master factor before subtracting the exterior gaps.
            let split = ((i64::from(size.w) + i64::from(gap)) * 55 / 100) as i32;
            let main = (split - gap).clamp(1, width - gap - 1);
            tiles.push(Rectangle::new(area.loc, (main, height).into()));
            (outer_x + main + gap, width - main - gap)
        } else {
            (outer_x, width)
        };

        let rows = count - tiles.len();
        let gap = if rows > 1 {
            (i64::from(height) - rows as i64)
                .div_euclid(rows as i64 - 1)
                .clamp(0, i64::from(INNER_GAP)) as i32
        } else {
            0
        };
        let mut top = outer_y;
        let mut remaining = i64::from(height) - i64::from(gap) * (rows as i64 - 1);
        for row in 0..rows {
            let row_height = (remaining / (rows - row) as i64) as i32;
            tiles.push(Rectangle::new(
                (stack_x, top).into(),
                (stack_width, row_height.max(1)).into(),
            ));
            top += row_height + gap;
            remaining -= i64::from(row_height);
        }
        tiles
    }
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
    fn tiny_outputs_keep_every_window_inside_the_output() {
        for width in 1..=24 {
            for height in 1..=24 {
                let tiles = Layout::Tile.arrange((width, height).into(), 20);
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

    #[test]
    fn empty_or_unavailable_outputs_have_no_tiles() {
        assert!(Layout::Tile.arrange((800, 600).into(), 0).is_empty());
        assert!(Layout::Tile.arrange((0, 600).into(), 2).is_empty());
    }
}
