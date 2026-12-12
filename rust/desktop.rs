mod arrangement;
mod config_runtime;
mod output_state;
mod scratchpad;
mod session;
mod tag_navigation;
#[cfg(test)]
mod tests;
mod window_commands;
#[cfg(feature = "xwayland")]
mod x11_windows;

use std::collections::{BTreeMap, HashSet};

use smithay::{
    backend::{
        allocator::dmabuf::Dmabuf,
        renderer::{
            ImportAll, Renderer, Texture,
            element::{AsRenderElements, Id, surface::WaylandSurfaceRenderElement},
            utils::CommitCounter,
        },
    },
    desktop::{PopupManager, Space, Window, WindowSurfaceType},
    input::{Seat, SeatState, keyboard::Keycode, pointer::CursorImageStatus},
    output::Output,
    reexports::{
        wayland_protocols::xdg::{
            decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode as DecorationMode,
            shell::server::xdg_toplevel,
        },
        wayland_server::{
            DisplayHandle, Resource,
            protocol::{wl_seat::WlSeat, wl_surface::WlSurface},
        },
    },
    utils::{IsAlive, Logical, Point, Rectangle, SERIAL_COUNTER, Serial},
    wayland::{
        compositor::{CompositorState, get_parent, with_states},
        cursor_shape::CursorShapeManagerState,
        dmabuf::{DmabufFeedback, DmabufGlobal, DmabufState},
        fractional_scale::{FractionalScaleManagerState, with_fractional_scale},
        idle_inhibit::IdleInhibitManagerState,
        output::OutputManagerState,
        pointer_constraints::PointerConstraintsState,
        relative_pointer::RelativePointerManagerState,
        selection::{
            data_device::DataDeviceState, primary_selection::PrimarySelectionState,
            wlr_data_control::DataControlState,
        },
        shell::xdg::{ToplevelSurface, XdgShellState, decoration::XdgDecorationState},
        shm::ShmState,
        single_pixel_buffer::SinglePixelBufferState,
        viewporter::ViewporterState,
        xdg_activation::XdgActivationState,
    },
};

use crate::{
    backend::OutputSerial,
    common::types::{Direction, MAX_TAGS},
    config::MangoConfig,
    dispatch::MoveResizeMode,
    keyboard_focus::KeyboardFocus,
    layer_shell::{LayerPass, LayerShell},
    layout::{
        Layout,
        dwindle::SplitDirectionMode,
        scroll::{ScrollOrientation, StackDirection},
    },
    output_navigation::{MonitorTarget, direction_rank, opposite},
    tags::TagSet,
    window_state::{
        AxisChange, DragOperation, Presentation, Scratchpad, WindowDrag,
        constrain_floating_location, nearest_resize_edge, requested_size,
    },
};

use output_state::{OutputRegistry, OutputState, OwnedMonitorMatch};

fn scroller_orientation(layout: Layout) -> Option<ScrollOrientation> {
    match layout {
        Layout::Scroller => Some(ScrollOrientation::Horizontal),
        Layout::VerticalScroller => Some(ScrollOrientation::Vertical),
        _ => None,
    }
}

pub(crate) type DmabufValidator = Box<dyn FnMut(&Dmabuf) -> bool>;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct SwipeGestureState {
    pub(crate) fingers: u32,
    pub(crate) dx: f64,
    pub(crate) dy: f64,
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
    pub(crate) mapped: bool,
    pub(crate) no_border: bool,
    pub(crate) no_shadow: bool,
    pub(crate) allow_csd: bool,
    pub(crate) focused_opacity: Option<f32>,
    pub(crate) unfocused_opacity: Option<f32>,
    pub(crate) border_ids: [Id; 4],
    pub(crate) shadow_ids: [Id; 4],
    pub(crate) dim_id: Id,
}

