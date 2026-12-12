use std::os::unix::net::UnixStream;

#[cfg(test)]
mod clipboard_tests;
mod constraints;
pub(crate) mod idle;
pub(crate) mod lock;
mod surface_preferences;

use smithay::{
    backend::{
        allocator::dmabuf::Dmabuf,
        renderer::utils::{on_commit_buffer_handler, with_renderer_surface_state},
    },
    delegate_compositor, delegate_data_control, delegate_data_device, delegate_dmabuf,
    delegate_ext_data_control, delegate_output, delegate_relative_pointer, delegate_seat,
    delegate_shm, delegate_viewporter, delegate_xdg_shell,
    desktop::{PopupKind, find_popup_root_surface, get_popup_toplevel_coords},
    input::{Seat, SeatHandler, SeatState, pointer::CursorImageStatus},
    reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::ResizeEdge,
    reexports::wayland_server::{
        Client, Resource,
        backend::ClientData,
        protocol::{
            wl_buffer::WlBuffer, wl_output::WlOutput, wl_seat::WlSeat, wl_surface::WlSurface,
        },
    },
    utils::Serial,
    wayland::{
        buffer::BufferHandler,
        compositor::{
            CompositorClientState, CompositorHandler, CompositorState, get_parent,
            is_sync_subsurface,
        },
        dmabuf::{DmabufGlobal, DmabufHandler, DmabufState, ImportNotifier},
        output::OutputHandler,
        selection::{
            SelectionHandler,
            data_device::{
                ClientDndGrabHandler, DataDeviceHandler, DataDeviceState, ServerDndGrabHandler,
                set_data_device_focus,
            },
            ext_data_control, wlr_data_control,
        },
        shell::xdg::{
            PopupSurface, PositionerState, ToplevelSurface, XdgShellHandler, XdgShellState,
        },
        shm::{ShmHandler, ShmState},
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
    can_manage_clipboard: bool,
}

impl ClientState {
    pub(crate) fn for_connection(stream: &UnixStream) -> Self {
        Self {
            can_manage_clipboard: rustix::net::sockopt::socket_peercred(stream)
                .is_ok_and(|credentials| credentials.uid == rustix::process::geteuid()),
            ..Self::default()
        }
    }

    pub(crate) fn can_manage_clipboard(client: &Client) -> bool {
        client
            .get_data::<Self>()
            .is_some_and(|state| state.can_manage_clipboard)
    }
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
        if self.session_lock.active() {
            self.focus_locker();
        }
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

    fn title_changed(&mut self, surface: ToplevelSurface) {
        self.update_xdg_toplevel_metadata(&surface);
    }

    fn app_id_changed(&mut self, surface: ToplevelSurface) {
        self.update_xdg_toplevel_metadata(&surface);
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
            .filter(|_| !self.session_lock.active())
            .and_then(KeyboardFocus::surface)
            .and_then(|surface| self.display.get_client(surface.id()).ok());
        smithay::wayland::selection::primary_selection::set_primary_focus(
            &self.display,
            seat,
            client.clone(),
        );
        set_data_device_focus(&self.display, seat, client);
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

impl ext_data_control::DataControlHandler for Desktop {
    fn data_control_state(&self) -> &ext_data_control::DataControlState {
        &self.ext_data_control
    }
}

impl wlr_data_control::DataControlHandler for Desktop {
    fn data_control_state(&self) -> &wlr_data_control::DataControlState {
        &self.wlr_data_control
    }
}

impl ClientDndGrabHandler for Desktop {}
impl ServerDndGrabHandler for Desktop {}
impl OutputHandler for Desktop {}

delegate_compositor!(Desktop);
delegate_shm!(Desktop);
delegate_dmabuf!(Desktop);
delegate_xdg_shell!(Desktop);
delegate_seat!(Desktop);
delegate_data_device!(Desktop);
delegate_ext_data_control!(Desktop);
delegate_data_control!(Desktop);
delegate_output!(Desktop);
delegate_viewporter!(Desktop);
delegate_relative_pointer!(Desktop);

impl smithay::wayland::selection::primary_selection::PrimarySelectionHandler for Desktop {
    fn primary_selection_state(
        &self,
    ) -> &smithay::wayland::selection::primary_selection::PrimarySelectionState {
        &self.primary
    }
}

smithay::delegate_primary_selection!(Desktop);
smithay::delegate_text_input_manager!(Desktop);
