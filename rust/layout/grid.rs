use smithay::utils::{Logical, Rectangle, Size};

use super::inner_gap;

#[derive(Clone, Copy)]
struct Track {
    start: f32,
    length: f32,
}

pub(super) fn grid(
    size: Size<i32, Logical>,
    area: Rectangle<i32, Logical>,
    count: usize,
    inner_main: i32,
    inner_cross: i32,
) -> Vec<Rectangle<i32, Logical>> {
    if count == 1 {
        let width = ((area.size.w as f32 * 0.9) as i32).max(1);
        let height = ((area.size.h as f32 * 0.9) as i32).max(1);
        return vec![rect(
            size,
            Track {
                start: ((size.w - width) / 2) as f32,
                length: width as f32,
            },
            Track {
                start: ((size.h - height) / 2) as f32,
                length: height as f32,
            },
        )];
    }
    if count == 2 {
        let gap = inner_gap(area.size.w, count, inner_main);
        let width = (area.size.w - gap) as f32 * 0.5;
        let height = ((f64::from(area.size.h) * 0.65) as i32).max(1);
        let row = Track {
            start: ((size.h - height) / 2 + area.loc.y) as f32,
            length: height as f32,
        };
        return [area.loc.x as f32, area.loc.x as f32 + width + gap as f32]
            .map(|start| {
                rect(
                    size,
                    Track {
                        start,
                        length: width,
                    },
                    row,
                )
            })
            .to_vec();
    }

    let column_count = square_columns(count);
    let row_count = count.div_ceil(column_count);
    let columns = equal_tracks(area.loc.x, area.size.w, column_count, inner_main);
    let rows = equal_tracks(area.loc.y, area.size.h, row_count, inner_cross);
    let remainder = count % column_count;
    let short_row = if remainder == 0 {
        Vec::new()
    } else {
        let gap = inner_gap(area.size.w, column_count, inner_main) as f32;
        let width = columns[0].length;
        // Upstream preserves the normal column width and centers the last row.
        let occupied = (0..remainder).fold(0.0, |sum, _| sum + width);
        let occupied = occupied + (remainder - 1) as f32 * gap;
        let margin = area.loc.x as f32;
        let offset = (size.w as f32 - occupied) / 2.0 - margin;
        let mut start = margin + offset;
        (0..remainder)
            .map(|_| {
                let track = Track {
                    start,
                    length: width,
                };
                start += width + gap;
                track
            })
            .collect()
    };

    let mut tiles = Vec::with_capacity(count);
    for (index, row) in rows.into_iter().enumerate() {
        let columns = if index == row_count - 1 && remainder != 0 {
            &short_row
        } else {
            &columns
        };
        tiles.extend(columns.iter().map(|&column| rect(size, column, row)));
    }
    tiles
}

pub(super) fn fair(
    size: Size<i32, Logical>,
    area: Rectangle<i32, Logical>,
    count: usize,
    inner_main: i32,
    inner_cross: i32,
) -> Vec<Rectangle<i32, Logical>> {
    let column_count = square_columns(count);
    let short_count = count / column_count;
    let remainder = count % column_count;
    let short_columns = column_count - remainder;
    let columns = equal_tracks(area.loc.x, area.size.w, column_count, inner_main);
    let short_rows = equal_tracks(area.loc.y, area.size.h, short_count, inner_cross);
    let tall_rows = if remainder == 0 {
        Vec::new()
    } else {
        equal_tracks(area.loc.y, area.size.h, short_count + 1, inner_cross)
    };

    // Distribute the extra windows to the final columns in column-major order.
    let mut tiles = Vec::with_capacity(count);
    for (index, column) in columns.into_iter().enumerate() {
        let rows = if index < short_columns {
            &short_rows
        } else {
            &tall_rows
        };
        tiles.extend(rows.iter().map(|&row| rect(size, column, row)));
    }
    tiles
}

fn square_columns(count: usize) -> usize {
    let square_root = count.isqrt();
    square_root + usize::from(square_root * square_root < count)
}

fn equal_tracks(origin: i32, length: i32, count: usize, max_gap: i32) -> Vec<Track> {
    let gap = inner_gap(length, count, max_gap);
    let available = (i64::from(length) - (count - 1) as i64 * i64::from(gap)) as f32;
    let width = available * (1.0 / count as f32);
    let end = (origin + length) as f32;
    let mut start = origin as f32;
    (0..count)
        .map(|index| {
            let length = if index == count - 1 {
                end - start
            } else {
                width
            };
            let track = Track { start, length };
            start += length + gap as f32;
            track
        })
        .collect()
}

fn rect(size: Size<i32, Logical>, column: Track, row: Track) -> Rectangle<i32, Logical> {
    // Keep usable rectangles when there are more cells than logical pixels.
    let x = (column.start as i32).clamp(0, size.w - 1);
    let y = (row.start as i32).clamp(0, size.h - 1);
    let width = (column.length as i32).clamp(1, size.w - x);
    let height = (row.length as i32).clamp(1, size.h - y);
    Rectangle::new((x, y).into(), (width, height).into())
}
