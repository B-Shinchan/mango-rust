use super::{Desktop, OwnedMonitorMatch};
use crate::{
    common::types::MAX_TAGS,
    output_navigation::MonitorTarget,
    tags::{TagDirection, TagSet},
};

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
            self.set_view_raw(tags, false);
        }
    }

    /// Moves the focused window to the adjacent left/right tag and follows it (`tagtoleft` / `tagtoright`).
    pub(crate) fn tag_adjacent(&mut self, direction: TagDirection) {
        let Some(output) = self.active_output_name() else {
            return;
        };
        let view = self.view_for(&output);
        if !view.is_single() || self.focused_window_index().is_none() {
            return;
        }
        let count = self.config.layout.tag_count;
        let wrap = self.config.layout.tag_carousel;
        if let Some(target) = view.shift(direction, count, count, wrap) {
            self.retag_focused(target, false);
        }
    }

    /// Assigns `tag` to the focused window without changing the active view (`tagsilent`).
    pub(crate) fn retag_silent(&mut self, tag: TagSet) {
        let resolved = if tag == TagSet::all(MAX_TAGS) {
            TagSet::all(self.config.layout.tag_count)
        } else {
            tag
        };
        if !resolved.within(self.config.layout.tag_count) {
            return;
        }
        let Some(index) = self.focused_window_index() else {
            return;
        };
        let active_name = self.active_output_name();
        let layout_cfg = self.config.layout.clone();
        let entry = &mut self.windows[index];
        entry.tags = resolved;
        let client_id = entry.id;
        let owner = entry.output_name.clone().or(active_name);
        self.output_states.prune_client_untagged_states(
            owner.as_deref(),
            client_id,
            resolved,
            &layout_cfg,
        );
        self.relayout();
    }

    /// Combines `tags` into the active view (`comboview`).
    pub(crate) fn combo_view(&mut self, tags: TagSet) {
        let resolved = if tags == TagSet::all(MAX_TAGS) {
            TagSet::all(self.config.layout.tag_count)
        } else {
            tags
        };
        if !resolved.within(self.config.layout.tag_count) {
            return;
        }
        let combined = self.view().union(resolved);
        self.set_view_raw(combined, false);
    }

    /// Focuses `target` monitor and switches its view to `tags` (`viewcrossmon`).
    pub(crate) fn view_cross_monitor(&mut self, target: &MonitorTarget, tags: TagSet) {
        let resolved_tags = if tags == TagSet::all(MAX_TAGS) {
            TagSet::all(self.config.layout.tag_count)
        } else {
            tags
        };
        if !resolved_tags.within(self.config.layout.tag_count) {
            return;
        }
        if let Some(output) = self.target_output(target) {
            let name = output.name();
            let changed_output = self.active_output_name().as_deref() != Some(name.as_str());
            let previous_view = self.view_for(&name);
            self.output_states.set_active(name);
            self.set_view(resolved_tags);
            if changed_output && self.view() == previous_view {
                self.relayout();
            }
        }
    }

    /// Moves the focused window to `target` monitor on `tags` and follows it (`tagcrossmon`).
    pub(crate) fn tag_cross_monitor(&mut self, target: &MonitorTarget, tags: TagSet) {
        let resolved = if tags == TagSet::all(MAX_TAGS) {
            TagSet::all(self.config.layout.tag_count)
        } else {
            tags
        };
        if !resolved.within(self.config.layout.tag_count) {
            return;
        }
        let Some(output) = self.target_output(target) else {
            return;
        };
        if Some(output.name()) == self.active_output_name() {
            self.retag_focused(resolved, false);
            return;
        }
        self.send_to_monitor_with_tags(target, Some(resolved));
    }

    /// Inserts an empty tag before (`next = false`) or after (`next = true`) the current single-tag view (`view_insert`).
    pub(crate) fn view_insert(&mut self, next: bool) {
        let Some(output_name) = self.active_output_name() else {
            return;
        };
        let view = self.view_for(&output_name);
        if !view.is_single() {
            return;
        }
        let count = self.config.layout.tag_count;
        let cur = view.first() + 1;
        let is_occupied = |tag_num: usize, windows: &[super::ClientWindow]| {
            let bit = TagSet::single(tag_num - 1);
            windows.iter().any(|entry| {
                entry.mapped
                    && !entry.minimized()
                    && entry.output_name.as_deref() == Some(output_name.as_str())
                    && entry.tags.intersects(bit)
            })
        };

        let target = if next {
            if cur >= count {
                return;
            }
            cur + 1
        } else if cur == 1 {
            1
        } else if !is_occupied(cur - 1, &self.windows) {
            cur - 1
        } else {
            cur
        };

        if !is_occupied(target, &self.windows) {
            self.set_view_raw(TagSet::single(target - 1), false);
            return;
        }
        if target >= count || is_occupied(count, &self.windows) {
            return;
        }

        let mut map = [0usize; MAX_TAGS];
        for (i, slot) in map.iter_mut().enumerate().take(count) {
            let tag_num = i + 1;
            *slot = if tag_num < target || tag_num == count {
                tag_num
            } else {
                tag_num + 1
            };
        }

        for entry in &mut self.windows {
            if entry.output_name.as_deref() == Some(output_name.as_str()) {
                entry.tags = entry.tags.remap(&map);
            }
        }

        let config_snapshot = self.config.clone();
        let monitor = self.monitor_match_for_output_name(&output_name);
        let mon_ref = monitor.as_ref().map(OwnedMonitorMatch::as_match);
        let state = self.output_states.state_for_mut(Some(&output_name));
        state.view = state.view.remap(&map);
        state.prev_view = state.prev_view.remap(&map);
        for tag_num in (target..count).rev() {
            state.move_slot(tag_num, tag_num - 1, &config_snapshot, mon_ref);
        }
        state.prev_view = state.view;
        state.view = TagSet::single(target - 1);
        self.relayout();
    }

    /// Compacts occupied tags (plus the active view) on `output_name` to `1..=k` when `tag_gather` is enabled (`arrange.c:1319`).
    pub(crate) fn apply_tag_gather(&mut self, output_name: &str) {
        if !self.config.layout.tag_gather {
            return;
        }
        let count = self.config.layout.tag_count;
        let view = self.view_for(output_name);
        let mut occupied = view;
        for entry in &self.windows {
            if entry.mapped
                && !entry.minimized()
                && entry.output_name.as_deref() == Some(output_name)
            {
                occupied = occupied.union(entry.tags);
            }
        }

        let mut map = [0usize; MAX_TAGS];
        let mut next = 1usize;
        let mut changed = false;
        for (idx, slot) in map.iter_mut().enumerate().take(count) {
            if occupied.intersects(TagSet::single(idx)) {
                *slot = next;
                if next != idx + 1 {
                    changed = true;
                }
                next += 1;
            }
        }
        if !changed {
            return;
        }

        for entry in &mut self.windows {
            if entry.output_name.as_deref() == Some(output_name) {
                entry.tags = entry.tags.remap(&map);
            }
        }

        let config_snapshot = self.config.clone();
        let monitor = self.monitor_match_for_output_name(output_name);
        let mon_ref = monitor.as_ref().map(OwnedMonitorMatch::as_match);
        let state = self.output_states.state_for_mut(Some(output_name));
        state.view = state.view.remap(&map);
        state.prev_view = state.prev_view.remap(&map);
        for (src_idx, &dst_num) in map.iter().enumerate().take(count) {
            if dst_num > 0 && dst_num - 1 != src_idx {
                state.move_slot(dst_num - 1, src_idx, &config_snapshot, mon_ref);
            }
        }
        let k = next - 1;
        for slot_idx in k..count {
            state.reset_slot(slot_idx, &config_snapshot, mon_ref);
        }
    }
}
