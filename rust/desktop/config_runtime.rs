use std::path::Path;

use super::{Desktop, OwnedMonitorMatch};
use crate::{common::util::get_layout_abbr, config::MangoConfig, tags::TagSet};

impl Desktop {
    pub(crate) fn reload_config(&mut self, explicit_path: Option<&Path>) -> Result<(), String> {
        let path = explicit_path.or(self.config.source_path.as_deref());
        let loaded = match MangoConfig::load(path) {
            Ok(loaded) => loaded,
            Err(error) => {
                let msg = error.to_string();
                self.last_reload_error = Some(msg.clone());
                return Err(msg);
            }
        };
        if loaded.errors.has_errors() {
            let msg = loaded.errors.format_detailed_report();
            self.last_reload_error = Some(msg.clone());
            return Err(msg);
        }
        match self.reapply_config(loaded, true, true, true) {
            Ok(()) => {
                self.last_reload_error = None;
                Ok(())
            }
            Err(msg) => {
                self.last_reload_error = Some(msg.clone());
                Err(msg)
            }
        }
    }

    pub(crate) fn set_option(&mut self, key: &str, value: &str) -> Result<(), String> {
        let mut updated = self.config.clone();
        updated.apply_runtime_option(key, value)?;
        let reset_gaps = matches!(
            key,
            "gap_inner_horizontal"
                | "gap_inner_vertical"
                | "gap_outer_horizontal"
                | "gap_outer_vertical"
        );
        self.reapply_config(updated, reset_gaps, false, false)
    }

    fn reapply_config(
        &mut self,
        updated: MangoConfig,
        reset_gaps: bool,
        run_exec: bool,
        reset_once_rules: bool,
    ) -> Result<(), String> {
        let xkb_changed = updated.keyboard.rules != self.config.keyboard.rules
            || updated.keyboard.model != self.config.keyboard.model
            || updated.keyboard.layout != self.config.keyboard.layout
            || updated.keyboard.variant != self.config.keyboard.variant
            || updated.keyboard.options != self.config.keyboard.options;
        let repeat_changed = updated.keyboard.repeat_rate != self.config.keyboard.repeat_rate
            || updated.keyboard.repeat_delay != self.config.keyboard.repeat_delay;

        if let Some(keyboard) = self.seat.get_keyboard() {
            if xkb_changed {
                keyboard
                    .set_xkb_config(self, updated.keyboard.smithay_xkb_config())
                    .map_err(|error| format!("could not apply xkb_rules_*: {error}"))?;
            }
            if repeat_changed {
                keyboard.change_repeat_info(
                    updated.keyboard.repeat_rate,
                    updated.keyboard.repeat_delay,
                );
            }
        }
        self.output_states
            .default_state
            .reapply_config(&self.config, &updated, None);
        for output in self.space.outputs() {
            let monitor = OwnedMonitorMatch::from_output(output);
            if let Some(state) = self.output_states.get_mut(&monitor.name) {
                state.reapply_config(&self.config, &updated, Some(monitor.as_match()));
            }
        }
        let count = updated.layout.tag_count;
        if count < self.config.layout.tag_count {
            for window in &mut self.windows {
                if !window.tags.within(count) {
                    window.tags = TagSet::single(count - 1);
                    self.output_states.forget_focus(&window.window);
                    self.output_states.prune_client_untagged_states(
                        window.output_name.as_deref(),
                        window.id,
                        window.tags,
                        &updated.layout,
                    );
                }
            }
        }
        let clear_repeat = reset_once_rules
            || xkb_changed
            || repeat_changed
            || updated.key_bindings != self.config.key_bindings;
        self.config = updated;
        if reset_once_rules {
            self.applied_once_window_rules.clear();
        }
        if clear_repeat {
            self.config_generation = self.config_generation.wrapping_add(1);
            self.shortcut_repeat = None;
        }
        if reset_gaps {
            let settings = &self.config.layout;
            self.output_states.reset_all_gaps((
                settings.gap_outer_horizontal,
                settings.gap_outer_vertical,
                settings.gap_inner_horizontal,
                settings.gap_inner_vertical,
            ));
        }
        self.relayout();
        if run_exec {
            self.run_reload_exec_commands();
        }
        Ok(())
    }

    pub(crate) fn keyboard_layout_abbr(&self) -> String {
        let active = self.seat.get_keyboard().map_or(0, |keyboard| {
            keyboard.modifier_state().serialized.layout_effective as usize
        });
        let name = self
            .config
            .layout
            .xkb_rules_layout
            .split(',')
            .map(str::trim)
            .nth(active)
            .filter(|name| !name.is_empty())
            .unwrap_or("us");
        get_layout_abbr(name)
    }
}
