use super::Desktop;
use crate::tags::{TagDirection, TagSet};

impl Desktop {
    pub(crate) fn view_adjacent_tags(&mut self, direction: TagDirection, occupied_only: bool) {
        let Some(output) = self.active_output_name() else {
            return;
        };
        let view = self.view_for(&output);
        let count = self.config.layout.tag_count;
        let wrap = self.config.layout.tag_carousel;
        let clients = || {
            self.mapped_windows()
                .filter(|entry| entry.output_name.as_deref() == Some(output.as_str()))
        };
        let target = if occupied_only {
            let current = view.first();
            let occupied = |index| {
                let tag = TagSet::single(index);
                clients().any(|entry| entry.tags.intersects(tag))
            };
            let mut earlier = 0..current;
            let mut later = (current + 1)..count;
            let index = match direction {
                TagDirection::Previous => {
                    earlier.rev().find(|&index| occupied(index)).or_else(|| {
                        if wrap {
                            later.rev().find(|&index| occupied(index))
                        } else {
                            None
                        }
                    })
                }
                TagDirection::Next => later.find(|&index| occupied(index)).or_else(|| {
                    if wrap {
                        earlier.find(|&index| occupied(index))
                    } else {
                        None
                    }
                }),
            };
            index.map(TagSet::single)
        } else {
            let last = if self.config.layout.tag_gather {
                (clients()
                    .flat_map(|entry| entry.tags.numbers())
                    .max()
                    .unwrap_or(0)
                    + 1)
                .min(count)
            } else {
                count
            };
            view.shift(direction, count, last, wrap)
        };
        if let Some(tags) = target {
            self.set_view(tags);
        }
    }
}
