use super::{Desktop, ToplevelSurface, WlSurface};
use smithay::{
    reexports::wayland_protocols::xdg::decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode,
    wayland::{
        compositor::with_states,
        fractional_scale::{FractionalScaleHandler, with_fractional_scale},
        shell::xdg::decoration::XdgDecorationHandler,
    },
};

#[derive(Default)]
struct RequestedMode(std::cell::Cell<Option<Mode>>);

impl Desktop {
    pub(crate) fn update_decoration(&self, top: &ToplevelSurface) {
        let requested = with_states(top.wl_surface(), |data| {
            data.data_map.get::<RequestedMode>().map(|m| m.0.get())
        });
        if let Some(mode) = requested {
            let mode = mode
                .filter(|_| self.permits_csd(top.wl_surface()))
                .unwrap_or(Mode::ServerSide);
            top.with_pending_state(|s| s.decoration_mode = Some(mode));
        }
    }
    fn negotiate_decoration(&self, top: ToplevelSurface, mode: Option<Mode>) {
        with_states(top.wl_surface(), |data| {
            data.data_map
                .get_or_insert(RequestedMode::default)
                .0
                .set(mode)
        });
        self.update_decoration(&top);
        if top.is_initial_configure_sent() {
            top.send_configure();
        }
    }
}
impl XdgDecorationHandler for Desktop {
    fn new_decoration(&mut self, top: ToplevelSurface) {
        self.negotiate_decoration(top, None);
    }
    fn request_mode(&mut self, top: ToplevelSurface, mode: Mode) {
        self.negotiate_decoration(top, Some(mode));
    }
    fn unset_mode(&mut self, top: ToplevelSurface) {
        self.negotiate_decoration(top, None);
    }
}

impl FractionalScaleHandler for Desktop {
    fn new_fractional_scale(&mut self, surface: WlSurface) {
        let scale = self
            .layers
            .geometry(&surface)
            .map(|(out, _)| out)
            .or_else(|| {
                self.space
                    .outputs()
                    .find(|out| Some(out.name()) == self.active_output_name())
            })
            .or_else(|| self.space.outputs().next())
            .map_or(1., |out| out.current_scale().fractional_scale());
        with_states(&surface, |states| {
            with_fractional_scale(states, |s| {
                if s.preferred_scale().is_none() {
                    s.set_preferred_scale(scale);
                }
            })
        });
    }
}

smithay::delegate_fractional_scale!(Desktop);
smithay::delegate_xdg_decoration!(Desktop);
