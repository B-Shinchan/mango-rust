mod arrangement;
mod tag_navigation;
#[cfg(test)]
mod tests;
#[cfg(feature = "xwayland")]
mod x11_windows;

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
    backend::OutputSerial,
    common::types::{Direction, MAX_TAGS},
    config::{LayoutConfig, MangoConfig, MonitorMatch},
    keyboard_focus::KeyboardFocus,
    layer_shell::{LayerPass, LayerShell},
    layout::{
        Layout,
        dwindle::{DwindleTree, SplitDirectionMode},
        scroll::{ScrollOrientation, ScrollerState, StackDirection, TagScrollerDefaults},
    },
    output_navigation::{MonitorTarget, direction_rank, opposite},
    tags::TagSet,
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
    pub(crate) prev_view: TagSet,
    pub(crate) gaps: (i32, i32, i32, i32),
    pub(crate) enable_gaps: bool,
    pub(crate) layouts: [Layout; MAX_TAGS],
    pub(crate) master_counts: [usize; MAX_TAGS],
    pub(crate) master_factors: [f32; MAX_TAGS],
    pub(crate) scroller_defaults: [TagScrollerDefaults; MAX_TAGS],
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
        self.focus_by_tag[dst_idx] = self.focus_by_tag[src_idx].take();
        self.prev_focus_by_tag[dst_idx] = self.prev_focus_by_tag[src_idx].take();
        self.dwindle_trees[dst_idx] = self.dwindle_trees[src_idx].take();
        self.scroller_states[dst_idx] = self.scroller_states[src_idx].take();
        self.reset_slot(src_idx, config, monitor);
    }
}

