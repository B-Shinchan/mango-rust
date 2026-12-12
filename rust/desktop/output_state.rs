use std::collections::BTreeMap;

use smithay::{desktop::Window, output::Output};

use crate::{
    backend::OutputSerial,
    common::types::MAX_TAGS,
    config::{LayoutConfig, MangoConfig, MonitorMatch},
    layout::{
        Layout,
        dwindle::DwindleTree,
        scroll::{ScrollerState, TagScrollerDefaults},
    },
    tags::TagSet,
};

#[derive(Clone, Debug)]
pub(crate) struct OutputState {
    pub(crate) view: TagSet,
    pub(crate) prev_view: TagSet,
    pub(crate) gaps: (i32, i32, i32, i32),
    pub(crate) enable_gaps: bool,
    pub(crate) layouts: [Layout; MAX_TAGS],
    pub(crate) master_counts: [usize; MAX_TAGS],
    pub(crate) master_factors: [f32; MAX_TAGS],
    pub(crate) scroller_defaults: [TagScrollerDefaults; MAX_TAGS],
    pub(crate) render_borders: [bool; MAX_TAGS],
    pub(crate) focus_by_tag: [Option<Window>; MAX_TAGS],
    pub(crate) prev_focus_by_tag: [Option<Window>; MAX_TAGS],
    pub(crate) dwindle_trees: [Option<DwindleTree>; MAX_TAGS],
    pub(crate) scroller_states: [Option<ScrollerState>; MAX_TAGS],
}

impl OutputState {
    fn from_config(config: &MangoConfig, monitor: Option<MonitorMatch<'_>>) -> Self {
        Self {
            view: TagSet::FIRST,
            prev_view: TagSet::FIRST,
            gaps: (
                config.layout.gap_outer_horizontal,
                config.layout.gap_outer_vertical,
                config.layout.gap_inner_horizontal,
                config.layout.gap_inner_vertical,
            ),
            enable_gaps: true,
            layouts: std::array::from_fn(|index| {
                config.resolve_tag_settings(index + 1, monitor).layout
            }),
            master_counts: std::array::from_fn(|index| {
                config.resolve_tag_settings(index + 1, monitor).master_count
            }),
            master_factors: std::array::from_fn(|index| {
                config
                    .resolve_tag_settings(index + 1, monitor)
                    .master_factor
            }),
            scroller_defaults: std::array::from_fn(|index| {
                let resolved = config.resolve_tag_settings(index + 1, monitor);
                TagScrollerDefaults {
                    default_proportion: resolved.scroller_default_proportion,
                    default_proportion_single: resolved.scroller_default_proportion_single,
                    ignore_proportion_single: resolved.scroller_ignore_proportion_single,
                }
            }),
            render_borders: std::array::from_fn(|index| {
                !config
                    .resolve_tag_settings(index + 1, monitor)
                    .no_render_border
            }),
            focus_by_tag: std::array::from_fn(|_| None),
            prev_focus_by_tag: std::array::from_fn(|_| None),
            dwindle_trees: std::array::from_fn(|_| None),
            scroller_states: std::array::from_fn(|_| None),
        }
    }

    pub(crate) fn set_focus(&mut self, tag_idx: usize, focus: Option<Window>) {
        if self.focus_by_tag[tag_idx] != focus {
            if let Some(prev) = self.focus_by_tag[tag_idx].take() {
                self.prev_focus_by_tag[tag_idx] = Some(prev);
            }
            self.focus_by_tag[tag_idx] = focus;
        }
    }

    pub(super) fn reapply_config(
        &mut self,
        old: &MangoConfig,
        new: &MangoConfig,
        monitor: Option<MonitorMatch<'_>>,
    ) {
        let old_count = old.layout.tag_count;
        let count = new.layout.tag_count;
        self.view = self.view.restrict(count);
        self.prev_view = self.prev_view.restrict(count);
        for index in 0..usize::max(old_count, count) {
            if index >= usize::min(old_count, count) {
                self.reset_slot(index, new, monitor);
                continue;
            }
            let old_tag = old.resolve_tag_settings(index + 1, monitor);
            let new_tag = new.resolve_tag_settings(index + 1, monitor);
            if old_tag.layout != new_tag.layout {
                self.layouts[index] = new_tag.layout;
            }
            if old_tag.master_count != new_tag.master_count {
                self.master_counts[index] = new_tag.master_count;
            }
            if old_tag.master_factor != new_tag.master_factor {
                self.master_factors[index] = new_tag.master_factor;
            }
            self.scroller_defaults[index] = TagScrollerDefaults {
                default_proportion: new_tag.scroller_default_proportion,
                default_proportion_single: new_tag.scroller_default_proportion_single,
                ignore_proportion_single: new_tag.scroller_ignore_proportion_single,
            };
            if old_tag.no_render_border != new_tag.no_render_border {
                self.render_borders[index] = !new_tag.no_render_border;
            }
        }
    }

