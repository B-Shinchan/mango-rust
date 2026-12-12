use smithay::{
    backend::{
        allocator::dmabuf::Dmabuf,
        renderer::utils::{on_commit_buffer_handler, with_renderer_surface_state},
    },
    delegate_compositor, delegate_cursor_shape, delegate_data_control, delegate_data_device,
    delegate_dmabuf, delegate_fractional_scale, delegate_idle_inhibit, delegate_output,
    delegate_pointer_constraints, delegate_primary_selection, delegate_relative_pointer,
    delegate_seat, delegate_shm, delegate_single_pixel_buffer, delegate_viewporter,
    delegate_xdg_activation, delegate_xdg_decoration, delegate_xdg_shell,
    desktop::{PopupKind, find_popup_root_surface, get_popup_toplevel_coords},
    input::{
        Seat, SeatHandler, SeatState,
        pointer::{CursorImageStatus, PointerHandle},
    },
    reexports::wayland_protocols::xdg::{
        decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode as DecorationMode,
        shell::server::xdg_toplevel::ResizeEdge,
    },
    reexports::wayland_server::{
        Client, Resource,
        backend::ClientData,
        protocol::{
            wl_buffer::WlBuffer, wl_output::WlOutput, wl_seat::WlSeat, wl_surface::WlSurface,
        },
    },
    utils::{IsAlive, Logical, Point, Serial},
    wayland::{
        buffer::BufferHandler,
        compositor::{
            CompositorClientState, CompositorHandler, CompositorState, get_parent,
            is_sync_subsurface,
        },
        dmabuf::{DmabufGlobal, DmabufHandler, DmabufState, ImportNotifier},
        fractional_scale::FractionalScaleHandler,
        idle_inhibit::IdleInhibitHandler,
        output::OutputHandler,
        pointer_constraints::{PointerConstraintsHandler, with_pointer_constraint},
        selection::{
            SelectionHandler,
            data_device::{
                ClientDndGrabHandler, DataDeviceHandler, DataDeviceState, ServerDndGrabHandler,
                set_data_device_focus,
            },
            primary_selection::{
                PrimarySelectionHandler, PrimarySelectionState, set_primary_focus,
            },
            wlr_data_control::{DataControlHandler, DataControlState},
        },
        shell::xdg::{
            PopupSurface, PositionerState, ToplevelSurface, XdgShellHandler, XdgShellState,
            decoration::XdgDecorationHandler,
        },
        shm::{ShmHandler, ShmState},
        tablet_manager::TabletSeatHandler,
        xdg_activation::{
            XdgActivationHandler, XdgActivationState, XdgActivationToken, XdgActivationTokenData,
        },
    },
};

use crate::{
    desktop::Desktop,
    keyboard_focus::KeyboardFocus,
    window_state::{DragOperation, Presentation},
};

#[derive(Default)]
pub(crate) struct ClientState {
    compositor: CompositorClientState,
}

impl ClientData for ClientState {}

impl CompositorHandler for Desktop {
    fn compositor_state(&mut self) -> &mut CompositorState {
        &mut self.compositor
    }

    fn client_compositor_state<'a>(&self, client: &'a Client) -> &'a CompositorClientState {
        #[cfg(feature = "xwayland")]
        if let Some(data) = client.get_data::<smithay::xwayland::XWaylandClientData>() {
            return &data.compositor_state;
        }
        &client
            .get_data::<ClientState>()
            .expect("client state")
            .compositor
    }

    fn commit(&mut self, surface: &WlSurface) {
        on_commit_buffer_handler::<Self>(surface);
        self.popups.commit(surface);
        if !is_sync_subsurface(surface) {
            let mut root = surface.clone();
            while let Some(parent) = get_parent(&root) {
                root = parent;
            }
            let root_commit = &root == surface;
            let buffered = root_commit
                && with_renderer_surface_state(surface, |state| state.buffer().is_some())
                    .unwrap_or(false);
            if root_commit && self.layers.commit(&root, buffered) {
                self.relayout();
            }
            self.update_window(&root, root_commit, buffered);
            self.update_surface_fractional_scale(surface);
            if let Some(popup) = self.popups.find_popup(&root)
                && let Ok(parent) = find_popup_root_surface(&popup)
            {
                self.layers.refresh_output_membership(&parent);
            } else {
                self.layers.refresh_output_membership(&root);
            }
        }

        if let Some(PopupKind::Xdg(popup)) = self.popups.find_popup(surface)
            && !popup.is_initial_configure_sent()
            && let Err(error) = popup.send_configure()
        {
            eprintln!("mango-rust: could not configure popup: {error}");
        }
    }
}

impl BufferHandler for Desktop {
    fn buffer_destroyed(&mut self, _buffer: &WlBuffer) {}
}

