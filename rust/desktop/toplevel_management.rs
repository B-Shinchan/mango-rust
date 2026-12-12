use std::collections::{HashMap, hash_map::Entry};

use smithay::{
    output::Output,
    reexports::wayland_server::{
        Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
        protocol::wl_output::WlOutput,
    },
};
use wayland_protocols_wlr::foreign_toplevel::v1::server::{
    zwlr_foreign_toplevel_handle_v1::{self as handle, ZwlrForeignToplevelHandleV1 as Handle},
    zwlr_foreign_toplevel_manager_v1::{self as manager, ZwlrForeignToplevelManagerV1 as Manager},
};

use super::{Desktop, toplevel_list::protocol_label, window_identifiers};
use crate::{keyboard_focus::KeyboardFocus, window_state::Presentation};

#[derive(Default)]
pub(super) struct Taskbars {
    bindings: Vec<Binding>,
}

struct Binding {
    client: Client,
    manager: Option<Manager>,
    windows: HashMap<u64, PublishedWindow>,
}

struct PublishedWindow {
    handle: Handle,
    app_id: String,
    title: String,
    outputs: Vec<WlOutput>,
    state: Option<WindowState>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct WindowState {
    presentation: Presentation,
    minimized: bool,
    active: bool,
}

impl PublishedWindow {
    fn new(handle: Handle) -> Self {
        Self {
            handle,
            app_id: String::new(),
            title: String::new(),
            outputs: Vec::new(),
            state: None,
        }
    }

    fn update(&mut self, app_id: &str, title: &str, outputs: Vec<WlOutput>, state: WindowState) {
        let initial = self.state.is_none();
        let mut changed = false;
        if initial || self.app_id != app_id {
            self.app_id = app_id.to_owned();
            self.handle.app_id(self.app_id.clone());
            changed = true;
        }
        if initial || self.title != title {
            self.title = title.to_owned();
            self.handle.title(self.title.clone());
            changed = true;
        }
        for output in &self.outputs {
            if output.is_alive() && !outputs.contains(output) {
                self.handle.output_leave(output);
                changed = true;
            }
        }
        for output in &outputs {
            if !self.outputs.contains(output) {
                self.handle.output_enter(output);
                changed = true;
            }
        }
        self.outputs = outputs;

        if self.state != Some(state) {
            self.state = Some(state);
            let flags = [
                (
                    state.presentation == Presentation::Maximized,
                    handle::State::Maximized,
                ),
                (state.minimized, handle::State::Minimized),
                (state.active, handle::State::Activated),
                (
                    self.handle.version() >= 2 && state.presentation == Presentation::Fullscreen,
                    handle::State::Fullscreen,
                ),
            ];
            self.handle.state(
                flags
                    .iter()
                    .filter(|(enabled, _)| *enabled)
                    .flat_map(|(_, flag)| u32::from(*flag).to_ne_bytes())
                    .collect(),
            );
            changed = true;
        }
        if changed {
            self.handle.done();
        }
    }
}

impl Taskbars {
    pub(super) fn new(display: &DisplayHandle) -> Self {
        display.create_global::<Desktop, Manager, _>(2, ());
        Self::default()
    }

    pub(super) fn close(&mut self, id: u64) {
        for binding in &mut self.bindings {
            if let Some(window) = binding.windows.remove(&id) {
                window.handle.closed();
            }
        }
    }

