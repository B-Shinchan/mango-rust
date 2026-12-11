use std::path::Path;

use smithay::input::keyboard::XkbConfig;

use super::{Desktop, OwnedMonitorMatch};
use crate::{common::util::get_layout_abbr, config::MangoConfig, tags::TagSet};

impl Desktop {
    pub(crate) fn reload_config(&mut self, explicit_path: Option<&Path>) -> Result<(), String> {
        let path = explicit_path.or(self.config.source_path.as_deref());
        let loaded = MangoConfig::load(path).map_err(|error| error.to_string())?;
        if loaded.errors.has_errors() {
            return Err(loaded.errors.format_detailed_report());
        }
        self.reapply_config(loaded, true)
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
        self.reapply_config(updated, reset_gaps)
    }

    fn reapply_config(&mut self, updated: MangoConfig, reset_gaps: bool) -> Result<(), String> {
        if updated.layout.xkb_rules_layout != self.config.layout.xkb_rules_layout
            && let Some(keyboard) = self.seat.get_keyboard()
        {
            keyboard
                .set_xkb_config(
                    self,
                    XkbConfig {
                        layout: &updated.layout.xkb_rules_layout,
                        ..Default::default()
                    },
                )
                .map_err(|error| format!("could not apply xkb_rules_layout: {error}"))?;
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
        self.config = updated;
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
