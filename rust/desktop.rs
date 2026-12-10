use std::collections::HashSet;

use smithay::{
    backend::allocator::dmabuf::Dmabuf,
    desktop::{PopupManager, Space, Window, WindowSurfaceType},
    input::{Seat, SeatState, keyboard::Keycode, pointer::CursorImageStatus},
    output::Output,
    reexports::{
        wayland_protocols::xdg::shell::server::xdg_toplevel,
        wayland_server::{DisplayHandle, protocol::wl_surface::WlSurface},
    },
    utils::{Logical, Point, Rectangle, SERIAL_COUNTER},
    wayland::{
        compositor::CompositorState,
        dmabuf::{DmabufFeedback, DmabufGlobal, DmabufState},
        output::OutputManagerState,
        selection::data_device::DataDeviceState,
        shell::xdg::{ToplevelSurface, WmCapabilitySet, XdgShellState},
        shm::ShmState,
    },
};

use crate::{
    config::{MangoConfig, MonitorMatch},
    layout::Layout,
    tags::{TAG_COUNT, TagSet},
};

pub(crate) type DmabufValidator = Box<dyn FnMut(&Dmabuf) -> bool>;

pub(crate) struct ClientWindow {
    pub(crate) id: u64,
    pub(crate) window: Window,
    pub(crate) tags: TagSet,
    pub(crate) geometry: Rectangle<i32, Logical>,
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
    pub(crate) dmabuf_state: DmabufState,
    pub(crate) dmabuf_global: Option<DmabufGlobal>,
    pub(crate) dmabuf_validator: Option<DmabufValidator>,
    pub(crate) popups: PopupManager,
    pub(crate) cursor_status: CursorImageStatus,
    pub(crate) pending_vt: Option<i32>,
    pub(crate) shortcuts: HashSet<Keycode>,
    pub(crate) config: MangoConfig,
    windows: Vec<ClientWindow>,
    next_window_id: u64,
    layouts: [Layout; TAG_COUNT],
    master_counts: [usize; TAG_COUNT],
    master_factors: [f32; TAG_COUNT],
    focus_by_tag: [Option<Window>; TAG_COUNT],
    view: TagSet,
}

impl Desktop {
    #[allow(dead_code)]
    pub(crate) fn new(display: DisplayHandle) -> Result<Self, Box<dyn std::error::Error>> {
        Self::new_with_config(display, MangoConfig::default())
    }

