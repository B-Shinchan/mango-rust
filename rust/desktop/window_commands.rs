use smithay::utils::{Point, Rectangle};

use super::{Desktop, scroller_orientation};
use crate::{
    common::types::Direction,
    layout::{Layout, scroll::ScrollOrientation},
    output_navigation::{MonitorTarget, direction_rank},
    tags::TagSet,
    window_state::{Presentation, constrain_floating_location},
};

impl Desktop {
    pub(crate) fn switch_layout(&mut self) {
        let Some(name) = self.active_output_name() else {
            return;
        };
        let current = self.layout_for(&name, self.view_for(&name).first());
        let cycle: &[Layout] = if !self.config.layout.circle_layout.is_empty() {
            &self.config.layout.circle_layout
        } else {
            &Layout::SUPPORTED
        };
        let next = cycle
            .iter()
            .position(|&l| l == current)
            .map(|idx| cycle[(idx + 1) % cycle.len()])
            .unwrap_or(cycle[0]);
        self.set_layout(next);
    }

    pub(crate) fn zoom(&mut self) {
        let Some(name) = self.active_output_name() else {
            return;
        };
        let Some(sel_idx) = self.focused_window_index() else {
            return;
        };
        if self.windows[sel_idx].floating {
            return;
        }
        let view = self.view_for(&name);
        let tiled_indices: Vec<usize> = self
            .windows
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                entry.mapped
                    && !entry.minimized()
                    && !entry.floating
                    && entry.output_name.as_deref() == Some(name.as_str())
                    && view.intersects(entry.tags)
            })
            .map(|(i, _)| i)
            .collect();
        if tiled_indices.len() < 2 {
            return;
        }
        let promote_idx = if tiled_indices[0] == sel_idx {
            tiled_indices[1]
        } else {
            sel_idx
        };
        let promoted = self.windows.remove(promote_idx);
        let win = promoted.window.clone();
        self.windows.insert(0, promoted);
        self.focus(Some(win));
        self.relayout();
    }

    fn directional_neighbor_index(&self, src_idx: usize, direction: Direction) -> Option<usize> {
        let selected = &self.windows[src_idx];
        let src_out = selected.output_name.as_deref()?;
        let allow_cross_mon = self.config.layout.exchange_cross_monitor;
        self.windows
            .iter()
            .enumerate()
            .filter(|(i, entry)| {
                if *i == src_idx || !entry.mapped || entry.minimized() || entry.floating {
                    return false;
                }
                let Some(out) = entry.output_name.as_deref() else {
                    return false;
                };
                if !allow_cross_mon && out != src_out {
                    return false;
                }
                self.view_for(out).intersects(entry.tags)
            })
            .filter_map(|(i, entry)| {
                let rank = direction_rank(selected.geometry, entry.geometry, direction)?;
                Some((rank, i))
            })
            .min_by_key(|(rank, _)| *rank)
            .map(|(_, i)| i)
    }

    pub(crate) fn exchange_client(&mut self, direction: Direction) {
        let Some(src_idx) = self.focused_window_index() else {
            return;
        };
        if self.windows[src_idx].floating {
            return;
        }
        let Some(dst_idx) = self.directional_neighbor_index(src_idx, direction) else {
            return;
        };
        self.swap_client_indices(src_idx, dst_idx);
    }

    pub(crate) fn exchange_stack_client(&mut self, backwards: bool) {
        let Some(src_idx) = self.focused_window_index() else {
            return;
        };
        if self.windows[src_idx].floating
            || self.windows[src_idx].presentation != Presentation::Tiled
        {
            return;
        }
        let Some(out_name) = self.windows[src_idx].output_name.clone() else {
            return;
        };
        let view = self.view_for(&out_name);
        let visible_tiled: Vec<usize> = self
            .windows
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                entry.mapped
                    && !entry.minimized()
                    && !entry.floating
                    && entry.output_name.as_deref() == Some(out_name.as_str())
                    && view.intersects(entry.tags)
            })
            .map(|(i, _)| i)
            .collect();
        if visible_tiled.len() < 2 {
            return;
        }
        let Some(pos) = visible_tiled.iter().position(|&i| i == src_idx) else {
            return;
        };
        let target_pos = if backwards {
            (pos + visible_tiled.len() - 1) % visible_tiled.len()
        } else {
            (pos + 1) % visible_tiled.len()
        };
        self.swap_client_indices(src_idx, visible_tiled[target_pos]);
    }

    pub(crate) fn move_client(&mut self, direction: Direction) {
        let Some(src_idx) = self.focused_window_index() else {
            return;
        };
        if self.windows[src_idx].floating {
            return;
        }
        let Some(dst_idx) = self.directional_neighbor_index(src_idx, direction) else {
            self.send_to_monitor(&MonitorTarget::Direction(direction), false);
            return;
        };
        let same_output = self.windows[src_idx].output_name == self.windows[dst_idx].output_name;
        if same_output && let Some(out_name) = self.windows[src_idx].output_name.clone() {
            let tag_idx = self.view_for(&out_name).first();
            if self.layout_for(&out_name, tag_idx) == Layout::Dwindle {
                let src_id = self.windows[src_idx].id;
                let dst_id = self.windows[dst_idx].id;
                let src_geom = self.windows[src_idx].geometry;
                let dst_geom = self.windows[dst_idx].geometry;
                let center = Point::from((
                    src_geom.loc.x + src_geom.size.w / 2,
                    src_geom.loc.y + src_geom.size.h / 2,
                ));
                let cfg = self.config.layout.clone();
                if let Some(tree) = &mut self
                    .output_states
                    .state_for_mut(Some(&out_name))
                    .dwindle_trees[tag_idx]
                    && tree.move_next_to(
                        src_id,
                        dst_id,
                        dst_geom,
                        center,
                        cfg.dwindle_split_ratio,
                        &cfg,
                    )
                {
                    self.relayout();
                    return;
                }
            }
        }
        self.swap_client_indices(src_idx, dst_idx);
    }

    fn swap_client_indices(&mut self, idx1: usize, idx2: usize) {
        if idx1 == idx2 {
            return;
        }
        let id1 = self.windows[idx1].id;
        let id2 = self.windows[idx2].id;
        let out1 = self.windows[idx1].output_name.clone();
        let out2 = self.windows[idx2].output_name.clone();
        if out1 == out2
            && let Some(out_name) = out1.as_deref()
        {
            let state = self.output_states.state_for_mut(Some(out_name));
            let tag_idx = state.view.first();
            let layout = state.layouts[tag_idx];
            if scroller_orientation(layout).is_some()
                && let Some(scroller) = &mut state.scroller_states[tag_idx]
            {
                scroller.swap_clients(id1, id2);
            } else if layout == Layout::Dwindle
                && let Some(tree) = &mut state.dwindle_trees[tag_idx]
            {
                tree.swap_clients(id1, id2);
            }
        } else if self.config.layout.exchange_cross_monitor {
            let tags1 = self.windows[idx1].tags;
            let tags2 = self.windows[idx2].tags;
            self.windows[idx1].output_name = out2;
            self.windows[idx1].tags = tags2;
            self.windows[idx2].output_name = out1;
            self.windows[idx2].tags = tags1;
        } else {
            return;
        }
        self.windows.swap(idx1, idx2);
        self.relayout();
    }

    pub(crate) fn center_focused(&mut self) {
        let Some(index) = self.focused_window_index() else {
            return;
        };
        if self.windows[index].presentation != Presentation::Tiled {
            return;
        }
        let Some(out_name) = self.windows[index].output_name.clone() else {
            return;
        };
        let Some(output) = self
            .space
            .outputs()
            .find(|output| output.name() == out_name)
            .cloned()
        else {
            return;
        };
        let Some(bounds) = self.space.output_geometry(&output) else {
            return;
        };
        let work = self.layers.arrange(&output, bounds);
        if self.windows[index].floating {
            let geom = self.windows[index]
                .float_geometry
                .unwrap_or(self.windows[index].geometry);
            let centered = Rectangle::new(
                work.loc
                    + Point::from((
                        (work.size.w.saturating_sub(geom.size.w)) / 2,
                        (work.size.h.saturating_sub(geom.size.h)) / 2,
                    )),
                geom.size,
            );
            self.windows[index].float_geometry = Some(constrain_floating_location(centered, work));
            self.relayout();
            return;
        }
        let tag_idx = self.view_for(&out_name).first();
        let layout = self.layout_for(&out_name, tag_idx);
        let Some(axis) = scroller_orientation(layout) else {
            return;
        };
        let client_id = self.windows[index].id;
        let head_id = self
            .output_states
            .state_for(Some(&out_name))
            .scroller_states[tag_idx]
            .as_ref()
            .and_then(|st| st.stack_head_id(client_id))
            .unwrap_or(client_id);
        if let Some(head) = self.windows.iter_mut().find(|entry| entry.id == head_id) {
            match axis {
                ScrollOrientation::Horizontal => {
                    head.tiled_geometry.loc.x =
                        work.loc.x + (work.size.w - head.tiled_geometry.size.w) / 2;
                }
                ScrollOrientation::Vertical => {
                    head.tiled_geometry.loc.y =
                        work.loc.y + (work.size.h - head.tiled_geometry.size.h) / 2;
                }
            }
            self.relayout();
        }
    }

    pub(crate) fn focus_by_id(&mut self, id: u64) {
        let Some((window, out_name, tags)) = self
            .windows
            .iter()
            .find(|entry| entry.id == id && entry.mapped && !entry.minimized())
            .map(|entry| (entry.window.clone(), entry.output_name.clone(), entry.tags))
        else {
            return;
        };
        if let Some(out) = out_name {
            self.output_states.set_active(out.clone());
            if !self.view_for(&out).intersects(tags) {
                self.set_view_raw(TagSet::single(tags.first()), false);
            }
        }
        self.focus(Some(window));
    }

    pub(crate) fn focus_last(&mut self) {
        let prev_in_tag = {
            let state = self.active_state();
            let tag_idx = state.view.first();
            state.prev_focus_by_tag[tag_idx].clone()
        };
        if let Some(win) = prev_in_tag
            && let Some(id) = self
                .windows
                .iter()
                .find(|entry| entry.window == win && entry.mapped && !entry.minimized())
                .map(|entry| entry.id)
        {
            self.focus_by_id(id);
            return;
        }
        let current = self.focused().cloned();
        if let Some(id) = self
            .windows
            .iter()
            .find(|entry| {
                entry.mapped && !entry.minimized() && current.as_ref() != Some(&entry.window)
            })
            .map(|entry| entry.id)
        {
            self.focus_by_id(id);
        }
    }

    pub(crate) fn toggle_all_floating(&mut self) {
        let Some(name) = self.active_output_name() else {
            return;
        };
        let Some(ref_idx) = self.focused_window_index() else {
            return;
        };
        let should_float = !self.windows[ref_idx].floating;
        let view = self.view_for(&name);
        let indices: Vec<usize> = self
            .windows
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                entry.mapped
                    && !entry.minimized()
                    && entry.output_name.as_deref() == Some(name.as_str())
                    && view.intersects(entry.tags)
            })
            .map(|(i, _)| i)
            .collect();
        for idx in indices {
            if should_float {
                if !self.windows[idx].floating {
                    let _ = self.make_floating(idx, true);
                }
            } else if self.windows[idx].floating {
                self.windows[idx].floating = false;
                self.windows[idx].scratchpad = None;
            }
        }
        self.relayout();
    }
}