pub(super) struct OwnedMonitorMatch {
    name: String,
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
    wayland_socket: Option<std::ffi::OsString>,
    ipc_socket_path: Option<std::path::PathBuf>,
    x11_display: Option<std::ffi::OsString>,
    quit_requested: bool,
    last_open_surface: BTreeMap<String, String>,
    target_client_override: Option<u64>,
    #[cfg(feature = "xwayland")]
    pub(crate) xwayland_shell: smithay::wayland::xwayland_shell::XWaylandShellState,
    #[cfg(feature = "xwayland")]
    pub(crate) xwm: Option<smithay::xwayland::X11Wm>,
    #[cfg(feature = "xwayland")]
    pub(crate) x11_dirty: bool,
    #[cfg(feature = "xwayland")]
    x11_overrides: Vec<Window>,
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
            #[cfg(feature = "xwayland")]
            xwayland_shell: smithay::wayland::xwayland_shell::XWaylandShellState::new::<Self>(
                &display,
            ),
            #[cfg(feature = "xwayland")]
            xwm: None,
            #[cfg(feature = "xwayland")]
            x11_dirty: false,
            #[cfg(feature = "xwayland")]
            x11_overrides: Vec::new(),
            display,
            seat,
            seat_state,
            shortcuts: HashSet::new(),
            config,
            windows: Vec::new(),
            next_window_id: 1,
            output_states,
            drag: None,
            wayland_socket: None,
            ipc_socket_path: None,
            x11_display: None,
            quit_requested: false,
            last_open_surface: BTreeMap::new(),
            target_client_override: None,
        })
    }

    pub(crate) fn set_session_env(
        &mut self,
        wayland_socket: std::ffi::OsString,
        ipc_socket_path: std::path::PathBuf,
        x11_display: Option<std::ffi::OsString>,
    ) {
        self.wayland_socket = Some(wayland_socket);
        self.ipc_socket_path = Some(ipc_socket_path);
        self.x11_display = x11_display;
    }

    pub(crate) fn should_quit(&self) -> bool {
        self.quit_requested
    }

    pub(crate) fn request_quit(&mut self) {
        self.quit_requested = true;
    }

    pub(crate) fn set_target_client_override(&mut self, client_id: Option<u64>) {
        self.target_client_override = client_id;
    }

    pub(crate) fn last_open_surface_for(&self, output_name: &str) -> &str {
        self.last_open_surface
            .get(output_name)
            .map(String::as_str)
            .unwrap_or("")
    }

    pub(crate) fn keyboard_layout_abbr(&self) -> String {
        crate::common::util::get_layout_abbr(&self.config.layout.xkb_rules_layout)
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
        #[cfg(feature = "xwayland")]
        if self.update_x11_window(root, root_commit, buffered) {
            return;
        }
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
            self.insert_mapped_client(entry);
            self.relayout();
        } else if entry.presentation == Presentation::Fullscreen {
            let location = fullscreen_location(&entry.window, entry.geometry);
            self.space
                .map_element(entry.window.clone(), location, false);
        }
    }

    pub(super) fn monitor_match_for_output_name(&self, name: &str) -> Option<OwnedMonitorMatch> {
        self.space
            .outputs()
            .find(|output| output.name() == name)
            .map(OwnedMonitorMatch::from_output)
    }

    pub(super) fn insert_mapped_client(&mut self, entry: ClientWindow) {
        let tag_num = entry.tags.first() + 1;
        let monitor = entry
            .output_name
            .as_deref()
            .and_then(|name| self.monitor_match_for_output_name(name));
        let open_as_floating = self
            .config
            .resolve_tag_settings(tag_num, monitor.as_ref().map(OwnedMonitorMatch::as_match))
            .open_as_floating;
        if let Some(out_name) = entry.output_name.as_ref() {
            let label = window_label(&entry.window);
            if !label.is_empty() {
                self.last_open_surface.insert(out_name.clone(), label);
            }
        }
        let owner = entry.output_name.clone();
        let tag_idx = entry.tags.first();
        let window = entry.window.clone();
        let insert_idx = if self.config.layout.new_is_master {
            self.windows.insert(0, entry);
            0
        } else {
            self.windows.push(entry);
            self.windows.len() - 1
        };
        if open_as_floating
            && !self.windows[insert_idx].floating
            && !self.make_floating(insert_idx, true)
        {
            self.windows[insert_idx].floating = true;
        }
        self.output_states
            .state_for_mut(owner.as_deref())
            .set_focus(tag_idx, Some(window));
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
        let Some(index) = self.focused_window_index() else {
            return;
        };
        let entry = &self.windows[index];
        let enabled = entry.presentation != requested;
        if let Some(surface) = entry.window.toplevel().cloned() {
            self.request_presentation(&surface, requested, enabled, None);
        }
        #[cfg(feature = "xwayland")]
        if let Some(surface) = self.windows[index].window.x11_surface().cloned() {
            self.present_x11_surface(&surface, requested, enabled);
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
        self.remove_managed_window(index);
    }

    fn remove_managed_window(&mut self, index: usize) {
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

    pub(super) fn focused_window_index(&self) -> Option<usize> {
        if let Some(target_id) = self.target_client_override {
            return self
                .windows
                .iter()
                .position(|entry| entry.id == target_id && entry.mapped);
        }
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
        let natural = entry.window.geometry();
        let fallback = if entry.tiled_geometry.size.w > 0 && entry.tiled_geometry.size.h > 0 {
            entry.tiled_geometry
        } else if entry.geometry.size.w > 0 && entry.geometry.size.h > 0 {
            entry.geometry
        } else if natural.size.w > 0 && natural.size.h > 0 {
            Rectangle::new(work.loc, natural.size)
        } else {
            Rectangle::new(
                work.loc,
                (
                    (work.size.w.saturating_mul(6) / 10).max(1),
                    (work.size.h.saturating_mul(6) / 10).max(1),
                )
                    .into(),
            )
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
        #[cfg(feature = "xwayland")]
        if let Some(surface) = entry.window.x11_surface() {
            let _ = surface.set_suspended(true);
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
        #[cfg(feature = "xwayland")]
        if let Some(surface) = entry.window.x11_surface() {
            let _ = surface.set_suspended(false);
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
        if let Some(target_id) = self.target_client_override {
            return self
                .windows
                .iter()
                .find(|entry| entry.id == target_id && entry.mapped)
                .map(|entry| &entry.window);
        }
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

    fn apply_seat_focus(&mut self, focus: Option<Window>, keep_panel_focus: bool) {
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        let panel_focus = if keep_panel_focus {
            keyboard
                .current_focus()
                .filter(|surface| {
                    self.space.outputs().any(|output| {
                        surface.surface().is_some_and(|surface| {
                            self.layers.can_keep_focus(
                                output,
                                &surface,
                                self.fullscreen_window(output).is_some(),
                            )
                        })
                    })
                })
                .and_then(|focus| focus.surface())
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
            #[cfg(feature = "xwayland")]
            if let Some(wm) = self.xwm.as_mut()
                && let Some(surface) = window.x11_surface()
            {
                let _ = wm.raise_window(surface);
            }
        }
        for window in self.space.elements() {
            window.set_activated(panel_focus.is_none() && focus.as_ref() == Some(window));
            if let Some(toplevel) = window.toplevel() {
                toplevel.send_pending_configure();
            }
        }
        let focus = panel_focus
            .map(KeyboardFocus::Wayland)
            .or_else(|| focus.as_ref().and_then(KeyboardFocus::from_window));
        keyboard.set_focus(self, focus, SERIAL_COUNTER.next_serial());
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
        let selected_id = self.windows[index].id;
        let selected_geom = self.windows[index].geometry;
        let selected_floating = self.windows[index].floating;
        let selected_presentation = self.windows[index].presentation;
        let layout = self.layout_for(&name, self.view_for(&name).first());
        if !self.config.layout.focus_cross_monitor
            && layout == Layout::Monocle
            && !selected_floating
            && matches!(direction, Direction::Left | Direction::Right)
        {
            self.cycle_focus(direction == Direction::Left);
            return;
        }
        if selected_presentation != Presentation::Tiled
            && (selected_floating || scroller_orientation(layout).is_none())
        {
            return;
        }
        let require_overlap = self.config.layout.focus_direction_only_zone_overlap;
        let allow_cross_mon = self.config.layout.focus_cross_monitor;
        let next = self
            .windows
            .iter()
            .filter(|entry| {
                if entry.id == selected_id || !entry.mapped || entry.minimized() {
                    return false;
                }
                let Some(out) = entry.output_name.as_deref() else {
                    return false;
                };
                if !allow_cross_mon && out != name.as_str() {
                    return false;
                }
                self.view_for(out).intersects(entry.tags)
            })
            .filter_map(|entry| {
                let rank = direction_rank(selected_geom, entry.geometry, direction)?;
                if require_overlap && rank.0 {
                    return None;
                }
                Some((rank, entry.window.clone()))
            })
            .min_by_key(|(rank, _)| *rank)
            .map(|(_, window)| window);
        if let Some(window) = next {
            self.focus(Some(window));
        } else if self.config.layout.focus_cross_tag {
            let tag_dir = if matches!(direction, Direction::Left | Direction::Up) {
                crate::tags::TagDirection::Previous
            } else {
                crate::tags::TagDirection::Next
            };
            self.view_adjacent_tags(tag_dir, true);
        } else if allow_cross_mon {
            self.focus_monitor(&MonitorTarget::Direction(direction));
        }
    }

    pub(super) fn target_output(&self, target: &MonitorTarget) -> Option<Output> {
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
                .find(|(output, _)| {
                    let serial = output.user_data().get::<OutputSerial>();
                    spec.matches(output, serial.map(|serial| serial.0.as_str()))
                })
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
        let explicit_tags = if keep_tags {
            self.focused_window_index()
                .map(|idx| self.windows[idx].tags)
        } else {
            None
        };
        self.send_to_monitor_with_tags(target, explicit_tags);
    }

    pub(super) fn send_to_monitor_with_tags(
        &mut self,
        target: &MonitorTarget,
        explicit_tags: Option<TagSet>,
    ) {
        let Some(index) = self.focused_window_index() else {
            return;
        };
        let Some(output) = self.target_output(target) else {
            return;
        };
        let destination = output.name();
        let entry = &self.windows[index];
        if entry.output_name.as_ref() == Some(&destination) {
            if let Some(tags) = explicit_tags {
                self.retag_focused(tags, false);
            }
            return;
        }
        let old_bounds = self
            .space
            .outputs()
            .find(|output| entry.output_name.as_deref() == Some(output.name().as_str()))
            .and_then(|output| self.space.output_geometry(output));
        let destination_bounds = self.space.output_geometry(&output);
        let tags = explicit_tags.unwrap_or_else(|| self.view_for(&destination));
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
            state.prev_view = state.view;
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
        let Some(index) = self.focused_window_index() else {
            return;
        };
        let window = &self.windows[index].window;
        if let Some(toplevel) = window.toplevel() {
            toplevel.send_close();
        }
        #[cfg(feature = "xwayland")]
        if let Some(surface) = window.x11_surface() {
            let _ = surface.close();
        }
    }

    pub(crate) fn smart_close_focused(&mut self) {
        let Some(index) = self.focused_window_index() else {
            return;
        };
        let view = self.view();
        if let Some(remaining) = self.windows[index].tags.difference(view) {
            let layout_cfg = self.config.layout.clone();
            let entry = &mut self.windows[index];
            entry.tags = remaining;
            let client_id = entry.id;
            let owner = entry.output_name.clone();
            self.output_states.prune_client_untagged_states(
                owner.as_deref(),
                client_id,
                remaining,
                &layout_cfg,
            );
            self.relayout();
        } else {
            self.close_focused();
        }
    }

    pub(crate) fn set_view(&mut self, tags: TagSet) {
        let resolved = if tags == TagSet::all(MAX_TAGS) {
            TagSet::all(self.config.layout.tag_count)
        } else {
            tags
        };
        self.set_view_raw(resolved, self.config.layout.view_current_to_back);
    }

    pub(super) fn set_view_raw(&mut self, tags: TagSet, view_current_to_back: bool) {
        if !tags.within(self.config.layout.tag_count) {
            return;
        }
        let name = self.active_output_name();
        if self
            .output_states
            .set_view(name.as_deref(), tags, view_current_to_back)
        {
            self.relayout();
        }
    }

    pub(crate) fn toggle_view(&mut self, tag: TagSet) {
        let resolved = if tag == TagSet::all(MAX_TAGS) {
            TagSet::all(self.config.layout.tag_count)
        } else {
            tag
        };
        if !resolved.within(self.config.layout.tag_count) {
            return;
        }
        let toggled = self.view().toggle(resolved);
        self.set_view_raw(toggled, false);
    }

    pub(crate) fn retag_focused(&mut self, tag: TagSet, toggle: bool) {
        let all_tags = TagSet::all(self.config.layout.tag_count);
        let resolved = if tag == TagSet::all(MAX_TAGS) {
            all_tags
        } else {
            tag
        };
        if !resolved.within(self.config.layout.tag_count) {
            return;
        }
        let Some(index) = self.focused_window_index() else {
            return;
        };
        let active_name = self.active_output_name();
        let current_view = self.view();
        let layout_cfg = self.config.layout.clone();
        let entry = &mut self.windows[index];
        let window = entry.window.clone();
        entry.tags = if toggle {
            if resolved == all_tags && entry.tags == all_tags {
                TagSet::single(current_view.first())
            } else if resolved == all_tags {
                all_tags
            } else {
                entry.tags.toggle(resolved)
            }
        } else {
            resolved
        };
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
            state.prev_view = state.view;
            state.view = resolved;
            state.set_focus(resolved.first(), Some(window));
        }
        self.relayout();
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

    pub(crate) fn switch_layout(&mut self) {
        let Some(name) = self.active_output_name() else {
            return;
        };
        let current = self.layout_for(&name, self.view_for(&name).first());
        let cycle: &[Layout] = if !self.config.layout.circle_layout.is_empty() {
            &self.config.layout.circle_layout
        } else {
            &Layout::SUPPORTED
        };
        let next = cycle
            .iter()
            .position(|&l| l == current)
            .map(|idx| cycle[(idx + 1) % cycle.len()])
            .unwrap_or(cycle[0]);
        self.set_layout(next);
    }

    pub(crate) fn zoom(&mut self) {
        let Some(name) = self.active_output_name() else {
            return;
        };
        let Some(sel_idx) = self.focused_window_index() else {
            return;
        };
        if self.windows[sel_idx].floating {
            return;
        }
        let view = self.view_for(&name);
        let tiled_indices: Vec<usize> = self
            .windows
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                entry.mapped
                    && !entry.minimized()
                    && !entry.floating
                    && entry.output_name.as_deref() == Some(name.as_str())
                    && view.intersects(entry.tags)
            })
            .map(|(i, _)| i)
            .collect();
        if tiled_indices.len() < 2 {
            return;
        }
        let promote_idx = if tiled_indices[0] == sel_idx {
            tiled_indices[1]
        } else {
            sel_idx
        };
        let promoted = self.windows.remove(promote_idx);
        let win = promoted.window.clone();
        self.windows.insert(0, promoted);
        self.focus(Some(win));
        self.relayout();
    }

    fn directional_neighbor_index(&self, src_idx: usize, direction: Direction) -> Option<usize> {
        let selected = &self.windows[src_idx];
        let src_out = selected.output_name.as_deref()?;
        let allow_cross_mon = self.config.layout.exchange_cross_monitor;
        self.windows
            .iter()
            .enumerate()
            .filter(|(i, entry)| {
                if *i == src_idx || !entry.mapped || entry.minimized() || entry.floating {
                    return false;
                }
                let Some(out) = entry.output_name.as_deref() else {
                    return false;
                };
                if !allow_cross_mon && out != src_out {
                    return false;
                }
                self.view_for(out).intersects(entry.tags)
            })
            .filter_map(|(i, entry)| {
                let rank = direction_rank(selected.geometry, entry.geometry, direction)?;
                Some((rank, i))
            })
            .min_by_key(|(rank, _)| *rank)
            .map(|(_, i)| i)
    }

    pub(crate) fn exchange_client(&mut self, direction: Direction) {
        let Some(src_idx) = self.focused_window_index() else {
            return;
        };
        if self.windows[src_idx].floating {
            return;
        }
        let Some(dst_idx) = self.directional_neighbor_index(src_idx, direction) else {
            return;
        };
        self.swap_client_indices(src_idx, dst_idx);
    }

    pub(crate) fn exchange_stack_client(&mut self, backwards: bool) {
        let Some(src_idx) = self.focused_window_index() else {
            return;
        };
        if self.windows[src_idx].floating
            || self.windows[src_idx].presentation != Presentation::Tiled
        {
            return;
        }
        let Some(out_name) = self.windows[src_idx].output_name.clone() else {
            return;
        };
        let view = self.view_for(&out_name);
        let visible_tiled: Vec<usize> = self
            .windows
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                entry.mapped
                    && !entry.minimized()
                    && !entry.floating
                    && entry.output_name.as_deref() == Some(out_name.as_str())
                    && view.intersects(entry.tags)
            })
            .map(|(i, _)| i)
            .collect();
        if visible_tiled.len() < 2 {
            return;
        }
        let Some(pos) = visible_tiled.iter().position(|&i| i == src_idx) else {
            return;
        };
        let target_pos = if backwards {
            (pos + visible_tiled.len() - 1) % visible_tiled.len()
        } else {
            (pos + 1) % visible_tiled.len()
        };
        self.swap_client_indices(src_idx, visible_tiled[target_pos]);
    }

    pub(crate) fn move_client(&mut self, direction: Direction) {
        let Some(src_idx) = self.focused_window_index() else {
            return;
        };
        if self.windows[src_idx].floating {
            return;
        }
        let Some(dst_idx) = self.directional_neighbor_index(src_idx, direction) else {
            self.send_to_monitor(&MonitorTarget::Direction(direction), false);
            return;
        };
        let same_output = self.windows[src_idx].output_name == self.windows[dst_idx].output_name;
        if same_output && let Some(out_name) = self.windows[src_idx].output_name.clone() {
            let tag_idx = self.view_for(&out_name).first();
            if self.layout_for(&out_name, tag_idx) == Layout::Dwindle {
                let src_id = self.windows[src_idx].id;
                let dst_id = self.windows[dst_idx].id;
                let src_geom = self.windows[src_idx].geometry;
                let dst_geom = self.windows[dst_idx].geometry;
                let center = Point::from((
                    src_geom.loc.x + src_geom.size.w / 2,
                    src_geom.loc.y + src_geom.size.h / 2,
                ));
                let cfg = self.config.layout.clone();
                if let Some(tree) = &mut self
                    .output_states
                    .state_for_mut(Some(&out_name))
                    .dwindle_trees[tag_idx]
                    && tree.move_next_to(
                        src_id,
                        dst_id,
                        dst_geom,
                        center,
                        cfg.dwindle_split_ratio,
                        &cfg,
                    )
                {
                    self.relayout();
                    return;
                }
            }
        }
        self.swap_client_indices(src_idx, dst_idx);
    }

    fn swap_client_indices(&mut self, idx1: usize, idx2: usize) {
        if idx1 == idx2 {
            return;
        }
        let id1 = self.windows[idx1].id;
        let id2 = self.windows[idx2].id;
        let out1 = self.windows[idx1].output_name.clone();
        let out2 = self.windows[idx2].output_name.clone();
        if out1 == out2
            && let Some(out_name) = out1.as_deref()
        {
            let state = self.output_states.state_for_mut(Some(out_name));
            let tag_idx = state.view.first();
            let layout = state.layouts[tag_idx];
            if scroller_orientation(layout).is_some()
                && let Some(scroller) = &mut state.scroller_states[tag_idx]
            {
                scroller.swap_clients(id1, id2);
            } else if layout == Layout::Dwindle
                && let Some(tree) = &mut state.dwindle_trees[tag_idx]
            {
                tree.swap_clients(id1, id2);
            }
        } else if self.config.layout.exchange_cross_monitor {
            let tags1 = self.windows[idx1].tags;
            let tags2 = self.windows[idx2].tags;
            self.windows[idx1].output_name = out2;
            self.windows[idx1].tags = tags2;
            self.windows[idx2].output_name = out1;
            self.windows[idx2].tags = tags1;
        } else {
            return;
        }
        self.windows.swap(idx1, idx2);
        self.relayout();
    }

    pub(crate) fn center_focused(&mut self) {
        let Some(index) = self.focused_window_index() else {
            return;
        };
        if self.windows[index].presentation != Presentation::Tiled {
            return;
        }
        let Some(out_name) = self.windows[index].output_name.clone() else {
            return;
        };
        let Some(output) = self
            .space
            .outputs()
            .find(|output| output.name() == out_name)
            .cloned()
        else {
            return;
        };
        let Some(bounds) = self.space.output_geometry(&output) else {
            return;
        };
        let work = self.layers.arrange(&output, bounds);
        if self.windows[index].floating {
            let geom = self.windows[index]
                .float_geometry
                .unwrap_or(self.windows[index].geometry);
            let centered = Rectangle::new(
                work.loc
                    + Point::from((
                        (work.size.w.saturating_sub(geom.size.w)) / 2,
                        (work.size.h.saturating_sub(geom.size.h)) / 2,
                    )),
                geom.size,
            );
            self.windows[index].float_geometry = Some(constrain_floating_location(centered, work));
            self.relayout();
            return;
        }
        let tag_idx = self.view_for(&out_name).first();
        let layout = self.layout_for(&out_name, tag_idx);
        let Some(axis) = scroller_orientation(layout) else {
            return;
        };
        let client_id = self.windows[index].id;
        let head_id = self
            .output_states
            .state_for(Some(&out_name))
            .scroller_states[tag_idx]
            .as_ref()
            .and_then(|st| st.stack_head_id(client_id))
            .unwrap_or(client_id);
        if let Some(head) = self.windows.iter_mut().find(|entry| entry.id == head_id) {
            match axis {
                ScrollOrientation::Horizontal => {
                    head.tiled_geometry.loc.x =
                        work.loc.x + (work.size.w - head.tiled_geometry.size.w) / 2;
                }
                ScrollOrientation::Vertical => {
                    head.tiled_geometry.loc.y =
                        work.loc.y + (work.size.h - head.tiled_geometry.size.h) / 2;
                }
            }
            self.relayout();
        }
    }

    pub(crate) fn focus_by_id(&mut self, id: u64) {
        let Some((window, out_name, tags)) = self
            .windows
            .iter()
            .find(|entry| entry.id == id && entry.mapped && !entry.minimized())
            .map(|entry| (entry.window.clone(), entry.output_name.clone(), entry.tags))
        else {
            return;
        };
        if let Some(out) = out_name {
            self.output_states.set_active(out.clone());
            if !self.view_for(&out).intersects(tags) {
                self.set_view_raw(TagSet::single(tags.first()), false);
            }
        }
        self.focus(Some(window));
    }

    pub(crate) fn focus_last(&mut self) {
        let prev_in_tag = {
            let state = self.active_state();
            let tag_idx = state.view.first();
            state.prev_focus_by_tag[tag_idx].clone()
        };
        if let Some(win) = prev_in_tag
            && let Some(id) = self
                .windows
                .iter()
                .find(|entry| entry.window == win && entry.mapped && !entry.minimized())
                .map(|entry| entry.id)
        {
            self.focus_by_id(id);
            return;
        }
        let current = self.focused().cloned();
        if let Some(id) = self
            .windows
            .iter()
            .find(|entry| {
                entry.mapped && !entry.minimized() && current.as_ref() != Some(&entry.window)
            })
            .map(|entry| entry.id)
        {
            self.focus_by_id(id);
        }
    }

    pub(crate) fn toggle_all_floating(&mut self) {
        let Some(name) = self.active_output_name() else {
            return;
        };
        let Some(ref_idx) = self.focused_window_index() else {
            return;
        };
        let should_float = !self.windows[ref_idx].floating;
        let view = self.view_for(&name);
        let indices: Vec<usize> = self
            .windows
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                entry.mapped
                    && !entry.minimized()
                    && entry.output_name.as_deref() == Some(name.as_str())
                    && view.intersects(entry.tags)
            })
            .map(|(i, _)| i)
            .collect();
        for idx in indices {
            if should_float {
                if !self.windows[idx].floating {
                    let _ = self.make_floating(idx, true);
                }
            } else if self.windows[idx].floating {
                self.windows[idx].floating = false;
                self.windows[idx].scratchpad = None;
            }
        }
        self.relayout();
    }

    pub(crate) fn adjust_gaps(
        &mut self,
        oh_delta: i32,
        ov_delta: i32,
        ih_delta: i32,
        iv_delta: i32,
    ) {
        let state = self.active_state_mut();
        state.gaps.0 = (state.gaps.0 + oh_delta).max(0);
        state.gaps.1 = (state.gaps.1 + ov_delta).max(0);
        state.gaps.2 = (state.gaps.2 + ih_delta).max(0);
        state.gaps.3 = (state.gaps.3 + iv_delta).max(0);
        self.relayout();
    }

    pub(crate) fn toggle_gaps(&mut self) {
        let state = self.active_state_mut();
        state.enable_gaps = !state.enable_gaps;
        self.relayout();
    }

    pub(crate) fn reset_gaps(&mut self) {
        let defaults = (
            self.config.layout.gap_outer_horizontal,
            self.config.layout.gap_outer_vertical,
            self.config.layout.gap_inner_horizontal,
            self.config.layout.gap_inner_vertical,
        );
        let state = self.active_state_mut();
        state.gaps = defaults;
        state.enable_gaps = true;
        self.relayout();
    }

    fn reset_all_output_gaps(&mut self) {
        let defaults = (
            self.config.layout.gap_outer_horizontal,
            self.config.layout.gap_outer_vertical,
            self.config.layout.gap_inner_horizontal,
            self.config.layout.gap_inner_vertical,
        );
        self.output_states.reset_all_gaps(defaults);
        self.relayout();
    }

    pub(crate) fn reload_config(
        &mut self,
        explicit_path: Option<&std::path::Path>,
    ) -> Result<(), String> {
        let path_buf = explicit_path
            .map(std::path::Path::to_path_buf)
            .or_else(|| self.config.source_path.clone());
        let loaded = MangoConfig::load(path_buf.as_deref()).map_err(|e| e.to_string())?;
        if loaded.errors.has_errors() {
            return Err(loaded.errors.format_detailed_report());
        }
        self.config = loaded;
        self.reset_all_output_gaps();
        Ok(())
    }

    pub(crate) fn set_option(&mut self, key: &str, value: &str) -> Result<(), String> {
        self.config.apply_runtime_option(key, value)?;
        if matches!(
            key,
            "gap_inner_horizontal"
                | "gap_inner_vertical"
                | "gap_outer_horizontal"
                | "gap_outer_vertical"
        ) {
            self.reset_all_output_gaps();
        } else {
            self.relayout();
        }
        Ok(())
    }

    pub(crate) fn spawn_command(&self, command: &str, via_shell: bool) {
        let trimmed = command.trim();
        if trimmed.is_empty() {
            return;
        }
        let mut child = if via_shell {
            let mut cmd = std::process::Command::new("/bin/sh");
            cmd.arg("-c").arg(trimmed);
            cmd
        } else {
            let parts: Vec<&str> = trimmed.split_whitespace().collect();
            let Some((program, args)) = parts.split_first() else {
                return;
            };
            let mut cmd = std::process::Command::new(program);
            cmd.args(args);
            cmd
        };
        child.env_remove("WAYLAND_SOCKET");
        if let Some(socket) = &self.wayland_socket {
            child.env("WAYLAND_DISPLAY", socket);
        }
        if let Some(ipc_path) = &self.ipc_socket_path {
            child.env("MANGO_INSTANCE_SIGNATURE", ipc_path);
        }
        if let Some(display) = &self.x11_display {
            child.env("DISPLAY", display);
        } else {
            child.env_remove("DISPLAY");
        }
        if let Ok(mut spawned) = child.spawn() {
            std::thread::spawn(move || {
                let _ = spawned.wait();
            });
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

    fn focused_client_id_and_geom(&self) -> Option<(u64, Rectangle<i32, Logical>)> {
        let index = self.focused_window_index()?;
        let entry = &self.windows[index];
        Some((entry.id, entry.geometry))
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

fn window_label(window: &Window) -> String {
    if let Some(toplevel) = window.toplevel() {
        let (title, app_id) =
            smithay::wayland::compositor::with_states(toplevel.wl_surface(), |states| {
                states
                    .data_map
                    .get::<smithay::wayland::shell::xdg::XdgToplevelSurfaceData>()
                    .and_then(|data| data.lock().ok())
                    .map(|attrs| (attrs.title.clone(), attrs.app_id.clone()))
                    .unwrap_or_default()
            });
        if let Some(t) = title.filter(|s| !s.is_empty()) {
            return t;
        }
        if let Some(a) = app_id.filter(|s| !s.is_empty()) {
            return a;
        }
    }
    #[cfg(feature = "xwayland")]
    if let Some(surface) = window.x11_surface() {
        let title = surface.title();
        if !title.is_empty() {
            return title;
        }
        let class = surface.class();
        if !class.is_empty() {
            return class;
        }
    }
    String::new()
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
