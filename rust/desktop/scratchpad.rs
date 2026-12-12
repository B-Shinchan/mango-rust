use smithay::{
    reexports::wayland_protocols::xdg::shell::server::xdg_toplevel,
    utils::{Point, Rectangle},
    wayland::shell::xdg::ToplevelSurface,
};

use super::{ClientWindow, Desktop};
use crate::{
    tags::TagSet,
    window_state::{Presentation, Scratchpad, requested_size},
};

impl Desktop {
    pub(crate) fn minimize_toplevel(&mut self, surface: &ToplevelSurface) {
        if let Some(index) = self
            .windows
            .iter()
            .position(|entry| entry.window.toplevel() == Some(surface))
        {
            self.minimize(index);
        }
    }

    pub(crate) fn minimize_focused(&mut self) {
        if let Some(index) = self.focused_window_index() {
            self.minimize(index);
        }
    }

    pub(super) fn minimize(&mut self, index: usize) {
        let entry = &self.windows[index];
        if !entry.mapped || entry.minimized() || self.drag.is_some_and(|drag| drag.id == entry.id) {
            return;
        }
        let mut entry = self.windows.remove(index);
        let was_floating = entry
            .scratchpad
            .map_or(entry.floating, Scratchpad::was_floating);
        entry.scratchpad = Some(Scratchpad::Hidden { was_floating });
        self.output_states.forget_focus(&entry.window);
        self.output_states
            .remove_client_layout_states(entry.id, &self.config.layout);
        self.space.unmap_elem(&entry.window);
        entry.window.set_activated(false);
        entry.set_suspended(true);
        if let Some(toplevel) = entry.window.toplevel() {
            toplevel.send_pending_configure();
        }
        self.windows.push(entry);
        self.relayout();
    }

    pub(super) fn unminimize(&mut self, index: usize) {
        let entry = &mut self.windows[index];
        if let Some(Scratchpad::Hidden { was_floating }) = entry.scratchpad {
            entry.scratchpad = None;
            entry.floating = was_floating;
            entry.set_suspended(false);
            let toplevel = entry.window.toplevel().cloned();
            self.relayout();
            if let Some(toplevel) = toplevel {
                toplevel.send_pending_configure();
            }
        }
    }

    pub(crate) fn restore_minimized(&mut self) {
        let Some(name) = self.active_output_name() else {
            return;
        };
        let index = self
            .focused_window_index()
            .filter(|&index| {
                matches!(
                    self.windows[index].scratchpad,
                    Some(Scratchpad::Shown { .. })
                )
            })
            .or_else(|| {
                self.windows.iter().position(|entry| {
                    entry.output_name.as_ref() == Some(&name)
                        && matches!(entry.scratchpad, Some(Scratchpad::Shown { .. }))
                })
            })
            .or_else(|| self.windows.iter().position(ClientWindow::minimized));
        let Some(index) = index else {
            return;
        };
        let tags = self
            .focused_window_index()
            .map_or_else(|| self.view(), |index| self.windows[index].tags);
        self.place_scratchpad(index, &name, tags, false);
    }

    pub(crate) fn toggle_scratchpad(&mut self) {
        let Some(name) = self.active_output_name() else {
            return;
        };
        if let Some(index) = self.windows.iter().position(|entry| {
            entry.output_name.as_ref() == Some(&name)
                && matches!(entry.scratchpad, Some(Scratchpad::Shown { .. }))
        }) {
            self.minimize(index);
        } else if let Some(index) = self
            .windows
            .iter()
            .rposition(|entry| entry.output_name.as_ref() == Some(&name) && entry.minimized())
        {
            self.place_scratchpad(index, &name, self.view(), true);
        }
    }

    pub(super) fn place_scratchpad(&mut self, index: usize, name: &str, tags: TagSet, show: bool) {
        let geometry = if show {
            self.space
                .outputs()
                .find(|output| output.name() == name)
                .cloned()
                .and_then(|output| {
                    let bounds = self.space.output_geometry(&output)?;
                    let work = self.layers.arrange(&output, bounds);
                    let size = (
                        work.size.w.saturating_mul(8) / 10,
                        work.size.h.saturating_mul(9) / 10,
                    );
                    let location = work.loc
                        + Point::from(((work.size.w - size.0) / 2, (work.size.h - size.1) / 2));
                    Some(Rectangle::new(location, size.into()))
                })
        } else {
            None
        };
        let entry = &mut self.windows[index];
        let Some(previous) = entry.scratchpad.take() else {
            return;
        };
        let was_floating = previous.was_floating();
        entry.floating = show || was_floating;
        entry.presentation = Presentation::Tiled;
        entry.output_name = Some(name.to_owned());
        entry.tags = tags;
        if show {
            entry.scratchpad = Some(Scratchpad::Shown { was_floating });
        }
        if let Some(mut geometry) = geometry {
            if let Some(toplevel) = entry.window.toplevel() {
                geometry.size = requested_size(toplevel, geometry.size);
            }
            entry.float_geometry = Some(geometry);
        }
        entry.set_suspended(false);
        let state = self.output_states.state_for_mut(Some(name));
        state.set_focus(state.view.first(), Some(entry.window.clone()));
        self.relayout();
    }
}

impl ClientWindow {
    fn set_suspended(&self, suspended: bool) {
        if let Some(toplevel) = self.window.toplevel() {
            toplevel.with_pending_state(|pending| {
                if suspended {
                    pending.states.set(xdg_toplevel::State::Suspended);
                } else {
                    pending.states.unset(xdg_toplevel::State::Suspended);
                }
            });
        }
        #[cfg(feature = "xwayland")]
        if let Some(surface) = self.window.x11_surface() {
            let _ = surface.set_suspended(suspended);
        }
    }
}