    pub(crate) fn reset_slot(
        &mut self,
        slot_idx: usize,
        config: &MangoConfig,
        monitor: Option<MonitorMatch<'_>>,
    ) {
        if slot_idx >= MAX_TAGS {
            return;
        }
        let resolved = config.resolve_tag_settings(slot_idx + 1, monitor);
        self.layouts[slot_idx] = resolved.layout;
        self.master_counts[slot_idx] = resolved.master_count;
        self.master_factors[slot_idx] = resolved.master_factor;
        self.scroller_defaults[slot_idx] = TagScrollerDefaults {
            default_proportion: resolved.scroller_default_proportion,
            default_proportion_single: resolved.scroller_default_proportion_single,
            ignore_proportion_single: resolved.scroller_ignore_proportion_single,
        };
        self.render_borders[slot_idx] = !resolved.no_render_border;
        self.focus_by_tag[slot_idx] = None;
        self.prev_focus_by_tag[slot_idx] = None;
        self.dwindle_trees[slot_idx] = None;
        self.scroller_states[slot_idx] = None;
    }

    pub(crate) fn move_slot(
        &mut self,
        dst_idx: usize,
        src_idx: usize,
        config: &MangoConfig,
        monitor: Option<MonitorMatch<'_>>,
    ) {
        if dst_idx == src_idx || dst_idx >= MAX_TAGS || src_idx >= MAX_TAGS {
            return;
        }
        self.layouts[dst_idx] = self.layouts[src_idx];
        self.master_counts[dst_idx] = self.master_counts[src_idx];
        self.master_factors[dst_idx] = self.master_factors[src_idx];
        self.scroller_defaults[dst_idx] = self.scroller_defaults[src_idx];
        self.render_borders[dst_idx] = self.render_borders[src_idx];
        self.focus_by_tag[dst_idx] = self.focus_by_tag[src_idx].take();
        self.prev_focus_by_tag[dst_idx] = self.prev_focus_by_tag[src_idx].take();
        self.dwindle_trees[dst_idx] = self.dwindle_trees[src_idx].take();
        self.scroller_states[dst_idx] = self.scroller_states[src_idx].take();
        self.reset_slot(src_idx, config, monitor);
    }
}

pub(super) struct OwnedMonitorMatch {
    pub(super) name: String,
    make: Option<String>,
    model: Option<String>,
    serial: Option<String>,
}

impl OwnedMonitorMatch {
    pub(super) fn from_output(output: &Output) -> Self {
        let props = output.physical_properties();
        Self {
            name: output.name(),
            make: (!props.make.is_empty()).then_some(props.make),
            model: (!props.model.is_empty()).then_some(props.model),
            serial: output
                .user_data()
                .get::<OutputSerial>()
                .map(|serial| serial.0.clone()),
        }
    }

    pub(super) fn as_match(&self) -> MonitorMatch<'_> {
        MonitorMatch {
            name: &self.name,
            make: self.make.as_deref(),
            model: self.model.as_deref(),
            serial: self.serial.as_deref(),
        }
    }
}

/// Per-output tag, layout, master, and focus state isolated across outputs.
pub(crate) struct OutputRegistry {
    outputs: BTreeMap<String, OutputState>,
    pub(super) default_state: OutputState,
    active_output: Option<String>,
}

impl OutputRegistry {
    pub(crate) fn new(config: &MangoConfig) -> Self {
        Self {
            outputs: BTreeMap::new(),
            default_state: OutputState::from_config(config, None),
            active_output: None,
        }
    }

    pub(crate) fn register_output(&mut self, config: &MangoConfig, output: &Output) {
        let mon = OwnedMonitorMatch::from_output(output);
        let state = OutputState::from_config(config, Some(mon.as_match()));
        self.outputs.entry(mon.name.clone()).or_insert(state);
        if self.active_output.is_none() {
            self.active_output = Some(mon.name);
        }
    }

