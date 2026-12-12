use super::Desktop;
use crate::{
    common::types::MAX_TAGS,
    dispatch::{DispatchAction, launch_spawn, launch_spawn_shell},
    tags::TagSet,
};

impl Desktop {
    pub(crate) fn set_key_mode(&mut self, mode: &str) {
        let trimmed = mode.trim();
        if !trimmed.is_empty() {
            self.key_mode = trimmed.chars().take(27).collect();
        }
    }

    pub(crate) fn run_startup_commands(&self) {
        for cmd in &self.config.exec {
            launch_spawn_shell(
                cmd,
                self.wayland_socket.as_deref(),
                self.ipc_socket_path.as_deref(),
                self.x11_display.as_deref(),
                &self.config.env,
            );
        }
        for cmd in &self.config.exec_once {
            launch_spawn_shell(
                cmd,
                self.wayland_socket.as_deref(),
                self.ipc_socket_path.as_deref(),
                self.x11_display.as_deref(),
                &self.config.env,
            );
        }
    }

    pub(crate) fn run_reload_exec_commands(&self) {
        for cmd in &self.config.exec {
            launch_spawn_shell(
                cmd,
                self.wayland_socket.as_deref(),
                self.ipc_socket_path.as_deref(),
                self.x11_display.as_deref(),
                &self.config.env,
            );
        }
    }

    pub(crate) fn spawn_command(&self, command: &str, via_shell: bool) {
        let trimmed = command.trim();
        if trimmed.is_empty() {
            return;
        }
        if via_shell {
            launch_spawn_shell(
                trimmed,
                self.wayland_socket.as_deref(),
                self.ipc_socket_path.as_deref(),
                self.x11_display.as_deref(),
                &self.config.env,
            );
        } else {
            launch_spawn(
                trimmed,
                self.wayland_socket.as_deref(),
                self.ipc_socket_path.as_deref(),
                self.x11_display.as_deref(),
                &self.config.env,
            );
        }
    }

    pub(crate) fn spawn_on_empty(&mut self, command: &str, tags: TagSet) {
        if !tags.within(self.config.layout.tag_count) {
            return;
        }
        let active_name = self.active_output_name();
        let is_empty = !self.windows.iter().any(|entry| {
            entry.mapped
                && !entry.minimized()
                && entry.output_name == active_name
                && entry.tags.intersects(tags)
        });
        self.set_view(tags);
        if is_empty {
            self.spawn_command(command, true);
        }
    }

    pub(crate) fn execute_dispatch(
        &mut self,
        action: DispatchAction,
        target_client: Option<u64>,
    ) -> Result<(), String> {
        if let Some(id) = target_client
            && !self.mapped_windows().any(|entry| entry.id == id)
        {
            return Err("client not found".to_owned());
        }
        self.set_target_client_override(target_client);
        let result = self.execute_dispatch_inner(action);
        self.set_target_client_override(None);
        result
    }