impl ShmHandler for Desktop {
    fn shm_state(&self) -> &ShmState {
        &self.shm
    }
}

impl XdgShellHandler for Desktop {
    fn xdg_shell_state(&mut self) -> &mut XdgShellState {
        &mut self.xdg_shell
    }

    fn new_toplevel(&mut self, surface: ToplevelSurface) {
        self.add_window(surface);
    }

    fn toplevel_destroyed(&mut self, surface: ToplevelSurface) {
        self.remove_window(surface.wl_surface());
    }

    fn fullscreen_request(&mut self, surface: ToplevelSurface, output: Option<WlOutput>) {
        let output = output
            .as_ref()
            .and_then(smithay::output::Output::from_resource);
        self.request_presentation(&surface, Presentation::Fullscreen, true, output);
    }

    fn unfullscreen_request(&mut self, surface: ToplevelSurface) {
        self.request_presentation(&surface, Presentation::Fullscreen, false, None);
    }

    fn maximize_request(&mut self, surface: ToplevelSurface) {
        self.request_presentation(&surface, Presentation::Maximized, true, None);
    }

    fn unmaximize_request(&mut self, surface: ToplevelSurface) {
        self.request_presentation(&surface, Presentation::Maximized, false, None);
    }

    fn minimize_request(&mut self, surface: ToplevelSurface) {
        self.minimize_toplevel(&surface);
    }

    fn move_request(&mut self, surface: ToplevelSurface, seat: WlSeat, serial: Serial) {
        self.start_window_drag(&surface, &seat, serial, DragOperation::Move);
    }

    fn resize_request(
        &mut self,
        surface: ToplevelSurface,
        seat: WlSeat,
        serial: Serial,
        edges: ResizeEdge,
    ) {
        if edges != ResizeEdge::None {
            self.start_window_drag(&surface, &seat, serial, DragOperation::Resize(edges));
        }
    }

    fn new_popup(&mut self, surface: PopupSurface, positioner: PositionerState) {
        self.position_popup(&surface, positioner);
        if let Err(error) = self.popups.track_popup(PopupKind::Xdg(surface)) {
            eprintln!("mango-rust: could not track popup: {error:?}");
        }
    }

    fn reposition_request(
        &mut self,
        surface: PopupSurface,
        positioner: PositionerState,
        token: u32,
    ) {
        self.position_popup(&surface, positioner);
        surface.send_repositioned(token);
    }

    fn grab(&mut self, _surface: PopupSurface, _seat: WlSeat, _serial: Serial) {}
}

impl XdgDecorationHandler for Desktop {
    fn new_decoration(&mut self, toplevel: ToplevelSurface) {
        let mode = if self.window_allows_csd(&toplevel) {
            DecorationMode::ClientSide
        } else {
            DecorationMode::ServerSide
        };
        toplevel.with_pending_state(|state| {
            state.decoration_mode = Some(mode);
        });
    }

    fn request_mode(&mut self, toplevel: ToplevelSurface, mode: DecorationMode) {
        let chosen = if mode == DecorationMode::ClientSide && self.window_allows_csd(&toplevel) {
            DecorationMode::ClientSide
        } else {
            DecorationMode::ServerSide
        };
        toplevel.with_pending_state(|state| {
            state.decoration_mode = Some(chosen);
        });
        if toplevel.is_initial_configure_sent() {
            toplevel.send_configure();
        }
    }

    fn unset_mode(&mut self, toplevel: ToplevelSurface) {
        toplevel.with_pending_state(|state| {
            state.decoration_mode = Some(DecorationMode::ServerSide);
        });
        if toplevel.is_initial_configure_sent() {
            toplevel.send_configure();
        }
    }
}

impl Desktop {
    pub(crate) fn position_popup(&self, surface: &PopupSurface, positioner: PositionerState) {
        let popup = PopupKind::Xdg(surface.clone());
        let bounds = find_popup_root_surface(&popup).ok().and_then(|root| {
            if let Some((output, geometry)) = self.layers.geometry(&root) {
                let mut bounds = self.space.output_geometry(output)?;
                bounds.loc -= geometry.loc + get_popup_toplevel_coords(&popup);
                return Some(bounds);
            }
            let window = self.space.elements().find(|window| {
                window
                    .toplevel()
                    .is_some_and(|toplevel| toplevel.wl_surface() == &root)
            })?;
            let window_bounds = self.space.element_geometry(window)?;
            let mut output_bounds = self.space.output_geometry(self.space.outputs().next()?)?;
            output_bounds.loc -= window_bounds.loc + get_popup_toplevel_coords(&popup);
            Some(output_bounds)
        });
        surface.with_pending_state(|state| {
            state.positioner = positioner;
            state.geometry = bounds.map_or_else(
                || positioner.get_geometry(),
                |bounds| positioner.get_unconstrained_geometry(bounds),
            );
        });
    }
}

