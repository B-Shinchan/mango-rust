use smithay::utils::{Logical, Rectangle, Size};

pub(crate) const TAG_COUNT: usize = 9;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum Layout {
    #[default]
    Tile,
    Monocle,
}

impl Layout {
    pub(crate) fn arrange(
        self,
        size: Size<i32, Logical>,
        count: usize,
    ) -> Vec<Rectangle<i32, Logical>> {
        if count == 0 || size.w <= 0 || size.h <= 0 {
            return Vec::new();
        }

        let outer = 8.min((size.w.min(size.h) - 1) / 2);
        let width = size.w - 2 * outer;
        let height = size.h - 2 * outer;
        let area = Rectangle::new((outer, outer).into(), (width, height).into());
        if self == Self::Monocle || count == 1 {
            return vec![area; count];
        }

        let mut tiles = Vec::with_capacity(count);
        let (stack_x, stack_width) = if width > 1 {
            let gap = 8.min(width - 2);
            let available = width - gap;
            let main = ((i64::from(available) * 55 / 100) as i32).clamp(1, available - 1);
            tiles.push(Rectangle::new(area.loc, (main, height).into()));
            (outer + main + gap, available - main)
        } else {
            (outer, width)
        };

        let rows = count - tiles.len();
        for row in 0..rows {
            // Divide at the boundaries so rounding never leaves unused pixels.
            let start = (i64::from(height) * row as i64 / rows as i64) as i32;
            let end = (i64::from(height) * (row + 1) as i64 / rows as i64) as i32;
            tiles.push(Rectangle::new(
                (stack_x, outer + start).into(),
                (stack_width, (end - start).max(1)).into(),
            ));
        }
        tiles
    }
}

#[cfg(test)]
mod tests {
    use super::Layout;

    #[test]
    fn tile_places_one_main_window_and_splits_the_stack() {
        let tiles = Layout::Tile.arrange((1280, 801).into(), 3);

        assert_eq!(tiles[0].loc, (8, 8).into());
        assert_eq!(tiles[0].size, (690, 785).into());
        assert_eq!(tiles[1].loc, (706, 8).into());
        assert_eq!(tiles[1].size, (566, 392).into());
        assert_eq!(tiles[2].loc, (706, 400).into());
        assert_eq!(tiles[2].size, (566, 393).into());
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