    pub(crate) fn new_with_config(
        display: DisplayHandle,
        config: MangoConfig,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let mut seat_state = SeatState::new();
        let mut seat = seat_state.new_wl_seat(&display, "mango-rust");
        seat.add_keyboard(Default::default(), 250, 25)?;
        seat.add_pointer();

        let layouts =
            std::array::from_fn(|index| config.resolve_tag_settings(index + 1, None).layout);
        let master_counts =
            std::array::from_fn(|index| config.resolve_tag_settings(index + 1, None).master_count);
        let master_factors =
            std::array::from_fn(|index| config.resolve_tag_settings(index + 1, None).master_factor);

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
            dmabuf_state: DmabufState::new(),
            dmabuf_global: None,
            dmabuf_validator: None,
            popups: PopupManager::default(),
            cursor_status: CursorImageStatus::default_named(),
            pending_vt: None,
            display,
            seat,
            seat_state,
            shortcuts: HashSet::new(),
            config,
            windows: Vec::new(),
            next_window_id: 1,
            layouts,
            master_counts,
            master_factors,
            focus_by_tag: std::array::from_fn(|_| None),
            view: TagSet::FIRST,
        })
    }

    pub(crate) fn apply_tag_rules_for_output(&mut self, output: &Output) {
        let props = output.physical_properties();
        let name = output.name();
        let mon = MonitorMatch {
            name: &name,
            make: (!props.make.is_empty()).then_some(props.make.as_str()),
            model: (!props.model.is_empty()).then_some(props.model.as_str()),
            serial: None,
        };
        for index in 0..TAG_COUNT {
            let resolved = self.config.resolve_tag_settings(index + 1, Some(mon));
            self.layouts[index] = resolved.layout;
            self.master_counts[index] = resolved.master_count;
            self.master_factors[index] = resolved.master_factor;
        }
        self.relayout();
    }

    pub(crate) fn init_dmabuf(&mut self, feedback: &DmabufFeedback, validator: DmabufValidator) {
        if let Some(old) = self.dmabuf_global.take() {
            self.dmabuf_state
                .disable_global::<Self>(&self.display, &old);
        }
        self.dmabuf_validator = Some(validator);
        self.dmabuf_global = Some(
            self.dmabuf_state
                .create_global_with_default_feedback::<Self>(&self.display, feedback),
        );
    }

    pub(crate) fn take_pending_vt(&mut self) -> Option<i32> {
        self.pending_vt.take()
    }

    pub(crate) fn pointer_location(&self) -> Point<f64, Logical> {
        self.seat
            .get_pointer()
            .map(|pointer| pointer.current_location())
            .unwrap_or_default()
    }

    pub(crate) fn add_window(&mut self, surface: ToplevelSurface) {
        self.windows.push(ClientWindow {
            id: self.next_window_id,
            window: Window::new_wayland_window(surface),
            tags: self.view,
            geometry: Rectangle::default(),
            mapped: false,
        });
        self.next_window_id += 1;
    }

    pub(crate) fn update_window(&mut self, root: &WlSurface, root_commit: bool, buffered: bool) {
        let Some(index) = self.windows.iter().position(|entry| {
            entry
                .window
                .toplevel()
                .is_some_and(|w| w.wl_surface() == root)
        }) else {
            return;
        };

        let entry = &mut self.windows[index];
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
            let window = entry.window.clone();
            self.space.unmap_elem(&window);
            self.forget_focus(&window);
            self.relayout();
        } else if !toplevel.is_initial_configure_sent() {
            toplevel.send_configure();
        } else if !entry.mapped && buffered {
            let mut entry = self.windows.remove(index);
            entry.mapped = true;
            entry.tags = self.view;
            self.focus_by_tag[self.view.first()] = Some(entry.window.clone());
            self.windows.insert(0, entry);
            self.relayout();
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
        self.forget_focus(&entry.window);
        self.relayout();
    }

    fn forget_focus(&mut self, window: &Window) {
        for focus in &mut self.focus_by_tag {
            if focus.as_ref() == Some(window) {
                *focus = None;
            }
        }
    }

    fn visible(&self) -> impl Iterator<Item = &Window> {
        self.windows
            .iter()
            .filter(|entry| entry.mapped && self.view.intersects(entry.tags))
            .map(|entry| &entry.window)
    }

    pub(crate) fn mapped_windows(&self) -> impl Iterator<Item = &ClientWindow> {
        self.windows.iter().filter(|entry| entry.mapped)
    }

    pub(crate) fn focused(&self) -> Option<&Window> {
        self.focus_by_tag[self.view.first()].as_ref()
    }

    pub(crate) fn view(&self) -> TagSet {
        self.view
    }

    pub(crate) fn layout(&self, index: usize) -> Layout {
        self.layouts[index]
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
            .filter(|entry| !self.view.intersects(entry.tags))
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
        let tag_index = self.view.first();
        let layout = self.layouts[tag_index];
        let mut layout_config = self.config.layout;
        layout_config.default_master_count = self.master_counts[tag_index];
        layout_config.default_master_factor = self.master_factors[tag_index];
        for (entry, tile) in self
            .windows
            .iter_mut()
            .filter(|entry| entry.mapped && self.view.intersects(entry.tags))
            .zip(layout.arrange_with_config(bounds.size, visible.len(), &layout_config))
        {
            if let Some(toplevel) = entry.window.toplevel() {
                toplevel.with_pending_state(|state| {
                    state.size = Some(tile.size);
                    state.states.set(xdg_toplevel::State::TiledLeft);
                    state.states.set(xdg_toplevel::State::TiledRight);
                    state.states.set(xdg_toplevel::State::TiledTop);
                    state.states.set(xdg_toplevel::State::TiledBottom);
                });
            }
            entry.geometry = Rectangle::new(tile.loc + bounds.loc, tile.size);
            self.space
                .map_element(entry.window.clone(), entry.geometry.loc, false);
        }

        let focus = self.focus_by_tag[self.view.first()]
            .as_ref()
            .filter(|window| visible.contains(window))
            .cloned()
            .or_else(|| visible.first().cloned());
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
        self.focus_by_tag[self.view.first()] = focus;
    }

    pub(crate) fn cycle_focus(&mut self, backwards: bool) {
        let windows: Vec<_> = self.visible().cloned().collect();
        let current = self.focus_by_tag[self.view.first()]
            .as_ref()
            .and_then(|focus| windows.iter().position(|window| window == focus));
        let next = if backwards {
            current
                .and_then(|index| index.checked_sub(1))
                .and_then(|index| windows.get(index))
                .or_else(|| windows.last())
        } else {
            current
                .and_then(|index| windows.get(index + 1))
                .or_else(|| windows.first())
        };
        if let Some(next) = next {
            self.focus(Some(next.clone()));
        }
    }

    pub(crate) fn close_focused(&self) {
        if let Some(toplevel) = self.focus_by_tag[self.view.first()]
            .as_ref()
            .and_then(Window::toplevel)
        {
            toplevel.send_close();
        }
    }

    pub(crate) fn set_view(&mut self, tags: TagSet) {
        if self.view != tags {
            self.view = tags;
            self.relayout();
        }
    }

    pub(crate) fn toggle_view(&mut self, tag: TagSet) {
        self.set_view(self.view.toggle(tag));
    }

    pub(crate) fn retag_focused(&mut self, tag: TagSet, toggle: bool) {
        let Some(window) = self.focus_by_tag[self.view.first()].clone() else {
            return;
        };
        if let Some(entry) = self.windows.iter_mut().find(|entry| entry.window == window) {
            entry.tags = if toggle { entry.tags.toggle(tag) } else { tag };
            if !toggle {
                self.view = tag;
                self.focus_by_tag[tag.first()] = Some(window);
            }
            self.relayout();
        }
    }

    pub(crate) fn set_layout(&mut self, layout: Layout) {
        self.layouts[self.view.first()] = layout;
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