impl ClientWindow {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        id: u64,
        window: Window,
        tags: TagSet,
        output_name: Option<String>,
        geometry: Rectangle<i32, Logical>,
        presentation: Presentation,
        floating: bool,
        float_geometry: Option<Rectangle<i32, Logical>>,
    ) -> Self {
        Self {
            id,
            window,
            tags,
            output_name,
            geometry,
            presentation,
            floating,
            scratchpad: None,
            float_geometry,
            tiled_geometry: Rectangle::default(),
            mapped: false,
            no_border: false,
            no_shadow: false,
            allow_csd: false,
            focused_opacity: None,
            unfocused_opacity: None,
            border_ids: std::array::from_fn(|_| Id::new()),
            shadow_ids: std::array::from_fn(|_| Id::new()),
            dim_id: Id::new(),
        }
    }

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
    _xdg_decoration: XdgDecorationState,
    pub(crate) layers: LayerShell,
    pub(crate) shm: ShmState,
    pub(crate) _output_manager: OutputManagerState,
    _viewporter: ViewporterState,
    _relative_pointer: RelativePointerManagerState,
    _cursor_shape: CursorShapeManagerState,
    _single_pixel_buffer: SinglePixelBufferState,
    pub(crate) data_device: DataDeviceState,
    pub(crate) primary_selection: PrimarySelectionState,
    pub(crate) data_control: DataControlState,
    _idle_inhibit: IdleInhibitManagerState,
    _fractional_scale: FractionalScaleManagerState,
    pub(crate) xdg_activation: XdgActivationState,
    _pointer_constraints: PointerConstraintsState,
    pub(crate) dmabuf_state: DmabufState,
    pub(crate) dmabuf_global: Option<DmabufGlobal>,
    pub(crate) dmabuf_validator: Option<DmabufValidator>,
    pub(crate) popups: PopupManager,
    pub(crate) cursor_status: CursorImageStatus,
    pub(crate) pending_vt: Option<i32>,
    pub(crate) shortcuts: HashSet<Keycode>,
    pub(crate) held_mouse_bindings: HashSet<u32>,
    pub(crate) last_hold_keycode: Option<Keycode>,
    pub(crate) last_axis_bind_ms: Option<u32>,
    pub(crate) active_swipe: Option<SwipeGestureState>,
    pub(crate) idle_inhibitors: Vec<WlSurface>,
    pub(crate) decoration_commit: CommitCounter,
    pub(crate) key_mode: String,
    pub(crate) last_reload_error: Option<String>,
    applied_once_window_rules: HashSet<usize>,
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
        seat.add_keyboard(
            config.keyboard.smithay_xkb_config(),
            config.keyboard.repeat_delay,
            config.keyboard.repeat_rate,
        )?;
        seat.add_pointer();

        let output_states = OutputRegistry::new(&config);
        let primary_selection = PrimarySelectionState::new::<Self>(&display);
        let data_control =
            DataControlState::new::<Self, _>(&display, Some(&primary_selection), |_| true);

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
            _xdg_decoration: XdgDecorationState::new::<Self>(&display),
            layers: LayerShell::new(&display),
            shm: ShmState::new::<Self>(&display, Vec::new()),
            _output_manager: OutputManagerState::new_with_xdg_output::<Self>(&display),
            _viewporter: ViewporterState::new::<Self>(&display),
            _relative_pointer: RelativePointerManagerState::new::<Self>(&display),
            _cursor_shape: CursorShapeManagerState::new::<Self>(&display),
            _single_pixel_buffer: SinglePixelBufferState::new::<Self>(&display),
            data_device: DataDeviceState::new::<Self>(&display),
            primary_selection,
            data_control,
            _idle_inhibit: IdleInhibitManagerState::new::<Self>(&display),
            _fractional_scale: FractionalScaleManagerState::new::<Self>(&display),
            xdg_activation: XdgActivationState::new::<Self>(&display),
            _pointer_constraints: PointerConstraintsState::new::<Self>(&display),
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
            held_mouse_bindings: HashSet::new(),
            last_hold_keycode: None,
            last_axis_bind_ms: None,
            active_swipe: None,
            idle_inhibitors: Vec::new(),
            decoration_commit: CommitCounter::default(),
            key_mode: "default".to_owned(),
            last_reload_error: None,
            applied_once_window_rules: HashSet::new(),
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
        self.windows.push(ClientWindow::new(
            self.next_window_id,
            Window::new_wayland_window(surface),
            view,
            output_name,
            Rectangle::default(),
            Presentation::Tiled,
            false,
            None,
        ));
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

    fn monitor_match_for_output_name(&self, name: &str) -> Option<OwnedMonitorMatch> {
        self.space
            .outputs()
            .find(|output| output.name() == name)
            .map(OwnedMonitorMatch::from_output)
    }

    pub(super) fn insert_mapped_client(&mut self, mut entry: ClientWindow) {
        let (app_id, title) = window_identifiers(&entry.window);
        let mut rule_floating: Option<bool> = None;
        let mut rule_fullscreen: Option<bool> = None;
        let mut rule_maximized: Option<bool> = None;
        let mut rule_tags: Option<TagSet> = None;
        let mut open_silent = false;
        let mut tag_silent = false;
        let mut no_focus = false;
        let mut no_force_center = false;
        let mut rule_width: Option<f32> = None;
        let mut rule_height: Option<f32> = None;
        let mut rule_offset_x: Option<i32> = None;
        let mut rule_offset_y: Option<i32> = None;
        for (idx, rule) in self.config.window_rules.iter().enumerate() {
            if rule.once && self.applied_once_window_rules.contains(&idx) {
                continue;
            }
            if !rule.matches(app_id.as_deref(), title.as_deref()) {
                continue;
            }
            if rule.once {
                self.applied_once_window_rules.insert(idx);
            }
            if let Some(floating) = rule.is_floating {
                rule_floating = Some(floating);
            }
            if let Some(fs) = rule.is_fullscreen {
                rule_fullscreen = Some(fs);
            }
            if let Some(max) = rule.is_maximized {
                rule_maximized = Some(max);
            }
            if let Some(value) = rule.is_open_silent {
                open_silent = value;
            }
            if let Some(value) = rule.is_tag_silent {
                tag_silent = value;
            }
            if let Some(value) = rule.no_focus {
                no_focus = value;
            }
            if let Some(value) = rule.no_border {
                entry.no_border = value;
            }
            if let Some(value) = rule.no_shadow {
                entry.no_shadow = value;
            }
            if let Some(value) = rule.no_force_center {
                no_force_center = value;
            }
            if let Some(value) = rule.allow_csd {
                entry.allow_csd = value;
            }
            if let Some(w) = rule.width {
                rule_width = Some(w);
            }
            if let Some(h) = rule.height {
                rule_height = Some(h);
            }
            if let Some(ox) = rule.offset_x {
                rule_offset_x = Some(ox);
            }
            if let Some(oy) = rule.offset_y {
                rule_offset_y = Some(oy);
            }
            if let Some(op) = rule.focused_opacity {
                entry.focused_opacity = Some(op);
            }
            if let Some(op) = rule.unfocused_opacity {
                entry.unfocused_opacity = Some(op);
            }
            if let Some(tags) = rule.resolved_tags(self.config.layout.tag_count) {
                rule_tags = Some(match rule_tags {
                    Some(existing) => existing.union(tags),
                    None => tags,
                });
            }
        }
        if let Some(tags) = rule_tags {
            entry.tags = tags;
        }
        if rule_floating == Some(false) {
            entry.floating = false;
            entry.float_geometry = None;
        }
        if rule_fullscreen == Some(true) {
            entry.presentation = Presentation::Fullscreen;
        } else if rule_maximized == Some(true) {
            entry.presentation = Presentation::Maximized;
        }
        if let Some(toplevel) = entry.window.toplevel() {
            let mode = if entry.allow_csd {
                DecorationMode::ClientSide
            } else {
                DecorationMode::ServerSide
            };
            toplevel.with_pending_state(|state| {
                if state.decoration_mode.is_some() {
                    state.decoration_mode = Some(mode);
                }
            });
        }

        let tag_num = entry.tags.first() + 1;
        let monitor = entry
            .output_name
            .as_deref()
            .and_then(|name| self.monitor_match_for_output_name(name));
        let open_as_floating = self
            .config
            .resolve_tag_settings(tag_num, monitor.as_ref().map(OwnedMonitorMatch::as_match))
            .open_as_floating;
        let should_float = match rule_floating {
            Some(explicit) => explicit,
            None => entry.floating || open_as_floating,
        };
        if let Some(out_name) = entry.output_name.as_ref() {
            let label = window_label(&entry.window);
            if !label.is_empty() {
                self.last_open_surface.insert(out_name.clone(), label);
            }
        }
        let owner = entry.output_name.clone();
        let tags = entry.tags;
        let window = entry.window.clone();
        let rule_presentation = entry.presentation;
        let insert_idx = if self.config.layout.new_is_master {
            self.windows.insert(0, entry);
            0
        } else {
            self.windows.push(entry);
            self.windows.len() - 1
        };
        if should_float {
            let work_area = self
                .space
                .outputs()
                .find(|output| owner.as_deref() == Some(output.name().as_str()))
                .cloned()
                .and_then(|output| {
                    let bounds = self.space.output_geometry(&output)?;
                    Some(self.layers.arrange(&output, bounds))
                });
            if !self.make_floating(insert_idx, !no_force_center) {
                self.windows[insert_idx].floating = true;
            }
            if let (Some(work), Some(geom)) =
                (work_area, self.windows[insert_idx].float_geometry.as_mut())
            {
                let mut resized = false;
                if let Some(w) = rule_width {
                    let px = if w <= 1.0 {
                        (work.size.w as f32 * w).round() as i32
                    } else {
                        w.round() as i32
                    };
                    geom.size.w = px.max(1);
                    resized = true;
                }
                if let Some(h) = rule_height {
                    let px = if h <= 1.0 {
                        (work.size.h as f32 * h).round() as i32
                    } else {
                        h.round() as i32
                    };
                    geom.size.h = px.max(1);
                    resized = true;
                }
                if resized && !no_force_center {
                    geom.loc = work.loc
                        + Point::from((
                            (work.size.w.saturating_sub(geom.size.w)) / 2,
                            (work.size.h.saturating_sub(geom.size.h)) / 2,
                        ));
                }
                if let Some(ox) = rule_offset_x {
                    geom.loc.x = geom.loc.x.saturating_add(ox);
                }
                if let Some(oy) = rule_offset_y {
                    geom.loc.y = geom.loc.y.saturating_add(oy);
                }
                *geom = constrain_floating_location(*geom, work);
            }
            // Preserve explicit is_fullscreen/is_maximized rule presentation if also floating.
            if rule_presentation != Presentation::Tiled {
                self.windows[insert_idx].presentation = rule_presentation;
            }
        }
        let view = self.state_for_name(owner.as_deref()).view;
        if !tags.intersects(view)
            && rule_tags.is_some()
            && !open_silent
            && !tag_silent
            && let Some(name) = &owner
        {
            self.output_states.set_active(name.clone());
            self.output_states.set_view(Some(name), tags, false);
        }
        let state = self.output_states.state_for_mut(owner.as_deref());
        if !open_silent && !no_focus && tags.intersects(state.view) {
            state.set_focus(state.view.first(), Some(window));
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

    pub(crate) fn start_compositor_drag(&mut self, mode: MoveResizeMode, button: u32) {
        if self.drag.is_some() {
            return;
        }
        let pointer = self.pointer_location();
        let index = match self.pointer_target(pointer).map(|t| t.focus) {
            Some(PointerFocus::Window(window)) => self
                .windows
                .iter()
                .position(|entry| entry.mapped && entry.window == window),
            _ => self.focused_window_index(),
        };
        let Some(index) = index else {
            return;
        };
        if self.windows[index].presentation != Presentation::Tiled {
            return;
        }
        if !self.windows[index].floating && !self.make_floating(index, false) {
            return;
        }
        let entry = &self.windows[index];
        let Some(geometry) = entry.float_geometry else {
            return;
        };
        let operation = match mode {
            MoveResizeMode::CurMove => DragOperation::Move,
            MoveResizeMode::CurResize => {
                DragOperation::Resize(nearest_resize_edge(pointer, geometry))
            }
        };
        self.drag = Some(WindowDrag {
            id: entry.id,
            button,
            operation,
            pointer,
            geometry,
        });
        if matches!(operation, DragOperation::Resize(_))
            && let Some(toplevel) = entry.window.toplevel()
        {
            toplevel
                .with_pending_state(|pending| pending.states.set(xdg_toplevel::State::Resizing));
        }
        let window = entry.window.clone();
        self.focus(Some(window));
        self.relayout();
    }

    pub(crate) fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub(crate) fn update_window_drag(&mut self, point: Point<f64, Logical>) {
        let Some(drag) = self.drag else {
            return;
        };
        if let Some(entry) = self.windows.iter_mut().find(|entry| entry.id == drag.id) {
            entry.float_geometry = Some(drag.at(point, entry.window.toplevel()));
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

    pub(crate) fn windows_slice(&self) -> &[ClientWindow] {
        &self.windows
    }

    pub(crate) fn render_borders_for(&self, output_name: &str, index: usize) -> bool {
        self.output_states.render_borders_for(output_name, index)
    }

    pub(crate) fn toggle_render_border(&mut self) {
        let state = self.active_state_mut();
        let idx = state.view.first();
        state.render_borders[idx] = !state.render_borders[idx];
        self.decoration_commit.increment();
    }

    pub(crate) fn switch_keyboard_layout(&mut self) {
        if let Some(keyboard) = self.seat.get_keyboard() {
            keyboard.with_xkb_state(self, |mut xkb| {
                xkb.cycle_next_layout();
            });
        }
    }

    pub(crate) fn window_allows_csd(&self, toplevel: &ToplevelSurface) -> bool {
        let surface = toplevel.wl_surface();
        if let Some(entry) = self.windows.iter().find(|entry| {
            entry
                .window
                .toplevel()
                .is_some_and(|t| t.wl_surface() == surface)
        }) && entry.allow_csd
        {
            return true;
        }
        let (app_id, title) = with_states(surface, |states| {
            states
                .data_map
                .get::<smithay::wayland::shell::xdg::XdgToplevelSurfaceData>()
                .and_then(|data| data.lock().ok())
                .map(|attrs| (attrs.app_id.clone(), attrs.title.clone()))
                .unwrap_or_default()
        });
        let mut allowed = false;
        for rule in &self.config.window_rules {
            if rule.matches(app_id.as_deref(), title.as_deref())
                && let Some(csd) = rule.allow_csd
            {
                allowed = csd;
            }
        }
        allowed
    }

    pub(crate) fn update_surface_fractional_scale(&self, surface: &WlSurface) {
        let mut root = surface.clone();
        while let Some(parent) = get_parent(&root) {
            root = parent;
        }
        let output = self
            .windows
            .iter()
            .find(|entry| {
                entry
                    .window
                    .toplevel()
                    .is_some_and(|t| t.wl_surface() == &root)
            })
            .and_then(|entry| entry.output_name.as_deref())
            .and_then(|name| self.space.outputs().find(|o| o.name() == name))
            .or_else(|| self.space.outputs().next());
        let scale = output.map_or(1.0, |o| o.current_scale().fractional_scale());
        with_states(surface, |states| {
            with_fractional_scale(states, |fs| {
                fs.set_preferred_scale(scale);
            });
        });
    }

    #[allow(dead_code)]
    pub(crate) fn has_active_idle_inhibitor(&self) -> bool {
        if self.config.layout.idle_inhibit_when_fullscreen
            && self
                .space
                .outputs()
                .any(|output| self.fullscreen_window(output).is_some())
        {
            return true;
        }
        for surface in &self.idle_inhibitors {
            if !surface.alive() {
                continue;
            }
            if self.config.layout.idle_inhibit_ignore_visible {
                return true;
            }
            let mut root = surface.clone();
            while let Some(parent) = get_parent(&root) {
                root = parent;
            }
            let visible = self.windows.iter().any(|entry| {
                entry.mapped
                    && !entry.minimized()
                    && entry
                        .window
                        .toplevel()
                        .is_some_and(|t| t.wl_surface() == &root)
                    && entry
                        .output_name
                        .as_deref()
                        .is_some_and(|name| self.view_for(name).intersects(entry.tags))
            });
            if visible {
                return true;
            }
        }
        false
    }

    pub(crate) fn activate_surface(&mut self, surface: &WlSurface) {
        if !self.config.layout.focus_on_activate {
            return;
        }
        let mut root = surface.clone();
        while let Some(parent) = get_parent(&root) {
            root = parent;
        }
        let Some(index) = self.windows.iter().position(|entry| {
            entry.mapped
                && entry
                    .window
                    .toplevel()
                    .is_some_and(|t| t.wl_surface() == &root)
        }) else {
            return;
        };
        if self.windows[index].minimized()
            && let Some(name) = self.windows[index]
                .output_name
                .clone()
                .or_else(|| self.active_output_name())
        {
            let target_view = self.view_for(&name);
            self.place_scratchpad(index, &name, target_view, false);
            return;
        }
        let owner = self.windows[index].output_name.clone();
        let tags = self.windows[index].tags;
        let window = self.windows[index].window.clone();
        if let Some(name) = owner {
            self.output_states.set_active(name.clone());
            let view = self.view_for(&name);
            if !view.intersects(tags) {
                self.output_states
                    .set_view(Some(&name), TagSet::single(tags.first()), false);
                self.relayout();
            }
        }
        self.focus(Some(window));
    }

    pub(crate) fn relayout(&mut self) {
        self.decoration_commit.increment();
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
        self.decoration_commit.increment();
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

    pub(crate) fn adjust_gaps(
        &mut self,
        oh_delta: i32,
        ov_delta: i32,
        ih_delta: i32,
        iv_delta: i32,
    ) {
        let state = self.active_state_mut();
        state.gaps.0 = (state.gaps.0.saturating_add(oh_delta)).clamp(0, 1000);
        state.gaps.1 = (state.gaps.1.saturating_add(ov_delta)).clamp(0, 1000);
        state.gaps.2 = (state.gaps.2.saturating_add(ih_delta)).clamp(0, 1000);
        state.gaps.3 = (state.gaps.3.saturating_add(iv_delta)).clamp(0, 1000);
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

    pub(crate) fn focus_window_under_pointer_sloppy(&mut self, point: Point<f64, Logical>) {
        if !self.config.layout.sloppy_focus || self.exclusive_panel_focus().is_some() {
            return;
        }
        if let Some(PointerFocus::Window(window)) =
            self.pointer_target(point).map(|target| target.focus)
            && self.focused() != Some(&window)
        {
            self.focus(Some(window));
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

pub(crate) fn window_identifiers(window: &Window) -> (Option<String>, Option<String>) {
    if let Some(toplevel) = window.toplevel() {
        return smithay::wayland::compositor::with_states(toplevel.wl_surface(), |states| {
            states
                .data_map
                .get::<smithay::wayland::shell::xdg::XdgToplevelSurfaceData>()
                .and_then(|data| data.lock().ok())
                .map(|attrs| (attrs.app_id.clone(), attrs.title.clone()))
                .unwrap_or_default()
        });
    }
    #[cfg(feature = "xwayland")]
    if let Some(surface) = window.x11_surface() {
        let class = surface.class();
        let title = surface.title();
        return (
            (!class.is_empty()).then_some(class),
            (!title.is_empty()).then_some(title),
        );
    }
    (None, None)
}

fn window_label(window: &Window) -> String {
    let (app_id, title) = window_identifiers(window);
    if let Some(t) = title.filter(|s| !s.is_empty()) {
        return t;
    }
    if let Some(a) = app_id.filter(|s| !s.is_empty()) {
        return a;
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
