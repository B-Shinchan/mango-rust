use super::*;
use smithay::{
    backend::renderer::utils::with_renderer_surface_state,
    xwayland::{
        X11Surface,
        xwm::{WmWindowType, XwmId},
    },
};

impl Desktop {
    fn x11_window_index(&self, surface: &X11Surface) -> Option<usize> {
        self.windows
            .iter()
            .position(|entry| entry.window.x11_surface() == Some(surface))
    }

    pub(crate) fn add_x11_surface(&mut self, surface: X11Surface) {
        let Some(wl_surface) = surface.wl_surface() else {
            return;
        };
        let buffered = with_renderer_surface_state(&wl_surface, |state| state.buffer().is_some())
            .unwrap_or(false);
        if surface.is_override_redirect() {
            if !self
                .x11_overrides
                .iter()
                .any(|window| window.x11_surface() == Some(&surface))
            {
                let window = Window::new_x11_window(surface.clone());
                window.override_z_index(4);
                self.x11_overrides.push(window);
            }
            if buffered {
                self.place_override_redirect(&surface, surface.geometry());
            }
            return;
        }
        if self.x11_window_index(&surface).is_some() {
            return;
        }
        let floating = surface.is_transient_for().is_some()
            || matches!(
                surface.window_type(),
                Some(
                    WmWindowType::Dialog
                        | WmWindowType::Utility
                        | WmWindowType::Splash
                        | WmWindowType::Toolbar
                )
            );
        let presentation = if surface.is_fullscreen() {
            Presentation::Fullscreen
        } else if surface.is_maximized() {
            Presentation::Maximized
        } else {
            Presentation::Tiled
        };
        let geometry = surface.geometry();
        let index = self.windows.len();
        self.windows.push(ClientWindow {
            id: self.next_window_id,
            window: Window::new_x11_window(surface),
            tags: self.view(),
            output_name: self.active_output_name(),
            geometry,
            presentation,
            floating,
            scratchpad: None,
            urgent: false,
            effects: Default::default(),
            no_border: false,
            no_shadow: false,
            focused_opacity: None,
            unfocused_opacity: None,
            allow_csd: false,
            activation_bypass: false,
            float_geometry: floating.then_some(geometry),
            tiled_geometry: Rectangle::default(),
            mapped: false,
            foreign_toplevel: None,
        });
        self.next_window_id += 1;
        if buffered {
            self.map_x11_window(index);
        }
    }

    fn map_x11_window(&mut self, index: usize) {
        let mut entry = self.windows.remove(index);
        entry.window.on_commit();
        entry.mapped = true;
        entry.output_name = self.active_output_name();
        entry.tags = self.view();
        self.insert_mapped_client(entry);
        self.x11_dirty = true;
        self.relayout();
    }

    pub(super) fn update_x11_window(
        &mut self,
        root: &WlSurface,
        root_commit: bool,
        buffered: bool,
    ) -> bool {
        if let Some(window) = self.x11_overrides.iter().find(|window| {
            window
                .x11_surface()
                .and_then(X11Surface::wl_surface)
                .as_ref()
                == Some(root)
        }) {
            window.on_commit();
            if root_commit {
                if buffered && let Some(surface) = window.x11_surface() {
                    self.space
                        .map_element(window.clone(), surface.geometry().loc, false);
                } else {
                    self.space.unmap_elem(window);
                }
            }
            return true;
        }
        let Some(index) = self.windows.iter().position(|entry| {
            entry
                .window
                .x11_surface()
                .and_then(X11Surface::wl_surface)
                .as_ref()
                == Some(root)
        }) else {
            return false;
        };
        self.windows[index].window.on_commit();
        if root_commit {
            if buffered && !self.windows[index].mapped {
                self.map_x11_window(index);
            } else if !buffered && self.windows[index].mapped {
                let entry = &mut self.windows[index];
                entry.mapped = false;
                entry.close_foreign_toplevel(&mut self.foreign_toplevels);
                self.taskbars.close(entry.id);
                self.space.unmap_elem(&entry.window);
                self.output_states.forget_focus(&entry.window);
                self.output_states
                    .remove_client_layout_states(entry.id, &self.config.layout);
                self.relayout();
            }
        }
        true
    }

    pub(crate) fn update_x11_toplevel_metadata(&mut self, surface: &X11Surface) {
        if let Some(index) = self.x11_window_index(surface)
            && self.windows[index].mapped
        {
            self.windows[index].update_foreign_toplevel();
            self.x11_dirty = true;
        }
    }

    pub(crate) fn place_override_redirect(
        &mut self,
        surface: &X11Surface,
        geometry: Rectangle<i32, Logical>,
    ) {
        if let Some(window) = self
            .x11_overrides
            .iter()
            .find(|window| window.x11_surface() == Some(surface))
            && surface.wl_surface().is_some_and(|surface| {
                with_renderer_surface_state(&surface, |state| state.buffer().is_some())
                    .unwrap_or(false)
            })
        {
            window.on_commit();
            self.space.map_element(window.clone(), geometry.loc, false);
            self.x11_dirty = true;
        }
    }

    pub(crate) fn configure_x11_surface(
        &mut self,
        surface: &X11Surface,
        geometry: Rectangle<i32, Logical>,
    ) {
        if let Some(index) = self.x11_window_index(surface) {
            let entry = &mut self.windows[index];
            if entry.floating && entry.presentation == Presentation::Tiled {
                entry.float_geometry = Some(geometry);
                self.relayout();
                self.x11_dirty = true;
                return;
            }
            if entry.mapped {
                let _ = surface.configure(None);
                return;
            }
        }
        let _ = surface.configure(geometry);
    }

    pub(crate) fn present_x11_surface(
        &mut self,
        surface: &X11Surface,
        requested: Presentation,
        enabled: bool,
    ) {
        if let Some(index) = self.x11_window_index(surface) {
            let entry = &mut self.windows[index];
            if enabled {
                entry.presentation = requested;
                entry.scratchpad = None;
            } else if entry.presentation == requested {
                entry.presentation = Presentation::Tiled;
            }
            self.relayout();
            self.x11_dirty = true;
        }
    }

    pub(crate) fn minimize_x11_surface(&mut self, surface: &X11Surface) {
        if let Some(index) = self.x11_window_index(surface) {
            self.minimize(index);
            self.x11_dirty = true;
        }
    }

    pub(crate) fn restore_x11_surface(&mut self, surface: &X11Surface) {
        if let Some(index) = self.x11_window_index(surface)
            && self.windows[index].minimized()
            && let Some(name) = self.active_output_name()
        {
            self.place_scratchpad(index, &name, self.view(), false);
            self.x11_dirty = true;
        }
    }

    pub(crate) fn remove_x11_surface(&mut self, surface: &X11Surface) {
        if let Some(index) = self.x11_window_index(surface) {
            self.remove_managed_window(index);
            self.x11_dirty = true;
        }
        if let Some(index) = self
            .x11_overrides
            .iter()
            .position(|window| window.x11_surface() == Some(surface))
        {
            self.space.unmap_elem(&self.x11_overrides.remove(index));
            self.x11_dirty = true;
        }
    }

    pub(crate) fn remove_x11_session(&mut self, id: XwmId) {
        let surfaces: Vec<_> = self
            .windows
            .iter()
            .map(|entry| &entry.window)
            .chain(self.x11_overrides.iter())
            .filter_map(Window::x11_surface)
            .filter(|surface| surface.xwm_id() == Some(id))
            .cloned()
            .collect();
        for surface in surfaces {
            self.remove_x11_surface(&surface);
        }
    }
}
