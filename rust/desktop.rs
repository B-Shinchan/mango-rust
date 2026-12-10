use std::collections::HashSet;

use smithay::{
    desktop::{PopupManager, Space, Window, WindowSurfaceType},
    input::{Seat, SeatState, keyboard::Keycode},
    reexports::{
        wayland_protocols::xdg::shell::server::xdg_toplevel,
        wayland_server::{DisplayHandle, protocol::wl_surface::WlSurface},
    },
    utils::{Logical, Point, SERIAL_COUNTER},
    wayland::{
        compositor::CompositorState,
        output::OutputManagerState,
        selection::data_device::DataDeviceState,
        shell::xdg::{ToplevelSurface, WmCapabilitySet, XdgShellState},
        shm::ShmState,
    },
};

use crate::layout::{Layout, TAG_COUNT};

struct ClientWindow {
    window: Window,
    tag: usize,
    mapped: bool,
}

pub(crate) struct Desktop {
    pub(crate) display: DisplayHandle,
    pub(crate) space: Space<Window>,
    pub(crate) seat: Seat<Self>,
    pub(crate) seat_state: SeatState<Self>,
    pub(crate) compositor: CompositorState,
    pub(crate) xdg_shell: XdgShellState,
    pub(crate) shm: ShmState,
    pub(crate) _output_manager: OutputManagerState,
    pub(crate) data_device: DataDeviceState,
    pub(crate) popups: PopupManager,
    pub(crate) shortcuts: HashSet<Keycode>,
    windows: Vec<ClientWindow>,
    layouts: [Layout; TAG_COUNT],
    focus_by_tag: [Option<Window>; TAG_COUNT],
    tag: usize,
}

impl Desktop {
    pub(crate) fn new(display: DisplayHandle) -> Result<Self, Box<dyn std::error::Error>> {
        let mut seat_state = SeatState::new();
        let mut seat = seat_state.new_wl_seat(&display, "mango-rust");
        seat.add_keyboard(Default::default(), 250, 25)?;
        seat.add_pointer();

        Ok(Self {
            space: Space::default(),
            compositor: CompositorState::new::<Self>(&display),
            xdg_shell: XdgShellState::new_with_capabilities::<Self>(
                &display,
                WmCapabilitySet::default(),
            ),
            shm: ShmState::new::<Self>(&display, Vec::new()),
            _output_manager: OutputManagerState::new_with_xdg_output::<Self>(&display),
            data_device: DataDeviceState::new::<Self>(&display),
            popups: PopupManager::default(),
            display,
            seat,
            seat_state,
            shortcuts: HashSet::new(),
            windows: Vec::new(),
            layouts: [Layout::default(); TAG_COUNT],
            focus_by_tag: std::array::from_fn(|_| None),
            tag: 0,
        })
    }

    pub(crate) fn add_window(&mut self, surface: ToplevelSurface) {
        self.windows.push(ClientWindow {
            window: Window::new_wayland_window(surface),
            tag: self.tag,
            mapped: false,
        });
    }

    pub(crate) fn update_window(&mut self, root: &WlSurface, root_commit: bool, buffered: bool) {
        let Some(entry) = self.windows.iter_mut().find(|entry| {
            entry
                .window
                .toplevel()
                .is_some_and(|w| w.wl_surface() == root)
        }) else {
            return;
        };

        entry.window.on_commit();
        if !root_commit {
            return;
        }
        let Some(toplevel) = entry.window.toplevel() else {
            return;
        };
        if entry.mapped && !buffered {
            entry.mapped = false;
            toplevel.reset_initial_configure_sent();
            self.space.unmap_elem(&entry.window);
            self.relayout();
        } else if !toplevel.is_initial_configure_sent() {
            toplevel.send_configure();
        } else if !entry.mapped && buffered {
            entry.mapped = true;
            if entry.tag == self.tag {
                self.focus_by_tag[self.tag] = Some(entry.window.clone());
                self.relayout();
            }
        }
    }

    pub(crate) fn remove_window(&mut self, surface: &WlSurface) {
        let Some(index) = self.windows.iter().position(|entry| {
            entry
                .window
                .toplevel()
                .is_some_and(|w| w.wl_surface() == surface)
        }) else {
            return;
        };
        let entry = self.windows.remove(index);
        self.space.unmap_elem(&entry.window);
        if self.focus_by_tag[entry.tag].as_ref() == Some(&entry.window) {
            self.focus_by_tag[entry.tag] = None;
        }
        self.relayout();
    }

