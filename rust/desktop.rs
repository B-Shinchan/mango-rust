use std::collections::{BTreeMap, HashSet};

use smithay::{
    backend::{
        allocator::dmabuf::Dmabuf,
        renderer::{
            ImportAll, Renderer, Texture,
            element::{AsRenderElements, surface::WaylandSurfaceRenderElement},
        },
    },
    desktop::{PopupManager, Space, Window, WindowSurfaceType},
    input::{Seat, SeatState, keyboard::Keycode, pointer::CursorImageStatus},
    output::Output,
    reexports::{
        wayland_protocols::xdg::shell::server::xdg_toplevel,
        wayland_server::{
            DisplayHandle, Resource,
            protocol::{wl_seat::WlSeat, wl_surface::WlSurface},
        },
    },
    utils::{Logical, Point, Rectangle, SERIAL_COUNTER, Serial},
    wayland::{
        compositor::{CompositorState, get_parent},
        dmabuf::{DmabufFeedback, DmabufGlobal, DmabufState},
        output::OutputManagerState,
        relative_pointer::RelativePointerManagerState,
        selection::data_device::DataDeviceState,
        shell::xdg::{ToplevelSurface, XdgShellState},
        shm::ShmState,
        viewporter::ViewporterState,
    },
};

use crate::{
    common::types::Direction,
    config::{LayoutConfig, MangoConfig, MonitorMatch},
    layer_shell::{LayerPass, LayerShell},
    layout::{
        Layout, compute_effective_area,
        dwindle::{DwindleTree, SplitDirectionMode},
        scroll::{ScrollOrientation, ScrollerState, StackDirection, TagScrollerDefaults},
    },
    output_navigation::{MonitorTarget, direction_rank, opposite},
    tags::{TAG_COUNT, TagSet},
    window_state::{
        AxisChange, DragOperation, Presentation, Scratchpad, WindowDrag,
        constrain_floating_location, requested_size,
    },
};

fn scroller_orientation(layout: Layout) -> Option<ScrollOrientation> {
    match layout {
        Layout::Scroller => Some(ScrollOrientation::Horizontal),
        Layout::VerticalScroller => Some(ScrollOrientation::Vertical),
        _ => None,
    }
}

pub(crate) type DmabufValidator = Box<dyn FnMut(&Dmabuf) -> bool>;

#[derive(Clone, Debug)]
pub(crate) struct OutputState {
    pub(crate) view: TagSet,
    pub(crate) layouts: [Layout; TAG_COUNT],
    pub(crate) master_counts: [usize; TAG_COUNT],
    pub(crate) master_factors: [f32; TAG_COUNT],
    pub(crate) scroller_defaults: [TagScrollerDefaults; TAG_COUNT],
    pub(crate) focus_by_tag: [Option<Window>; TAG_COUNT],
    pub(crate) prev_focus_by_tag: [Option<Window>; TAG_COUNT],
    pub(crate) dwindle_trees: [Option<DwindleTree>; TAG_COUNT],
    pub(crate) scroller_states: [Option<ScrollerState>; TAG_COUNT],
}