    fn execute_dispatch_inner(&mut self, action: DispatchAction) -> Result<(), String> {
        let tag_count = self.config.layout.tag_count;
        let check_tags = |tags: TagSet| tags == TagSet::all(MAX_TAGS) || tags.within(tag_count);
        match action {
            DispatchAction::View(tags, _)
            | DispatchAction::ComboView(tags)
            | DispatchAction::Retag(tags, _)
            | DispatchAction::RetagSilent(tags)
            | DispatchAction::ViewCrossMonitor(tags, _)
            | DispatchAction::TagCrossMonitor(tags, _)
            | DispatchAction::SpawnOnEmpty(_, tags)
                if !check_tags(tags) =>
            {
                return Err("tag is outside the configured range".to_owned());
            }
            DispatchAction::View(tags, false) => self.set_view(tags),
            DispatchAction::View(tags, true) => self.toggle_view(tags),
            DispatchAction::ComboView(tags) => self.combo_view(tags),
            DispatchAction::ViewAdjacent(direction, occupied_only) => {
                self.view_adjacent_tags(direction, occupied_only);
            }
            DispatchAction::ViewInsert(next) => self.view_insert(next),
            DispatchAction::Retag(tags, toggle) => self.retag_focused(tags, toggle),
            DispatchAction::RetagSilent(tags) => self.retag_silent(tags),
            DispatchAction::TagAdjacent(direction) => self.tag_adjacent(direction),
            DispatchAction::ViewCrossMonitor(tags, target) => {
                self.view_cross_monitor(&target, tags);
            }
            DispatchAction::TagCrossMonitor(tags, target) => {
                self.tag_cross_monitor(&target, tags);
            }
            DispatchAction::Layout(layout) => self.set_layout(layout),
            DispatchAction::SwitchLayout => self.switch_layout(),
            DispatchAction::Zoom => self.zoom(),
            DispatchAction::ExchangeClient(dir) => self.exchange_client(dir),
            DispatchAction::ExchangeStackClient(backwards) => self.exchange_stack_client(backwards),
            DispatchAction::MoveClient(dir) => self.move_client(dir),
            DispatchAction::CenterWin => self.center_focused(),
            DispatchAction::FocusId(id) => self.focus_by_id(id),
            DispatchAction::FocusLast => self.focus_last(),
            DispatchAction::FocusStack(backwards) => self.cycle_focus(backwards),
            DispatchAction::ResizeWin(width, height) => self.resize_focused(width, height),
            DispatchAction::MoveWin(x, y) => self.move_focused(x, y),
            DispatchAction::ToggleFloating => self.toggle_floating(),
            DispatchAction::ToggleAllFloating => self.toggle_all_floating(),
            DispatchAction::Minimize => self.minimize_focused(),
            DispatchAction::RestoreMinimized => self.restore_minimized(),
            DispatchAction::ToggleScratchpad => self.toggle_scratchpad(),
            DispatchAction::FocusDirection(direction) => self.focus_direction(direction),
            DispatchAction::FocusMonitor(target) => self.focus_monitor(&target),
            DispatchAction::SendToMonitor(target, keep_tags) => {
                self.send_to_monitor(&target, keep_tags);
            }
            DispatchAction::MasterFactor(adjustment) => self.set_master_factor(adjustment),
            DispatchAction::MasterCount(adjustment) => self.change_master_count(adjustment),
            DispatchAction::SetProportion(proportion) => self.set_proportion(proportion),
            DispatchAction::SwitchProportionPreset => self.switch_proportion_preset(),
            DispatchAction::ScrollerStack(dir) => self.scroller_stack(dir),
            DispatchAction::DwindleSplitDir(mode) => self.dwindle_set_split_direction(mode),
            DispatchAction::DwindleToggleCurrentSplit => self.dwindle_toggle_current_split(),
            DispatchAction::Close => self.close_focused(),
            DispatchAction::SmartClose => self.smart_close_focused(),
            DispatchAction::TogglePresentation(mode) => self.toggle_presentation(mode),
            DispatchAction::AdjustGaps(oh, ov, ih, iv) => self.adjust_gaps(oh, ov, ih, iv),
            DispatchAction::ToggleGaps => self.toggle_gaps(),
            DispatchAction::ResetGaps => self.reset_gaps(),
            DispatchAction::ReloadConfig(path) => {
                self.reload_config(path.as_deref().map(std::path::Path::new))?;
            }
            DispatchAction::SetOption(key, value) => self.set_option(&key, &value)?,
            DispatchAction::MoveResize(mode) => self.start_compositor_drag(mode, 0),
            DispatchAction::ToggleRenderBorder => self.toggle_render_border(),
            DispatchAction::SwitchKeyboardLayout => self.switch_keyboard_layout(),
            DispatchAction::Spawn(cmd, via_shell) => self.spawn_command(&cmd, via_shell),
            DispatchAction::SpawnOnEmpty(cmd, tags) => self.spawn_on_empty(&cmd, tags),
            DispatchAction::SetKeyMode(mode) => self.set_key_mode(&mode),
            DispatchAction::ChangeVt(vt) => self.pending_vt = Some(vt),
            DispatchAction::Quit => self.request_quit(),
            DispatchAction::Unimplemented(name) => {
                tracing::debug!("keybinding action '{name}' is not implemented yet");
            }
        }
        Ok(())
    }
}