    fn visible(&self) -> impl Iterator<Item = &Window> {
        self.windows
            .iter()
            .filter(|entry| entry.mapped && entry.tag == self.tag)
            .map(|entry| &entry.window)
    }

    pub(crate) fn relayout(&mut self) {
        let Some(bounds) = self
            .space
            .outputs()
            .next()
            .and_then(|output| self.space.output_geometry(output))
        else {
            return;
        };
        let visible: Vec<_> = self.visible().cloned().collect();
        let hidden: Vec<_> = self
            .windows
            .iter()
            .filter(|entry| entry.tag != self.tag)
            .map(|entry| entry.window.clone())
            .collect();
        for window in hidden {
            if self.space.element_location(&window).is_some() {
                window.set_activated(false);
                if let Some(toplevel) = window.toplevel() {
                    toplevel.send_pending_configure();
                }
                self.space.unmap_elem(&window);
            }
        }
        let layout = self.layouts[self.tag];
        for (window, tile) in visible
            .iter()
            .zip(layout.arrange(bounds.size, visible.len()))
        {
            if let Some(toplevel) = window.toplevel() {
                toplevel.with_pending_state(|state| {
                    state.size = Some(tile.size);
                    state.states.set(xdg_toplevel::State::TiledLeft);
                    state.states.set(xdg_toplevel::State::TiledRight);
                    state.states.set(xdg_toplevel::State::TiledTop);
                    state.states.set(xdg_toplevel::State::TiledBottom);
                });
            }
            self.space
                .map_element(window.clone(), tile.loc + bounds.loc, false);
        }

        let focus = self.focus_by_tag[self.tag]
            .as_ref()
            .filter(|window| visible.contains(window))
            .cloned()
            .or_else(|| visible.last().cloned());
        self.focus(focus);
    }

    pub(crate) fn focus(&mut self, focus: Option<Window>) {
        if let Some(window) = &focus {
            self.space.raise_element(window, false);
        }
        for window in self.space.elements() {
            window.set_activated(focus.as_ref() == Some(window));
            if let Some(toplevel) = window.toplevel() {
                toplevel.send_pending_configure();
            }
        }
        if let Some(keyboard) = self.seat.get_keyboard() {
            let surface = focus
                .as_ref()
                .and_then(Window::toplevel)
                .map(|toplevel| toplevel.wl_surface().clone());
            keyboard.set_focus(self, surface, SERIAL_COUNTER.next_serial());
        }
        self.focus_by_tag[self.tag] = focus;
    }

    pub(crate) fn cycle_focus(&mut self) {
        let windows: Vec<_> = self.visible().cloned().collect();
        let current = self.focus_by_tag[self.tag]
            .as_ref()
            .and_then(|focus| windows.iter().position(|window| window == focus));
        if let Some(first) = windows.first() {
            let next = current
                .and_then(|index| windows.get(index + 1))
                .unwrap_or(first);
            self.focus(Some(next.clone()));
        }
    }

    pub(crate) fn close_focused(&self) {
        if let Some(toplevel) = self.focus_by_tag[self.tag]
            .as_ref()
            .and_then(Window::toplevel)
        {
            toplevel.send_close();
        }
    }

    pub(crate) fn show_tag(&mut self, tag: usize) {
        if self.tag != tag {
            self.tag = tag;
            self.relayout();
        }
    }

    pub(crate) fn move_focused_to_tag(&mut self, tag: usize) {
        if self.tag == tag {
            return;
        }
        let Some(window) = self.focus_by_tag[self.tag].take() else {
            return;
        };
        if let Some(entry) = self.windows.iter_mut().find(|entry| entry.window == window) {
            entry.tag = tag;
            self.focus_by_tag[tag] = Some(window);
            self.relayout();
        }
    }

    pub(crate) fn set_layout(&mut self, layout: Layout) {
        self.layouts[self.tag] = layout;
        self.relayout();
    }

    pub(crate) fn surface_under(
        &self,
        point: Point<f64, Logical>,
    ) -> Option<(WlSurface, Point<f64, Logical>)> {
        let (window, location) = self.space.element_under(point)?;
        window
            .surface_under(point - location.to_f64(), WindowSurfaceType::ALL)
            .map(|(surface, offset)| (surface, (offset + location).to_f64()))
    }
}