    pub(crate) fn reset_all_gaps(&mut self, defaults: (i32, i32, i32, i32)) {
        self.default_state.gaps = defaults;
        self.default_state.enable_gaps = true;
        for state in self.outputs.values_mut() {
            state.gaps = defaults;
            state.enable_gaps = true;
        }
    }

    pub(crate) fn remove_output(
        &mut self,
        removed_name: &str,
        space_fallback: Option<String>,
    ) -> Option<String> {
        self.outputs.remove(removed_name);
        let fallback = space_fallback.or_else(|| self.outputs.keys().next().cloned());
        if self.active_output.as_deref() == Some(removed_name) {
            self.active_output = fallback.clone();
        }
        fallback
    }

    pub(crate) fn active_name(&self) -> Option<String> {
        self.active_output.clone()
    }

    pub(crate) fn set_active(&mut self, name: String) {
        self.active_output = Some(name);
    }

    pub(crate) fn state_for(&self, name: Option<&str>) -> &OutputState {
        name.and_then(|key| self.outputs.get(key))
            .unwrap_or(&self.default_state)
    }

    pub(crate) fn state_for_mut(&mut self, name: Option<&str>) -> &mut OutputState {
        if let Some(key) = name
            && self.outputs.contains_key(key)
        {
            return self.outputs.get_mut(key).expect("key checked above");
        }
        &mut self.default_state
    }

    pub(crate) fn get_mut(&mut self, name: &str) -> Option<&mut OutputState> {
        self.outputs.get_mut(name)
    }

    pub(crate) fn set_layout(&mut self, output_name: Option<&str>, layout: Layout) {
        let state = self.state_for_mut(output_name);
        let idx = state.view.first();
        state.layouts[idx] = layout;
    }

    pub(crate) fn set_view(
        &mut self,
        output_name: Option<&str>,
        tags: TagSet,
        view_current_to_back: bool,
    ) -> bool {
        let state = self.state_for_mut(output_name);
        if state.view == tags {
            if view_current_to_back && state.prev_view != state.view {
                std::mem::swap(&mut state.view, &mut state.prev_view);
                return true;
            }
            return false;
        }
        state.prev_view = state.view;
        state.view = tags;
        true
    }

    pub(crate) fn forget_focus(&mut self, window: &Window) {
        let clear_state = |state: &mut OutputState| {
            for focus in &mut state.focus_by_tag {
                if focus.as_ref() == Some(window) {
                    *focus = None;
                }
            }
            for prev in &mut state.prev_focus_by_tag {
                if prev.as_ref() == Some(window) {
                    *prev = None;
                }
            }
        };
        clear_state(&mut self.default_state);
        for state in self.outputs.values_mut() {
            clear_state(state);
        }
    }

    pub(crate) fn remove_client_layout_states(&mut self, client_id: u64, cfg: &LayoutConfig) {
        let clear_state = |state: &mut OutputState| {
            for tree in state.dwindle_trees.iter_mut().flatten() {
                tree.remove(client_id, cfg);
            }
            for scroller in state.scroller_states.iter_mut().flatten() {
                scroller.remove_client(client_id);
            }
        };
        clear_state(&mut self.default_state);
        for state in self.outputs.values_mut() {
            clear_state(state);
        }
    }

    pub(crate) fn prune_client_untagged_states(
        &mut self,
        output_name: Option<&str>,
        client_id: u64,
        tags: TagSet,
        cfg: &LayoutConfig,
    ) {
        let state = self.state_for_mut(output_name);
        for idx in 0..MAX_TAGS {
            if !tags.intersects(TagSet::single(idx)) {
                if let Some(tree) = &mut state.dwindle_trees[idx] {
                    tree.remove(client_id, cfg);
                }
                if let Some(scroller) = &mut state.scroller_states[idx] {
                    scroller.remove_client(client_id);
                }
            }
        }
    }

    pub(crate) fn layout_for(&self, output_name: &str, index: usize) -> Layout {
        self.state_for(Some(output_name)).layouts[index]
    }

    pub(crate) fn render_borders_for(&self, output_name: &str, index: usize) -> bool {
        self.state_for(Some(output_name)).render_borders[index]
    }

    pub(crate) fn view_for(&self, output_name: &str) -> TagSet {
        self.state_for(Some(output_name)).view
    }

    #[cfg(test)]
    pub(crate) fn master_settings_for(&self, output_name: &str, index: usize) -> (usize, f32) {
        let state = self.state_for(Some(output_name));
        (state.master_counts[index], state.master_factors[index])
    }
}