    fn owns_handle(&self, id: u64, handle: &Handle) -> bool {
        self.bindings.iter().any(|binding| {
            binding
                .windows
                .get(&id)
                .is_some_and(|window| window.handle == *handle)
        })
    }
}

impl Desktop {
    pub(crate) fn sync_taskbars(&mut self) {
        self.taskbars.bindings.retain(|binding| {
            binding.manager.as_ref().is_some_and(Resource::is_alive)
                || binding
                    .windows
                    .values()
                    .any(|window| window.handle.is_alive())
        });
        if self.taskbars.bindings.is_empty() {
            return;
        }

        let active = self
            .seat
            .get_keyboard()
            .and_then(|keyboard| keyboard.current_focus());
        for entry in self.windows.iter().filter(|entry| entry.mapped) {
            let output = self
                .space
                .outputs()
                .find(|output| entry.output_name.as_deref() == Some(output.name().as_str()));
            let (app_id, title) = window_identifiers(&entry.window);
            let app_id = protocol_label(app_id.as_deref());
            let title = protocol_label(title.as_deref());
            let state = WindowState {
                presentation: entry.presentation,
                minimized: entry.minimized(),
                active: active.is_some() && active == KeyboardFocus::from_window(&entry.window),
            };

            for binding in &mut self.taskbars.bindings {
                let published = match binding.windows.entry(entry.id) {
                    Entry::Occupied(window) => window.into_mut(),
                    Entry::Vacant(window) => {
                        let Some(manager) = binding.manager.as_ref().filter(|m| m.is_alive())
                        else {
                            continue;
                        };
                        let Ok(handle) = binding.client.create_resource::<Handle, _, Self>(
                            &self.display,
                            manager.version(),
                            entry.id,
                        ) else {
                            continue;
                        };
                        manager.toplevel(&handle);
                        window.insert(PublishedWindow::new(handle))
                    }
                };
                if published.handle.is_alive() {
                    let outputs = output
                        .into_iter()
                        .flat_map(|output| output.client_outputs(&binding.client))
                        .collect();
                    published.update(app_id, title, outputs, state);
                }
            }
        }
    }

    fn present_taskbar_window(
        &mut self,
        index: usize,
        presentation: Presentation,
        enabled: bool,
        output: Option<Output>,
    ) {
        let window = &self.windows[index].window;
        if let Some(surface) = window.toplevel().cloned() {
            self.request_presentation(&surface, presentation, enabled, output);
        }
        #[cfg(feature = "xwayland")]
        if let Some(surface) = self.windows[index].window.x11_surface().cloned() {
            self.present_x11_surface(&surface, presentation, enabled);
        }
    }
}

impl GlobalDispatch<Manager, ()> for Desktop {
    fn bind(
        state: &mut Self,
        _: &DisplayHandle,
        client: &Client,
        resource: New<Manager>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let manager = data_init.init(resource, ());
        state.taskbars.bindings.push(Binding {
            client: client.clone(),
            manager: Some(manager),
            windows: HashMap::new(),
        });
        state.sync_taskbars();
    }
}

impl Dispatch<Manager, ()> for Desktop {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &Manager,
        request: manager::Request,
        _: &(),
        display: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if matches!(request, manager::Request::Stop) {
            if let Some(binding) = state
                .taskbars
                .bindings
                .iter_mut()
                .find(|binding| binding.manager.as_ref() == Some(resource))
            {
                binding.manager = None;
            }
            resource.finished();
            let _ = display
                .backend_handle()
                .destroy_object::<Self>(&resource.id());
        }
    }
}

impl Dispatch<Handle, u64> for Desktop {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &Handle,
        request: handle::Request,
        id: &u64,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if !state.taskbars.owns_handle(*id, resource) {
            return;
        }
        let Some(index) = state
            .windows
            .iter()
            .position(|entry| entry.mapped && entry.id == *id)
        else {
            return;
        };
        match request {
            handle::Request::Activate { seat } if state.seat.owns(&seat) => {
                state.unminimize(index);
                state.focus_by_id(*id);
            }
            handle::Request::SetMinimized => state.minimize(index),
            handle::Request::UnsetMinimized => state.unminimize(index),
            handle::Request::SetMaximized | handle::Request::UnsetMaximized => state
                .present_taskbar_window(
                    index,
                    Presentation::Maximized,
                    matches!(request, handle::Request::SetMaximized),
                    None,
                ),
            handle::Request::SetFullscreen { output } => state.present_taskbar_window(
                index,
                Presentation::Fullscreen,
                true,
                output.as_ref().and_then(Output::from_resource),
            ),
            handle::Request::UnsetFullscreen => {
                state.present_taskbar_window(index, Presentation::Fullscreen, false, None);
            }
            handle::Request::Close => state.close_window(index),
            handle::Request::SetRectangle { width, height, .. } if width < 0 || height < 0 => {
                resource.post_error(
                    handle::Error::InvalidRectangle,
                    "negative toplevel rectangle size",
                );
            }
            _ => {}
        }
    }
}