impl SeatHandler for Desktop {
    type KeyboardFocus = KeyboardFocus;
    type PointerFocus = WlSurface;
    type TouchFocus = WlSurface;

    fn seat_state(&mut self) -> &mut SeatState<Self> {
        &mut self.seat_state
    }

    fn focus_changed(&mut self, seat: &Seat<Self>, focused: Option<&KeyboardFocus>) {
        let client = focused
            .and_then(KeyboardFocus::surface)
            .and_then(|surface| self.display.get_client(surface.id()).ok());
        set_data_device_focus(&self.display, seat, client.clone());
        set_primary_focus(&self.display, seat, client);
    }

    fn cursor_image(&mut self, _seat: &Seat<Self>, image: CursorImageStatus) {
        self.cursor_status = image;
    }
}

impl DmabufHandler for Desktop {
    fn dmabuf_state(&mut self) -> &mut DmabufState {
        &mut self.dmabuf_state
    }

    fn dmabuf_imported(
        &mut self,
        _global: &DmabufGlobal,
        dmabuf: Dmabuf,
        notifier: ImportNotifier,
    ) {
        let accepted = match &mut self.dmabuf_validator {
            Some(validate) => validate(&dmabuf),
            None => true,
        };
        if accepted {
            let _ = notifier.successful::<Self>();
        } else {
            notifier.failed();
        }
    }
}

impl SelectionHandler for Desktop {
    type SelectionUserData = ();
}

impl DataDeviceHandler for Desktop {
    fn data_device_state(&self) -> &DataDeviceState {
        &self.data_device
    }
}

impl PrimarySelectionHandler for Desktop {
    fn primary_selection_state(&self) -> &PrimarySelectionState {
        &self.primary_selection
    }
}

impl DataControlHandler for Desktop {
    fn data_control_state(&self) -> &DataControlState {
        &self.data_control
    }
}

impl IdleInhibitHandler for Desktop {
    fn inhibit(&mut self, surface: WlSurface) {
        self.idle_inhibitors.retain(IsAlive::alive);
        if !self.idle_inhibitors.contains(&surface) {
            self.idle_inhibitors.push(surface);
        }
    }

    fn uninhibit(&mut self, surface: WlSurface) {
        self.idle_inhibitors
            .retain(|existing| existing != &surface && existing.alive());
    }
}

impl FractionalScaleHandler for Desktop {
    fn new_fractional_scale(&mut self, surface: WlSurface) {
        self.update_surface_fractional_scale(&surface);
    }
}

impl XdgActivationHandler for Desktop {
    fn activation_state(&mut self) -> &mut XdgActivationState {
        &mut self.xdg_activation
    }

    fn request_activation(
        &mut self,
        _token: XdgActivationToken,
        token_data: XdgActivationTokenData,
        surface: WlSurface,
    ) {
        if token_data.timestamp.elapsed().as_secs() < 10 {
            self.activate_surface(&surface);
        }
    }
}

impl PointerConstraintsHandler for Desktop {
    fn new_constraint(&mut self, surface: &WlSurface, pointer: &PointerHandle<Self>) {
        let pointer_focused = pointer
            .current_focus()
            .is_some_and(|focused| &focused == surface);
        if pointer_focused {
            with_pointer_constraint(surface, pointer, |constraint| {
                if let Some(constraint) = constraint
                    && !constraint.is_active()
                {
                    constraint.activate();
                }
            });
        }
    }

    fn cursor_position_hint(
        &mut self,
        _surface: &WlSurface,
        _pointer: &PointerHandle<Self>,
        _location: Point<f64, Logical>,
    ) {
    }
}

impl ClientDndGrabHandler for Desktop {}
impl ServerDndGrabHandler for Desktop {}
impl OutputHandler for Desktop {}
impl TabletSeatHandler for Desktop {}

delegate_compositor!(Desktop);
delegate_shm!(Desktop);
delegate_dmabuf!(Desktop);
delegate_xdg_shell!(Desktop);
delegate_xdg_decoration!(Desktop);
delegate_seat!(Desktop);
delegate_data_device!(Desktop);
delegate_primary_selection!(Desktop);
delegate_data_control!(Desktop);
delegate_output!(Desktop);
delegate_viewporter!(Desktop);
delegate_relative_pointer!(Desktop);
delegate_idle_inhibit!(Desktop);
delegate_fractional_scale!(Desktop);
delegate_xdg_activation!(Desktop);
delegate_pointer_constraints!(Desktop);
delegate_cursor_shape!(Desktop);
delegate_single_pixel_buffer!(Desktop);