impl OutputState {
    fn from_config(config: &MangoConfig, monitor: Option<MonitorMatch<'_>>) -> Self {
        Self {
            view: TagSet::FIRST,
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
}

/// Per-output tag, layout, master, and focus state isolated across outputs.
pub(crate) struct OutputRegistry {
    outputs: BTreeMap<String, OutputState>,
    default_state: OutputState,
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
        let props = output.physical_properties();
        let name = output.name();
        let mon = MonitorMatch {
            name: &name,
            make: (!props.make.is_empty()).then_some(props.make.as_str()),
            model: (!props.model.is_empty()).then_some(props.model.as_str()),
            serial: None,
        };
        let state = OutputState::from_config(config, Some(mon));
        self.outputs.entry(name.clone()).or_insert(state);
        if self.active_output.is_none() {
            self.active_output = Some(name);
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

    pub(crate) fn set_view(&mut self, output_name: Option<&str>, tags: TagSet) -> bool {
        let state = self.state_for_mut(output_name);
        if state.view == tags {
            return false;
        }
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
        for idx in 0..TAG_COUNT {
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

    pub(crate) fn view_for(&self, output_name: &str) -> TagSet {
        self.state_for(Some(output_name)).view
    }

    #[cfg(test)]
    pub(crate) fn master_settings_for(&self, output_name: &str, index: usize) -> (usize, f32) {
        let state = self.state_for(Some(output_name));
        (state.master_counts[index], state.master_factors[index])
    }
}

pub(crate) struct ClientWindow {
    pub(crate) id: u64,
    pub(crate) window: Window,
    pub(crate) tags: TagSet,
    pub(crate) output_name: Option<String>,
    pub(crate) geometry: Rectangle<i32, Logical>,
    pub(crate) presentation: Presentation,
    pub(crate) floating: bool,
    pub(crate) scratchpad: Option<Scratchpad>,
    float_geometry: Option<Rectangle<i32, Logical>>,
    tiled_geometry: Rectangle<i32, Logical>,
    mapped: bool,
}

impl ClientWindow {
    pub(crate) fn minimized(&self) -> bool {
        matches!(self.scratchpad, Some(Scratchpad::Hidden { .. }))
    }
}

pub(crate) struct Desktop {
    pub(crate) display: DisplayHandle,
    pub(crate) space: Space<Window>,
    pub(crate) seat: Seat<Self>,
    pub(crate) seat_state: SeatState<Self>,
    pub(crate) compositor: CompositorState,
    pub(crate) xdg_shell: XdgShellState,
    pub(crate) layers: LayerShell,
    pub(crate) shm: ShmState,
    pub(crate) _output_manager: OutputManagerState,
    _viewporter: ViewporterState,
    _relative_pointer: RelativePointerManagerState,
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
    output_states: OutputRegistry,
    drag: Option<WindowDrag>,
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

        let output_states = OutputRegistry::new(&config);

        Ok(Self {
            space: Space::default(),
            compositor: CompositorState::new::<Self>(&display),
            xdg_shell: XdgShellState::new_with_capabilities::<Self>(
                &display,
                [
                    xdg_toplevel::WmCapabilities::Fullscreen,
                    xdg_toplevel::WmCapabilities::Maximize,
                    xdg_toplevel::WmCapabilities::Minimize,
                ],
            ),
            layers: LayerShell::new(&display),
            shm: ShmState::new::<Self>(&display, Vec::new()),
            _output_manager: OutputManagerState::new_with_xdg_output::<Self>(&display),
            _viewporter: ViewporterState::new::<Self>(&display),
            _relative_pointer: RelativePointerManagerState::new::<Self>(&display),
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
            output_states,
            drag: None,
        })
    }

    /// Registers a newly mapped output with isolated per-output tag/layout/master state.
    pub(crate) fn apply_tag_rules_for_output(&mut self, output: &Output) {
        self.output_states.register_output(&self.config, output);
        self.relayout();
    }

    /// Removes per-output state cleanly when an output disconnects and migrates orphaned clients.
    pub(crate) fn remove_output(&mut self, output: &Output) {
        self.layers.remove_output(output);
        let removed_name = output.name();
        let space_fallback = self
            .space
            .outputs()
            .find(|other| other.name() != removed_name)
            .map(Output::name);
        let fallback = self
            .output_states
            .remove_output(&removed_name, space_fallback);
        for entry in &mut self.windows {
            if entry.output_name.as_deref() == Some(removed_name.as_str()) {
                entry.output_name = fallback.clone();
            }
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
        let view = self.view();
        let output_name = self.active_output_name();
        self.windows.push(ClientWindow {
            id: self.next_window_id,
            window: Window::new_wayland_window(surface),
            tags: view,
            output_name,
            geometry: Rectangle::default(),
            tiled_geometry: Rectangle::default(),
            presentation: Presentation::Tiled,
            floating: false,
            scratchpad: None,
            float_geometry: None,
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
            entry.presentation = Presentation::Tiled;
            entry.tiled_geometry = Rectangle::default();
            entry.floating = false;
            entry.scratchpad = None;
            entry.float_geometry = None;
            toplevel.with_pending_state(|pending| {
                Presentation::Tiled.apply(pending, false);
                pending.states.unset(xdg_toplevel::State::Resizing);
                pending.states.unset(xdg_toplevel::State::Suspended);
                pending.size = None;
            });
            toplevel.reset_initial_configure_sent();
            let window = entry.window.clone();
            let client_id = entry.id;
            if self.drag.is_some_and(|drag| drag.id == client_id) {
                self.drag = None;
            }
            self.space.unmap_elem(&window);
            self.output_states.forget_focus(&window);
            self.output_states
                .remove_client_layout_states(client_id, &self.config.layout);
            self.relayout();
        } else if !toplevel.is_initial_configure_sent() {
            toplevel.send_configure();
        } else if !entry.mapped && buffered {
            let owner = if entry.presentation == Presentation::Fullscreen {
                entry.output_name.clone()
            } else {
                self.active_output_name()
            };
            let view = self.state_for_name(owner.as_deref()).view;
            let mut entry = self.windows.remove(index);
            entry.mapped = true;
            entry.output_name.clone_from(&owner);
            entry.tags = view;
            let window = entry.window.clone();
            self.windows.insert(0, entry);
            self.output_states
                .state_for_mut(owner.as_deref())
                .set_focus(view.first(), Some(window));
            self.relayout();
        } else if entry.presentation == Presentation::Fullscreen {
            let location = fullscreen_location(&entry.window, entry.geometry);
            self.space
                .map_element(entry.window.clone(), location, false);
        }
    }

    pub(crate) fn request_presentation(
        &mut self,
        surface: &ToplevelSurface,
        requested: Presentation,
        enabled: bool,
        preferred_output: Option<Output>,
    ) {
        let Some(index) = self
            .windows
            .iter()
            .position(|entry| entry.window.toplevel() == Some(surface) && !entry.minimized())
        else {
            return;
        };
        let old = self.windows[index].presentation;
        if enabled
            && self
                .drag
                .is_some_and(|drag| drag.id == self.windows[index].id)
        {
            self.finish_drag(None);
        }
        let presentation = if enabled {
            requested
        } else if old == requested {
            Presentation::Tiled
        } else {
            old
        };
        let output = preferred_output
            .filter(|output| self.space.output_geometry(output).is_some())
            .or_else(|| {
                let current = self.windows[index].output_name.as_deref();
                self.space
                    .outputs()
                    .find(|output| Some(output.name().as_str()) == current)
                    .cloned()
            })
            .or_else(|| self.space.outputs().next().cloned());

        if let Some(output) = &output {
            let name = output.name();
            if self.windows[index].output_name.as_ref() != Some(&name) {
                let destination_tags = self.view_for(&name);
                let entry = &mut self.windows[index];
                self.output_states.forget_focus(&entry.window);
                self.output_states
                    .remove_client_layout_states(entry.id, &self.config.layout);
                entry.output_name = Some(name);
                entry.tags = destination_tags;
                entry.tiled_geometry = Rectangle::default();
            }
        }
        self.windows[index].presentation = presentation;
        if enabled {
            self.windows[index].scratchpad = None;
        }
        if enabled
            && self.windows[index].mapped
            && let Some(output) = &output
        {
            let name = output.name();
            let state = self.output_states.state_for_mut(Some(&name));
            if state.view.intersects(self.windows[index].tags) {
                state.set_focus(state.view.first(), Some(self.windows[index].window.clone()));
            }
        }
        surface.with_pending_state(|pending| {
            presentation.apply(pending, self.windows[index].floating);
            if presentation == Presentation::Fullscreen {
                pending.fullscreen_output = output
                    .as_ref()
                    .zip(surface.wl_surface().client())
                    .and_then(|(output, client)| output.client_outputs(&client).next());
            }
            if let Some(output) = &output
                && let Some(full) = self.space.output_geometry(output)
            {
                let work_area = self.layers.arrange(output, full);
                let layout = self.layout_for(&output.name(), self.view_for(&output.name()).first());
                pending.size = presentation
                    .geometry(full, work_area, layout, &self.config.layout)
                    .map(|geometry| geometry.size);
            }
        });
        let already_configured = surface.is_initial_configure_sent();
        let pending_changed = surface.has_pending_changes();
        self.relayout();
        if already_configured && (!pending_changed || surface.has_pending_changes()) {
            surface.send_configure();
        }
    }

    pub(crate) fn toggle_presentation(&mut self, requested: Presentation) {
        let Some(surface) = self.focused().and_then(Window::toplevel).cloned() else {
            return;
        };
        let enabled = self
            .windows
            .iter()
            .find(|entry| entry.window.toplevel() == Some(&surface))
            .is_some_and(|entry| entry.presentation != requested);
        self.request_presentation(&surface, requested, enabled, None);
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
        if self.drag.is_some_and(|drag| drag.id == entry.id) {
            self.drag = None;
        }
        self.space.unmap_elem(&entry.window);
        self.output_states.forget_focus(&entry.window);
        self.output_states
            .remove_client_layout_states(entry.id, &self.config.layout);
        self.relayout();
    }

    fn focused_window_index(&self) -> Option<usize> {
        let focused = self.focused()?;
        self.windows
            .iter()
            .position(|entry| &entry.window == focused)
    }

    pub(crate) fn toggle_floating(&mut self) {
        if self.drag.is_some() {
            return;
        }
        let Some(index) = self.focused_window_index() else {
            return;
        };
        if self.windows[index].floating && self.windows[index].presentation == Presentation::Tiled {
            self.windows[index].floating = false;
            self.windows[index].scratchpad = None;
        } else if !self.make_floating(index, true) {
            return;
        }
        self.relayout();
    }

    fn make_floating(&mut self, index: usize, center: bool) -> bool {
        let entry = &self.windows[index];
        let Some(output) = self
            .space
            .outputs()
            .find(|output| entry.output_name.as_deref() == Some(output.name().as_str()))
            .cloned()
        else {
            return false;
        };
        let Some(bounds) = self.space.output_geometry(&output) else {
            return false;
        };
        let work = self.layers.arrange(&output, bounds);
        let entry = &mut self.windows[index];
        let previous = entry.float_geometry;
        let fallback = if entry.tiled_geometry.size.w > 0 {
            entry.tiled_geometry
        } else {
            entry.geometry
        };
        let mut geometry = previous.unwrap_or(fallback);
        let mut recenter = center && previous.is_none();
        if center {
            let limit_w = work
                .size
                .w
                .saturating_sub(self.config.layout.gap_outer_horizontal)
                .max(1);
            let limit_h = work
                .size
                .h
                .saturating_sub(self.config.layout.gap_outer_vertical)
                .max(1);
            if geometry.size.w >= limit_w {
                geometry.size.w = (work.size.w.saturating_mul(9) / 10).max(1);
                recenter = true;
            }
            if geometry.size.h >= limit_h {
                geometry.size.h = (work.size.h.saturating_mul(9) / 10).max(1);
                recenter = true;
            }
        }
        if let Some(toplevel) = entry.window.toplevel() {
            geometry.size = requested_size(toplevel, geometry.size);
        }
        if recenter {
            geometry.loc = work.loc
                + Point::from((
                    (work.size.w.saturating_sub(geometry.size.w)) / 2,
                    (work.size.h.saturating_sub(geometry.size.h)) / 2,
                ));
        }
        entry.floating = true;
        entry.presentation = Presentation::Tiled;
        entry.float_geometry = Some(constrain_floating_location(geometry, work));
        true
    }

    pub(crate) fn move_focused(&mut self, x: AxisChange, y: AxisChange) {
        let Some(index) = self.focused_window_index() else {
            return;
        };
        if self.windows[index].presentation == Presentation::Fullscreen {
            return;
        }
        if (!self.windows[index].floating
            || self.windows[index].presentation != Presentation::Tiled)
            && !self.make_floating(index, true)
        {
            return;
        }
        if let Some(geometry) = &mut self.windows[index].float_geometry {
            geometry.loc = (x.apply(geometry.loc.x), y.apply(geometry.loc.y)).into();
            self.relayout();
        }
    }

    pub(crate) fn resize_focused(&mut self, width: AxisChange, height: AxisChange) {
        let Some(index) = self.focused_window_index() else {
            return;
        };
        let entry = &mut self.windows[index];
        if entry.presentation != Presentation::Tiled {
            return;
        }
        if entry.floating
            && let Some(geometry) = &mut entry.float_geometry
            && let Some(toplevel) = entry.window.toplevel()
        {
            geometry.size = requested_size(
                toplevel,
                (width.apply(geometry.size.w), height.apply(geometry.size.h)).into(),
            );
            self.relayout();
        } else {
            self.resize_focused_step(width.delta(), height.delta());
        }
    }

    pub(crate) fn start_window_drag(
        &mut self,
        surface: &ToplevelSurface,
        seat: &WlSeat,
        serial: Serial,
        operation: DragOperation,
    ) {
        if self.drag.is_some() || Seat::<Self>::from_resource(seat).as_ref() != Some(&self.seat) {
            return;
        }
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        if !pointer.has_grab(serial) {
            return;
        }
        let Some(start) = pointer.grab_start_data() else {
            return;
        };
        let Some((mut root, _)) = start.focus else {
            return;
        };
        while let Some(parent) = get_parent(&root) {
            root = parent;
        }
        if &root != surface.wl_surface() {
            return;
        }
        let Some(index) = self.windows.iter().position(|entry| {
            entry.mapped
                && entry.window.toplevel() == Some(surface)
                && entry.presentation == Presentation::Tiled
        }) else {
            return;
        };
        if !self.windows[index].floating && !self.make_floating(index, false) {
            return;
        }
        let entry = &self.windows[index];
        let Some(geometry) = entry.float_geometry else {
            return;
        };
        self.drag = Some(WindowDrag {
            id: entry.id,
            button: start.button,
            operation,
            pointer: start.location,
            geometry,
        });
        if matches!(operation, DragOperation::Resize(_)) {
            surface.with_pending_state(|pending| pending.states.set(xdg_toplevel::State::Resizing));
        }
        let window = entry.window.clone();
        self.focus(Some(window));
        self.relayout();
    }

    pub(crate) fn update_window_drag(&mut self, point: Point<f64, Logical>) {
        let Some(drag) = self.drag else {
            return;
        };
        if let Some(entry) = self.windows.iter_mut().find(|entry| entry.id == drag.id)
            && let Some(surface) = entry.window.toplevel()
        {
            entry.float_geometry = Some(drag.at(point, surface));
            self.relayout();
        }
    }

    pub(crate) fn finish_drag(&mut self, button: Option<u32>) {
        let Some(drag) = self.drag else {
            return;
        };
        if button.is_some_and(|button| drag.button != button) {
            return;
        }
        self.drag = None;
        let destination = if matches!(drag.operation, DragOperation::Move) {
            self.space
                .output_under(self.pointer_location())
                .next()
                .map(Output::name)
        } else {
            None
        };
        if let Some(entry) = self.windows.iter_mut().find(|entry| entry.id == drag.id) {
            if let Some(toplevel) = entry.window.toplevel() {
                toplevel.with_pending_state(|pending| {
                    pending.states.unset(xdg_toplevel::State::Resizing)
                });
            }
            if let Some(name) = destination
                && entry.output_name.as_ref() != Some(&name)
            {
                self.output_states.forget_focus(&entry.window);
                let state = self.output_states.state_for_mut(Some(&name));
                entry.tags = state.view;
                state.set_focus(state.view.first(), Some(entry.window.clone()));
                entry.output_name = Some(name.clone());
                self.output_states.set_active(name);
            }
        }
        self.relayout();
    }

    pub(crate) fn active_output_name(&self) -> Option<String> {
        self.output_states
            .active_name()
            .or_else(|| self.space.outputs().next().map(Output::name))
    }

    fn state_for_name(&self, name: Option<&str>) -> &OutputState {
        self.output_states.state_for(name)
    }

    fn active_state(&self) -> &OutputState {
        let name = self.active_output_name();
        self.state_for_name(name.as_deref())
    }

    fn active_state_mut(&mut self) -> &mut OutputState {
        let name = self.active_output_name();
        self.output_states.state_for_mut(name.as_deref())
    }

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

    fn minimize(&mut self, index: usize) {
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
        if let Some(toplevel) = entry.window.toplevel() {
            toplevel
                .with_pending_state(|pending| pending.states.set(xdg_toplevel::State::Suspended));
            toplevel.send_pending_configure();
        }
        self.windows.push(entry);
        self.relayout();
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

    fn place_scratchpad(&mut self, index: usize, name: &str, tags: TagSet, show: bool) {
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
        if let Some(toplevel) = entry.window.toplevel() {
            toplevel
                .with_pending_state(|pending| pending.states.unset(xdg_toplevel::State::Suspended));
        }
        let state = self.output_states.state_for_mut(Some(name));
        state.set_focus(state.view.first(), Some(entry.window.clone()));
        self.relayout();
    }

    fn visible_for(&self, output_name: &str, view: TagSet) -> impl Iterator<Item = &Window> {
        self.windows
            .iter()
            .filter(move |entry| {
                entry.mapped
                    && !entry.minimized()
                    && entry.output_name.as_deref() == Some(output_name)
                    && view.intersects(entry.tags)
            })
            .map(|entry| &entry.window)
    }

    fn preferred_visible_window(
        &self,
        output: &str,
        focused: Option<&Window>,
    ) -> Option<&ClientWindow> {
        let view = self.view_for(output);
        self.windows
            .iter()
            .rev()
            .filter(|entry| {
                entry.mapped
                    && !entry.minimized()
                    && entry.output_name.as_deref() == Some(output)
                    && view.intersects(entry.tags)
            })
            .max_by_key(|entry| {
                (
                    entry.presentation == Presentation::Fullscreen,
                    focused == Some(&entry.window),
                    entry.floating,
                    entry.presentation,
                )
            })
    }

    pub(crate) fn fullscreen_window(&self, output: &Output) -> Option<&Window> {
        let name = output.name();
        self.preferred_visible_window(&name, self.focused_for(&name))
            .filter(|entry| entry.presentation == Presentation::Fullscreen)
            .map(|entry| &entry.window)
    }

    pub(crate) fn fullscreen_elements<R: Renderer + ImportAll>(
        &self,
        renderer: &mut R,
        output: &Output,
        window: &Window,
        output_origin: Point<i32, Logical>,
    ) -> Vec<WaylandSurfaceRenderElement<R>>
    where
        R::TextureId: Clone + Texture + 'static,
    {
        let Some(location) = self.space.element_location(window) else {
            return Vec::new();
        };
        let scale = output.current_scale().fractional_scale();
        let origin = location - window.geometry().loc - output_origin;
        window.render_elements(
            renderer,
            origin.to_physical_precise_round(scale),
            scale.into(),
            1.0,
        )
    }

    pub(crate) fn mapped_windows(&self) -> impl Iterator<Item = &ClientWindow> {
        self.windows.iter().filter(|entry| entry.mapped)
    }

    pub(crate) fn focused(&self) -> Option<&Window> {
        let state = self.active_state();
        state.focus_by_tag[state.view.first()].as_ref()
    }

    pub(crate) fn focused_for(&self, output_name: &str) -> Option<&Window> {
        let state = self.state_for_name(Some(output_name));
        state.focus_by_tag[state.view.first()].as_ref()
    }

    pub(crate) fn view(&self) -> TagSet {
        self.active_state().view
    }

    pub(crate) fn view_for(&self, output_name: &str) -> TagSet {
        self.output_states.view_for(output_name)
    }

    pub(crate) fn layout_for(&self, output_name: &str, index: usize) -> Layout {
        self.output_states.layout_for(output_name, index)
    }

    pub(crate) fn relayout(&mut self) {
        self.arrange_windows(true);
    }

    fn arrange_windows(&mut self, keep_panel_focus: bool) {
        let layers = &mut self.layers;
        let mapped_outputs: Vec<_> = self
            .space
            .outputs()
            .filter_map(|output| {
                self.space
                    .output_geometry(output)
                    .map(|bounds| (output.name(), bounds, layers.arrange(output, bounds)))
            })
            .collect();
        let Some(first_output) = mapped_outputs.first().map(|(name, _, _)| name.clone()) else {
            self.apply_seat_focus(None, false);
            return;
        };

        for entry in &mut self.windows {
            if entry.output_name.is_none() {
                entry.output_name = Some(first_output.clone());
            }
        }

        let active_name = self.active_output_name().unwrap_or(first_output);
        let cursor = self.pointer_location();
        let mut active_focus: Option<Window> = None;

        for (out_name, output_bounds, bounds) in mapped_outputs {
            let (
                view,
                tag_index,
                layout,
                mcount,
                mfact,
                scroll_defaults,
                state_focus,
                state_prev_focus,
            ) = {
                let state = self.state_for_name(Some(&out_name));
                let idx = state.view.first();
                (
                    state.view,
                    idx,
                    state.layouts[idx],
                    state.master_counts[idx],
                    state.master_factors[idx],
                    state.scroller_defaults[idx],
                    state.focus_by_tag[idx].clone(),
                    state.prev_focus_by_tag[idx].clone(),
                )
            };

            let hidden: Vec<_> = self
                .windows
                .iter()
                .filter(|entry| {
                    entry.output_name.as_deref() == Some(out_name.as_str())
                        && (!entry.mapped || entry.minimized() || !view.intersects(entry.tags))
                })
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

            let visible_entries: Vec<_> = self
                .windows
                .iter()
                .filter(|entry| {
                    entry.mapped
                        && !entry.minimized()
                        && entry.output_name.as_deref() == Some(out_name.as_str())
                        && view.intersects(entry.tags)
                })
                .map(|entry| {
                    let local_rect = Rectangle::new(
                        entry.tiled_geometry.loc - bounds.loc,
                        entry.tiled_geometry.size,
                    );
                    (
                        entry.id,
                        entry.window.clone(),
                        local_rect,
                        entry.presentation,
                        entry.floating,
                    )
                })
                .collect();
            let visible: Vec<_> = visible_entries
                .iter()
                .map(|(_, window, _, _, _)| window.clone())
                .collect();

            let mut layout_config = self.config.layout.clone();
            layout_config.default_master_count = mcount;
            layout_config.default_master_factor = mfact;

            let has_stateful_layout =
                layout == Layout::Dwindle || scroller_orientation(layout).is_some();
            let tiled_entries: Vec<_> = visible_entries
                .iter()
                .filter(|(_, _, _, presentation, floating)| {
                    !*floating && (has_stateful_layout || *presentation == Presentation::Tiled)
                })
                .collect();
            let vis_pairs: Vec<(u64, Rectangle<i32, Logical>)> = tiled_entries
                .iter()
                .map(|&&(id, _, rect, _, _)| (id, rect))
                .collect();
            let focus_id = state_focus.as_ref().and_then(|win| {
                tiled_entries
                    .iter()
                    .find(|(_, window, _, _, _)| window == win)
                    .map(|(id, _, _, _, _)| *id)
            });
            let prev_id = state_prev_focus.as_ref().and_then(|win| {
                visible_entries
                    .iter()
                    .find(|(_, window, _, _, _)| window == win)
                    .map(|(id, _, _, _, _)| *id)
            });

            let assigned_rects: Vec<(u64, Rectangle<i32, Logical>)> = if layout == Layout::Dwindle {
                let eff = compute_effective_area(
                    bounds.size,
                    tiled_entries.len(),
                    &layout_config,
                    false,
                    false,
                    false,
                );
                let local_cursor = Point::from((
                    cursor.x - f64::from(bounds.loc.x),
                    cursor.y - f64::from(bounds.loc.y),
                ));
                let tree = self
                    .output_states
                    .state_for_mut(Some(&out_name))
                    .dwindle_trees[tag_index]
                    .get_or_insert_with(DwindleTree::new);
                tree.sync_and_arrange(
                    eff.area,
                    eff.inner_main,
                    eff.inner_cross,
                    &vis_pairs,
                    focus_id,
                    prev_id,
                    local_cursor,
                    &layout_config,
                )
            } else if let Some(axis) = scroller_orientation(layout) {
                let local_bounds = Rectangle::new((0, 0).into(), bounds.size);
                let scroller = self
                    .output_states
                    .state_for_mut(Some(&out_name))
                    .scroller_states[tag_index]
                    .get_or_insert_with(ScrollerState::new);
                scroller.sync_and_arrange(
                    axis,
                    local_bounds,
                    local_bounds,
                    &vis_pairs,
                    focus_id,
                    prev_id,
                    &layout_config,
                    scroll_defaults,
                )
            } else {
                tiled_entries
                    .iter()
                    .map(|(id, _, _, _, _)| *id)
                    .zip(layout.arrange_with_config(
                        bounds.size,
                        tiled_entries.len(),
                        &layout_config,
                    ))
                    .collect()
            };

            for (id, tile) in assigned_rects {
                if let Some(entry) = self.windows.iter_mut().find(|entry| entry.id == id) {
                    entry.tiled_geometry = Rectangle::new(tile.loc + bounds.loc, tile.size);
                }
            }
            for entry in self
                .windows
                .iter_mut()
                .filter(|entry| visible.contains(&entry.window))
            {
                entry.geometry = entry
                    .presentation
                    .geometry(output_bounds, bounds, layout, &layout_config)
                    .unwrap_or_else(|| {
                        entry.float_geometry.filter(|_| entry.floating).map_or(
                            entry.tiled_geometry,
                            |geometry| {
                                if self.drag.is_some_and(|drag| {
                                    drag.id == entry.id
                                        && matches!(drag.operation, DragOperation::Move)
                                }) {
                                    geometry
                                } else {
                                    constrain_floating_location(geometry, bounds)
                                }
                            },
                        )
                    });
                if entry.floating && entry.presentation == Presentation::Tiled {
                    entry.float_geometry = Some(entry.geometry);
                }
                entry
                    .window
                    .override_z_index(match (entry.presentation, entry.floating) {
                        (Presentation::Fullscreen, _) => 3,
                        (Presentation::Maximized, _) => 1,
                        (Presentation::Tiled, true) => 2,
                        (Presentation::Tiled, false) => 0,
                    });
                if let Some(toplevel) = entry.window.toplevel() {
                    toplevel.with_pending_state(|pending| {
                        pending.size = Some(entry.geometry.size);
                        entry.presentation.apply(pending, entry.floating);
                    });
                }
                let position = if entry.presentation == Presentation::Fullscreen {
                    fullscreen_location(&entry.window, entry.geometry)
                } else {
                    entry.geometry.loc
                };
                self.space
                    .map_element(entry.window.clone(), position, false);
            }

            let out_focus = self
                .preferred_visible_window(&out_name, state_focus.as_ref())
                .map(|entry| entry.window.clone());
            if let Some(window) = &out_focus {
                self.space.raise_element(window, false);
            }

            if let Some(out_state) = self.output_states.get_mut(&out_name) {
                out_state.set_focus(tag_index, out_focus.clone());
            }
            if out_name == active_name {
                active_focus = out_focus;
            }
        }

        self.apply_seat_focus(active_focus, keep_panel_focus);
    }

    fn apply_seat_focus(&mut self, focus: Option<Window>, keep_panel_focus: bool) {
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        let panel_focus = if keep_panel_focus {
            keyboard.current_focus().filter(|surface| {
                self.space.outputs().any(|output| {
                    self.layers.can_keep_focus(
                        output,
                        surface,
                        self.fullscreen_window(output).is_some(),
                    )
                })
            })
        } else {
            None
        };
        self.set_keyboard_focus(focus, panel_focus);
    }

    fn set_keyboard_focus(&mut self, focus: Option<Window>, panel_focus: Option<WlSurface>) {
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        let panel_focus = self.exclusive_panel_focus().or(panel_focus);
        if let Some(window) = focus.as_ref().filter(|_| panel_focus.is_none()) {
            self.space.raise_element(window, false);
        }
        for window in self.space.elements() {
            window.set_activated(panel_focus.is_none() && focus.as_ref() == Some(window));
            if let Some(toplevel) = window.toplevel() {
                toplevel.send_pending_configure();
            }
        }
        let surface = panel_focus.or_else(|| {
            focus
                .as_ref()
                .and_then(Window::toplevel)
                .map(|toplevel| toplevel.wl_surface().clone())
        });
        keyboard.set_focus(self, surface, SERIAL_COUNTER.next_serial());
    }

    pub(crate) fn focus(&mut self, focus: Option<Window>) {
        if let Some(window) = &focus
            && let Some(owner) = self
                .windows
                .iter()
                .find(|entry| &entry.window == window)
                .and_then(|entry| entry.output_name.clone())
        {
            self.output_states.set_active(owner);
        }
        let is_scroller = {
            let state = self.active_state_mut();
            let tag_idx = state.view.first();
            state.set_focus(tag_idx, focus.clone());
            scroller_orientation(state.layouts[tag_idx]).is_some()
        };
        if is_scroller {
            self.arrange_windows(false);
        } else {
            self.apply_seat_focus(focus, false);
        }
    }

    pub(crate) fn cycle_focus(&mut self, backwards: bool) {
        let Some(active_name) = self.active_output_name() else {
            return;
        };
        let state = self.state_for_name(Some(&active_name));
        let tag_idx = state.view.first();
        let mut windows: Vec<_> = self
            .visible_for(&active_name, state.view)
            .cloned()
            .collect();
        if windows.iter().any(|window| {
            self.windows.iter().any(|entry| {
                &entry.window == window && entry.presentation == Presentation::Fullscreen
            })
        }) {
            windows.retain(|window| {
                self.windows.iter().any(|entry| {
                    &entry.window == window && entry.presentation == Presentation::Fullscreen
                })
            });
        }
        if scroller_orientation(state.layouts[tag_idx]).is_some()
            && let Some(scroller) = &state.scroller_states[tag_idx]
        {
            let order = scroller.strip_order();
            let mut ordered: Vec<Window> = order
                .into_iter()
                .filter_map(|id| {
                    self.windows
                        .iter()
                        .find(|entry| entry.id == id && windows.contains(&entry.window))
                        .map(|entry| entry.window.clone())
                })
                .collect();
            for win in &windows {
                if !ordered.contains(win) {
                    ordered.push(win.clone());
                }
            }
            windows = ordered;
        }
        let current = state.focus_by_tag[tag_idx]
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

    pub(crate) fn focus_direction(&mut self, direction: Direction) {
        let Some(name) = self.active_output_name() else {
            return;
        };
        let Some(index) = self.focused_window_index() else {
            return;
        };
        let selected = &self.windows[index];
        let layout = self.layout_for(&name, self.view_for(&name).first());
        if selected.presentation != Presentation::Tiled
            && (selected.floating || scroller_orientation(layout).is_none())
        {
            return;
        }
        let view = self.view_for(&name);
        let next = self
            .windows
            .iter()
            .filter(|entry| {
                entry.id != selected.id
                    && entry.output_name.as_ref() == Some(&name)
                    && entry.mapped
                    && !entry.minimized()
                    && view.intersects(entry.tags)
            })
            .filter_map(|entry| {
                let rank = direction_rank(selected.geometry, entry.geometry, direction)?;
                Some((rank, &entry.window))
            })
            .min_by_key(|(rank, _)| *rank)
            .map(|(_, window)| window.clone());
        if let Some(window) = next {
            self.focus(Some(window));
        }
    }

    fn target_output(&self, target: &MonitorTarget) -> Option<Output> {
        let outputs: Vec<_> = self
            .space
            .outputs()
            .filter_map(|output| {
                self.space
                    .output_geometry(output)
                    .map(|bounds| (output, bounds))
            })
            .collect();
        if let MonitorTarget::Match(spec) = target {
            return outputs
                .into_iter()
                .find(|(output, _)| spec.matches(output, None))
                .map(|(output, _)| output.clone());
        }
        let active = self.active_output_name()?;
        let index = outputs
            .iter()
            .position(|(output, _)| output.name() == active)?;
        let source = outputs[index].1;
        match target {
            MonitorTarget::Cycle { backwards } => {
                let step = if *backwards { outputs.len() - 1 } else { 1 };
                Some(outputs[(index + step) % outputs.len()].0.clone())
            }
            MonitorTarget::Direction(direction) => {
                let other = outputs.iter().filter(|(output, _)| output.name() != active);
                let next = other
                    .clone()
                    .filter_map(|(output, bounds)| {
                        direction_rank(source, *bounds, *direction).map(|rank| (output, rank))
                    })
                    .min_by_key(|(_, rank)| *rank)
                    .or_else(|| {
                        other
                            .filter_map(|(output, bounds)| {
                                direction_rank(source, *bounds, opposite(*direction))
                                    .map(|rank| (output, rank))
                            })
                            .max_by_key(|(_, (_, distance, cross))| {
                                (*distance, std::cmp::Reverse(*cross))
                            })
                    });
                next.map(|(output, _)| (*output).clone())
            }
            MonitorTarget::Match(_) => unreachable!("handled above"),
        }
    }

    pub(crate) fn focus_monitor(&mut self, target: &MonitorTarget) {
        if let Some(output) = self.target_output(target) {
            self.output_states.set_active(output.name());
            self.arrange_windows(false);
        }
    }

    pub(crate) fn send_to_monitor(&mut self, target: &MonitorTarget, keep_tags: bool) {
        let Some(index) = self.focused_window_index() else {
            return;
        };
        let Some(output) = self.target_output(target) else {
            return;
        };
        let destination = output.name();
        let entry = &self.windows[index];
        if entry.output_name.as_ref() == Some(&destination) {
            return;
        }
        let old_bounds = self
            .space
            .outputs()
            .find(|output| entry.output_name.as_deref() == Some(output.name().as_str()))
            .and_then(|output| self.space.output_geometry(output));
        let destination_bounds = self.space.output_geometry(&output);
        let tags = if keep_tags {
            entry.tags
        } else {
            self.view_for(&destination)
        };
        let entry = &mut self.windows[index];
        if let (Some(old), Some(new), Some(geometry)) =
            (old_bounds, destination_bounds, &mut entry.float_geometry)
        {
            geometry.loc = new.loc + (geometry.loc - old.loc);
        }
        if entry.presentation == Presentation::Fullscreen
            && let Some(toplevel) = entry.window.toplevel()
        {
            toplevel.with_pending_state(|pending| {
                pending.fullscreen_output = toplevel
                    .wl_surface()
                    .client()
                    .and_then(|client| output.client_outputs(&client).next());
            });
        }
        self.output_states.forget_focus(&entry.window);
        self.output_states
            .remove_client_layout_states(entry.id, &self.config.layout);
        entry.output_name = Some(destination.clone());
        entry.tags = tags;
        entry.tiled_geometry = Rectangle::default();
        let state = self.output_states.state_for_mut(Some(&destination));
        if !state.view.intersects(tags) {
            state.view = TagSet::single(tags.first());
        }
        state.set_focus(state.view.first(), Some(entry.window.clone()));
        self.output_states.set_active(destination);
        self.arrange_windows(false);
    }

    pub(crate) fn set_master_factor(&mut self, adjustment: f32) {
        let state = self.active_state_mut();
        let factor = &mut state.master_factors[state.view.first()];
        let new = if adjustment < 1.0 {
            *factor + adjustment
        } else {
            adjustment - 1.0
        };
        if (0.1..=0.9).contains(&new) {
            *factor = new;
            self.relayout();
        }
    }

    pub(crate) fn change_master_count(&mut self, adjustment: i32) {
        let state = self.active_state_mut();
        let count = &mut state.master_counts[state.view.first()];
        *count = count.saturating_add_signed(adjustment as isize);
        self.relayout();
    }

    pub(crate) fn close_focused(&self) {
        let state = self.active_state();
        if let Some(toplevel) = state.focus_by_tag[state.view.first()]
            .as_ref()
            .and_then(Window::toplevel)
        {
            toplevel.send_close();
        }
    }

    pub(crate) fn set_view(&mut self, tags: TagSet) {
        let name = self.active_output_name();
        if self.output_states.set_view(name.as_deref(), tags) {
            self.relayout();
        }
    }

    pub(crate) fn toggle_view(&mut self, tag: TagSet) {
        let toggled = self.view().toggle(tag);
        self.set_view(toggled);
    }

    pub(crate) fn retag_focused(&mut self, tag: TagSet, toggle: bool) {
        let state = self.active_state();
        let Some(window) = state.focus_by_tag[state.view.first()].clone() else {
            return;
        };
        let active_name = self.active_output_name();
        let layout_cfg = self.config.layout.clone();
        if let Some(entry) = self.windows.iter_mut().find(|entry| entry.window == window) {
            entry.tags = if toggle { entry.tags.toggle(tag) } else { tag };
            let client_id = entry.id;
            let new_tags = entry.tags;
            let owner = entry.output_name.clone().or(active_name);
            self.output_states.prune_client_untagged_states(
                owner.as_deref(),
                client_id,
                new_tags,
                &layout_cfg,
            );
            if !toggle {
                let state = self.active_state_mut();
                state.view = tag;
                state.set_focus(tag.first(), Some(window));
            }
            self.relayout();
        }
    }

    pub(crate) fn set_layout(&mut self, layout: Layout) {
        let name = self.active_output_name();
        self.output_states.set_layout(name.as_deref(), layout);
        let view = self.view();
        let scrolling = scroller_orientation(layout).is_some();
        for entry in &mut self.windows {
            if entry.output_name == name
                && !entry.minimized()
                && entry.tags.intersects(view)
                && (!scrolling || entry.floating)
            {
                entry.presentation = Presentation::Tiled;
            }
        }
        self.relayout();
    }

    fn focused_client_id_and_geom(&self) -> Option<(u64, Rectangle<i32, Logical>)> {
        let focused = self.focused()?;
        self.windows
            .iter()
            .find(|entry| &entry.window == focused)
            .map(|entry| (entry.id, entry.geometry))
    }

    fn focused_client_id(&self) -> Option<u64> {
        self.focused_client_id_and_geom().map(|(id, _)| id)
    }

    pub(crate) fn resize_focused_step(&mut self, dx: i32, dy: i32) {
        if dx == 0 && dy == 0 {
            return;
        }
        let Some((client_id, client_geom)) = self.focused_client_id_and_geom() else {
            return;
        };
        let name = self.active_output_name();
        let changed = {
            let state = self.output_states.state_for_mut(name.as_deref());
            let tag_idx = state.view.first();
            let layout = state.layouts[tag_idx];
            if layout == Layout::Dwindle {
                state.dwindle_trees[tag_idx]
                    .as_mut()
                    .is_some_and(|tree| tree.resize_step(client_id, dx, dy))
            } else if let Some(axis) = scroller_orientation(layout) {
                let ignore_single = state.scroller_defaults[tag_idx].ignore_proportion_single;
                state.scroller_states[tag_idx].as_mut().is_some_and(|st| {
                    st.resize_step(client_id, axis, client_geom, dx, dy, ignore_single)
                })
            } else {
                false
            }
        };
        if changed {
            self.relayout();
        }
    }

    pub(crate) fn set_proportion(&mut self, proportion: f32) {
        let Some(client_id) = self.focused_client_id() else {
            return;
        };
        let name = self.active_output_name();
        let changed = {
            let state = self.output_states.state_for_mut(name.as_deref());
            let tag_idx = state.view.first();
            if scroller_orientation(state.layouts[tag_idx]).is_none() {
                return;
            }
            let ignore_single = state.scroller_defaults[tag_idx].ignore_proportion_single;
            state.scroller_states[tag_idx]
                .as_mut()
                .is_some_and(|st| st.set_proportion(client_id, proportion, ignore_single))
        };
        if changed {
            self.relayout();
        }
    }

    pub(crate) fn switch_proportion_preset(&mut self) {
        if self.config.layout.scroller_proportion_preset.is_empty() {
            return;
        }
        let Some(client_id) = self.focused_client_id() else {
            return;
        };
        let presets = self.config.layout.scroller_proportion_preset.clone();
        let name = self.active_output_name();
        let changed = {
            let state = self.output_states.state_for_mut(name.as_deref());
            let tag_idx = state.view.first();
            if scroller_orientation(state.layouts[tag_idx]).is_none() {
                return;
            }
            let ignore_single = state.scroller_defaults[tag_idx].ignore_proportion_single;
            state.scroller_states[tag_idx]
                .as_mut()
                .is_some_and(|st| st.switch_proportion_preset(client_id, &presets, ignore_single))
        };
        if changed {
            self.relayout();
        }
    }

    pub(crate) fn scroller_stack(&mut self, dir: StackDirection) {
        let Some(client_id) = self.focused_client_id() else {
            return;
        };
        let name = self.active_output_name();
        let changed = {
            let state = self.output_states.state_for_mut(name.as_deref());
            let tag_idx = state.view.first();
            let Some(axis) = scroller_orientation(state.layouts[tag_idx]) else {
                return;
            };
            state.scroller_states[tag_idx]
                .as_mut()
                .is_some_and(|st| st.stack_in_direction(client_id, axis, dir))
        };
        if changed {
            self.relayout();
        }
    }

    pub(crate) fn dwindle_set_split_direction(&mut self, mode: SplitDirectionMode) {
        let Some(client_id) = self.focused_client_id() else {
            return;
        };
        let name = self.active_output_name();
        let state = self.output_states.state_for_mut(name.as_deref());
        let tag_idx = state.view.first();
        if state.layouts[tag_idx] == Layout::Dwindle
            && let Some(tree) = &mut state.dwindle_trees[tag_idx]
        {
            tree.set_split_direction(client_id, mode);
        }
    }

    pub(crate) fn dwindle_toggle_current_split(&mut self) {
        let Some(client_id) = self.focused_client_id() else {
            return;
        };
        let name = self.active_output_name();
        let changed = {
            let state = self.output_states.state_for_mut(name.as_deref());
            let tag_idx = state.view.first();
            state.layouts[tag_idx] == Layout::Dwindle
                && state.dwindle_trees[tag_idx]
                    .as_mut()
                    .is_some_and(|tree| tree.toggle_current_split(client_id))
        };
        if changed {
            self.relayout();
        }
    }

    pub(crate) fn surface_under(
        &self,
        point: Point<f64, Logical>,
    ) -> Option<(WlSurface, Point<f64, Logical>)> {
        self.pointer_target(point).map(|target| target.surface)
    }

    pub(crate) fn focus_under_pointer(&mut self, point: Point<f64, Logical>) {
        match self.pointer_target(point).map(|target| target.focus) {
            Some(PointerFocus::Window(window)) => self.focus(Some(window)),
            Some(PointerFocus::Panel(surface, output)) => {
                self.output_states.set_active(output);
                self.set_keyboard_focus(None, Some(surface));
            }
            Some(PointerFocus::Unchanged) | None => {}
        }
    }

    fn exclusive_panel_focus(&self) -> Option<WlSurface> {
        let active = self.active_output_name();
        self.space
            .outputs()
            .find(|output| Some(output.name()) == active)
            .and_then(|output| {
                self.layers
                    .exclusive_focus(output, self.fullscreen_window(output).is_some())
            })
    }

    fn pointer_target(&self, point: Point<f64, Logical>) -> Option<PointerTarget> {
        let output = self.space.output_under(point).next();
        let panel = |pass| {
            let output = output?;
            let (surface, location, focus) = self.layers.panel_under(output, point, pass)?;
            Some(PointerTarget {
                surface: (surface, location),
                focus: focus.map_or(PointerFocus::Unchanged, |surface| {
                    PointerFocus::Panel(surface, output.name())
                }),
            })
        };
        let window_target = |window: &Window, location: Point<i32, Logical>| {
            let (surface, offset) =
                window.surface_under(point - location.to_f64(), WindowSurfaceType::ALL)?;
            Some(PointerTarget {
                surface: (surface, (offset + location).to_f64()),
                focus: PointerFocus::Window(window.clone()),
            })
        };
        if let Some(window) = output.and_then(|output| self.fullscreen_window(output)) {
            return panel(LayerPass::Overlay).or_else(|| {
                let location = self.space.element_location(window)? - window.geometry().loc;
                window_target(window, location)
            });
        }
        panel(LayerPass::Above)
            .or_else(|| {
                let (window, location) = self.space.element_under(point)?;
                window_target(window, location)
            })
            .or_else(|| panel(LayerPass::Below))
    }
}

fn fullscreen_location(window: &Window, bounds: Rectangle<i32, Logical>) -> Point<i32, Logical> {
    let size = window.geometry().size;
    let x = (bounds.size.w - size.w.clamp(1, bounds.size.w.max(1))) / 2;
    let y = (bounds.size.h - size.h.clamp(1, bounds.size.h.max(1))) / 2;
    bounds.loc + Point::from((x, y))
}

struct PointerTarget {
    surface: (WlSurface, Point<f64, Logical>),
    focus: PointerFocus,
}

enum PointerFocus {
    Panel(WlSurface, String),
    Window(Window),
    Unchanged,
}

#[cfg(test)]
mod tests {
    use std::fs;

    use smithay::{
        output::{Mode, Output, PhysicalProperties, Subpixel},
        utils::Transform,
    };

    use super::*;

    fn synthetic_output(name: &str, x: i32) -> Output {
        let output = Output::new(
            name.to_owned(),
            PhysicalProperties {
                size: (0, 0).into(),
                subpixel: Subpixel::Unknown,
                make: "MangoTest".into(),
                model: name.into(),
            },
        );
        let mode = Mode {
            size: (1920, 1080).into(),
            refresh: 60_000,
        };
        output.change_current_state(
            Some(mode),
            Some(Transform::Normal),
            None,
            Some((x, 0).into()),
        );
        output.set_preferred(mode);
        output
    }

    #[test]
    fn adding_output_preserves_other_outputs_current_layout_and_master_settings() {
        let dir = tempfile::tempdir().unwrap();
        let cfg_path = dir.path().join("mango.conf");
        fs::write(
            &cfg_path,
            "\
default_master_count=1
default_master_factor=0.55
tag_rule=monitor_name:^HDMI-A-2$,id:1,layout_name:monocle,master_count:2,master_factor:0.7
",
        )
        .unwrap();

        let cfg = MangoConfig::load(Some(&cfg_path)).unwrap();
        assert!(!cfg.errors.has_errors());

        let mut registry = OutputRegistry::new(&cfg);

        let first = synthetic_output("HDMI-A-1", 0);
        registry.register_output(&cfg, &first);

        assert_eq!(registry.layout_for("HDMI-A-1", 0), Layout::Tile);
        assert_eq!(registry.master_settings_for("HDMI-A-1", 0), (1, 0.55));

        // Mutate the first output's layout, master state, and tag view at runtime.
        registry.set_layout(Some("HDMI-A-1"), Layout::Grid);
        registry.set_view(Some("HDMI-A-1"), TagSet::single(1));
        {
            let first_state = registry.state_for_mut(Some("HDMI-A-1"));
            first_state.master_counts[0] = 3;
            first_state.master_factors[0] = 0.65;
        }
        assert_eq!(registry.layout_for("HDMI-A-1", 0), Layout::Grid);
        assert_eq!(registry.master_settings_for("HDMI-A-1", 0), (3, 0.65));
        assert_eq!(registry.view_for("HDMI-A-1"), TagSet::single(1));

        // Adding a second output with monitor-specific rules must NOT overwrite HDMI-A-1.
        let second = synthetic_output("HDMI-A-2", 1920);
        registry.register_output(&cfg, &second);

        assert_eq!(registry.layout_for("HDMI-A-1", 0), Layout::Grid);
        assert_eq!(registry.master_settings_for("HDMI-A-1", 0), (3, 0.65));
        assert_eq!(registry.view_for("HDMI-A-1"), TagSet::single(1));

        assert_eq!(registry.layout_for("HDMI-A-2", 0), Layout::Monocle);
        assert_eq!(registry.master_settings_for("HDMI-A-2", 0), (2, 0.7));
        assert_eq!(registry.view_for("HDMI-A-2"), TagSet::FIRST);

        // Disconnecting HDMI-A-2 preserves HDMI-A-1's runtime layout and master settings.
        let fallback = registry.remove_output("HDMI-A-2", Some("HDMI-A-1".into()));
        assert_eq!(fallback.as_deref(), Some("HDMI-A-1"));
        assert_eq!(registry.layout_for("HDMI-A-1", 0), Layout::Grid);
        assert_eq!(registry.master_settings_for("HDMI-A-1", 0), (3, 0.65));
        assert_eq!(registry.view_for("HDMI-A-1"), TagSet::single(1));
    }

    #[test]
    fn dwindle_trees_and_resizes_stay_isolated_per_output_and_tag() {
        let cfg = MangoConfig::default();
        let mut registry = OutputRegistry::new(&cfg);
        let first = synthetic_output("HDMI-A-1", 0);
        let second = synthetic_output("DP-1", 1920);
        registry.register_output(&cfg, &first);
        registry.register_output(&cfg, &second);

        let area = Rectangle::new((10, 10).into(), (1900, 1060).into());
        // Populate (HDMI-A-1, tag 1) and resize it to 0.7ish (+380px on 1900px split).
        {
            let tree = registry.state_for_mut(Some("HDMI-A-1")).dwindle_trees[0]
                .get_or_insert_with(DwindleTree::new);
            let r1 = tree.sync_and_arrange(
                area,
                10,
                10,
                &[(1, Rectangle::default())],
                Some(1),
                None,
                Point::default(),
                &cfg.layout,
            );
            let _ = tree.sync_and_arrange(
                area,
                10,
                10,
                &[(2, Rectangle::default()), (1, r1[0].1)],
                Some(2),
                Some(1),
                Point::default(),
                &cfg.layout,
            );
            assert!(tree.resize_step(1, 380, 0));
        }

        // Tag 2 on HDMI-A-1 and Tag 1 on DP-1 remain completely untouched and default 0.50 split.
        assert!(
            registry.state_for(Some("HDMI-A-1")).dwindle_trees[1].is_none(),
            "tag 2 must keep its own dwindle slot"
        );
        {
            let dp_tree = registry.state_for_mut(Some("DP-1")).dwindle_trees[0]
                .get_or_insert_with(DwindleTree::new);
            let r1 = dp_tree.sync_and_arrange(
                area,
                10,
                10,
                &[(10, Rectangle::default())],
                Some(10),
                None,
                Point::default(),
                &cfg.layout,
            );
            let r2 = dp_tree.sync_and_arrange(
                area,
                10,
                10,
                &[(11, Rectangle::default()), (10, r1[0].1)],
                Some(11),
                Some(10),
                Point::default(),
                &cfg.layout,
            );
            assert_eq!(r2.iter().find(|(id, _)| *id == 10).unwrap().1.size.w, 945);
        }

        // Verify HDMI-A-1 tag 1 retained its resized width (~1325px).
        let h_tree = registry.state_for_mut(Some("HDMI-A-1")).dwindle_trees[0]
            .as_mut()
            .unwrap();
        let h_rects = h_tree.assign(area, 10, 10);
        assert_eq!(
            h_rects.iter().find(|(id, _)| *id == 1).unwrap().1.size.w,
            1325
        );
    }

    #[test]
    fn scroller_states_and_proportions_stay_isolated_per_output_and_tag() {
        let dir = tempfile::tempdir().unwrap();
        let cfg_path = dir.path().join("scroller-multi.conf");
        fs::write(
            &cfg_path,
            "\
scroller_default_proportion=0.8
tag_rule=monitor_name:^HDMI-A-1$,id:1,layout_name:scroller,scroller_default_proportion:0.6,scroller_default_proportion_single:0.9,scroller_ignore_proportion_single:0
tag_rule=monitor_name:^DP-1$,id:1,layout_name:vertical_scroller,scroller_default_proportion:0.5,scroller_ignore_proportion_single:1
",
        )
        .unwrap();
        let cfg = MangoConfig::load(Some(&cfg_path)).unwrap();
        let mut registry = OutputRegistry::new(&cfg);
        let h = synthetic_output("HDMI-A-1", 0);
        let d = synthetic_output("DP-1", 1920);
        registry.register_output(&cfg, &h);
        registry.register_output(&cfg, &d);

        let bounds = Rectangle::new((0, 0).into(), (1920, 1080).into());
        {
            let h_state = registry.state_for_mut(Some("HDMI-A-1"));
            assert_eq!(h_state.layouts[0], Layout::Scroller);
            let h_defaults = h_state.scroller_defaults[0];
            assert!((h_defaults.default_proportion - 0.6).abs() < 1e-6);
            assert!((h_defaults.default_proportion_single - 0.9).abs() < 1e-6);
            assert!(!h_defaults.ignore_proportion_single);

            let sc = h_state.scroller_states[0].get_or_insert_with(ScrollerState::new);
            let r1 = sc.sync_and_arrange(
                ScrollOrientation::Horizontal,
                bounds,
                bounds,
                &[(1, Rectangle::default()), (2, Rectangle::default())],
                Some(1),
                None,
                &cfg.layout,
                h_defaults,
            );
            assert_eq!(r1[0].1.size.w, ((1920 - 40 - 5) as f32 * 0.6) as i32);
            assert!(sc.set_proportion(1, 0.45, h_defaults.ignore_proportion_single));
        }

        // Tag 2 on HDMI-A-1 and Tag 1 on DP-1 remain isolated.
        assert!(registry.state_for(Some("HDMI-A-1")).scroller_states[1].is_none());
        {
            let d_state = registry.state_for_mut(Some("DP-1"));
            assert_eq!(d_state.layouts[0], Layout::VerticalScroller);
            let d_defaults = d_state.scroller_defaults[0];
            assert!((d_defaults.default_proportion - 0.5).abs() < 1e-6);
            assert!(d_defaults.ignore_proportion_single);

            let sc = d_state.scroller_states[0].get_or_insert_with(ScrollerState::new);
            let r = sc.sync_and_arrange(
                ScrollOrientation::Vertical,
                bounds,
                bounds,
                &[(10, Rectangle::default())],
                Some(10),
                None,
                &cfg.layout,
                d_defaults,
            );
            assert_eq!(r[0].1.size.h, ((1080 - 40 - 5) as f32 * 0.5) as i32);
        }
    }
}
