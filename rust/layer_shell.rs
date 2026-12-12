use std::time::Duration;

use smithay::{
    backend::renderer::{
        ImportAll, Renderer,
        element::{
            Kind,
            surface::{WaylandSurfaceRenderElement, render_elements_from_surface_tree},
        },
    },
    delegate_layer_shell,
    desktop::{LayerSurface, PopupManager, WindowSurfaceType},
    output::Output,
    reexports::wayland_server::{
        DisplayHandle,
        protocol::{wl_output::WlOutput, wl_surface::WlSurface},
    },
    utils::{Logical, Point, Rectangle, Scale},
    wayland::{
        compositor::with_states,
        shell::{
            wlr_layer::{
                Anchor, ExclusiveZone, KeyboardInteractivity, Layer,
                LayerSurface as ProtocolSurface, LayerSurfaceCachedState, LayerSurfaceData,
                WlrLayerShellHandler, WlrLayerShellState,
            },
            xdg::PopupSurface,
        },
    },
};

use crate::desktop::Desktop;

type Geometry = Rectangle<i32, Logical>;
const FRONT_TO_BACK: [Layer; 4] = [Layer::Overlay, Layer::Top, Layer::Bottom, Layer::Background];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum LayerPass {
    Above,
    Below,
    Overlay,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mapping {
    New,
    InitialCommit,
    Configured,
    Mapped,
}

struct Panel {
    output: Output,
    surface: LayerSurface,
    initial_layer: Layer,
    state: LayerSurfaceCachedState,
    mapping: Mapping,
    geometry: Geometry,
}

impl Panel {
    fn mapped(&self) -> bool {
        self.mapping == Mapping::Mapped && self.surface.layer_surface().alive()
    }

    fn update_output_membership(&self, enter: bool) {
        self.surface.with_surfaces(|surface, states| {
            if enter {
                smithay::wayland::fractional_scale::with_fractional_scale(states, |s| {
                    s.set_preferred_scale(self.output.current_scale().fractional_scale())
                });
                self.output.enter(surface);
            } else {
                self.output.leave(surface);
            }
        });
    }
}

pub(crate) struct LayerShell {
    protocol: WlrLayerShellState,
    panels: Vec<Panel>,
}

impl LayerShell {
    pub(crate) fn new(display: &DisplayHandle) -> Self {
        Self {
            protocol: WlrLayerShellState::new::<Desktop>(display),
            panels: Vec::new(),
        }
    }

    pub(crate) fn commit(&mut self, surface: &WlSurface, buffered: bool) -> bool {
        let Some(panel) = self
            .panels
            .iter_mut()
            .find(|panel| panel.surface.wl_surface() == surface)
        else {
            return false;
        };
        if buffered && !panel.surface.layer_surface().ensure_configured() {
            return false;
        }
        let was_mapped = panel.mapping == Mapping::Mapped;
        let previous = panel.state;
        panel.state = panel.surface.cached_state();
        panel.mapping = if buffered {
            Mapping::Mapped
        } else if was_mapped {
            Mapping::New
        } else if panel.mapping == Mapping::New {
            Mapping::InitialCommit
        } else {
            Mapping::Configured
        };
        if was_mapped && !buffered {
            panel.update_output_membership(false);
            with_states(surface, |states| {
                let reset = LayerSurfaceCachedState {
                    layer: panel.initial_layer,
                    ..Default::default()
                };
                let mut cached = states.cached_state.get::<LayerSurfaceCachedState>();
                *cached.current() = reset;
                *cached.pending() = reset;
                if let Some(data) = states.data_map.get::<LayerSurfaceData>() {
                    let mut attributes = data.lock().unwrap();
                    attributes.configured = false;
                    attributes.configure_serial = None;
                    attributes.initial_configure_sent = false;
                    attributes.last_acked = None;
                }
            });
        }
        !buffered
            || !was_mapped
            || previous.size != panel.state.size
            || previous.layer != panel.state.layer
            || previous.anchor != panel.state.anchor
            || previous.exclusive_zone != panel.state.exclusive_zone
            || previous.keyboard_interactivity != panel.state.keyboard_interactivity
            || margin_values(previous) != margin_values(panel.state)
    }

    pub(crate) fn refresh_output_membership(&self, root: &WlSurface) {
        if let Some(panel) = self
            .panels
            .iter()
            .find(|panel| panel.mapped() && panel.surface.wl_surface() == root)
        {
            panel.update_output_membership(true);
        }
    }

    pub(crate) fn remove_output(&mut self, output: &Output) {
        self.panels.retain(|panel| {
            if &panel.output != output {
                return true;
            }
            panel.update_output_membership(false);
            panel.surface.layer_surface().send_close();
            false
        });
    }

    pub(crate) fn arrange(&mut self, output: &Output, full: Geometry) -> Geometry {
        let mut available = full;
        // Configure reserving surfaces first, then place the others in the remaining area.
        for exclusive in [true, false] {
            for layer in FRONT_TO_BACK {
                for panel in self.panels.iter_mut().rev().filter(|panel| {
                    &panel.output == output
                        && panel.mapping != Mapping::New
                        && panel.surface.layer_surface().alive()
                        && panel.state.layer == layer
                        && reservation(panel.state).is_some() == exclusive
                }) {
                    let bounds = if panel.state.exclusive_zone == ExclusiveZone::DontCare {
                        full
                    } else {
                        available
                    };
                    panel.geometry = layer_geometry(bounds, panel.state);
                    let surface = panel.surface.layer_surface();
                    surface.with_pending_state(|state| state.size = Some(panel.geometry.size));
                    if panel.mapping == Mapping::InitialCommit {
                        surface.send_configure();
                        panel.mapping = Mapping::Configured;
                    } else {
                        surface.send_pending_configure();
                    }
                    // A client awaiting its first buffer does not reserve space.
                    if exclusive && panel.mapped() {
                        reserve_space(&mut available, panel.state);
                    }
                }
            }
        }
        available
    }

    pub(crate) fn geometry(&self, root: &WlSurface) -> Option<(&Output, Geometry)> {
        self.panels
            .iter()
            .find(|panel| panel.mapped() && panel.surface.wl_surface() == root)
            .map(|panel| (&panel.output, panel.geometry))
    }

    fn front_to_back<'a>(&'a self, output: &'a Output) -> impl Iterator<Item = &'a Panel> {
        FRONT_TO_BACK.into_iter().flat_map(move |layer| {
            self.panels.iter().rev().filter(move |panel| {
                &panel.output == output && panel.mapped() && panel.state.layer == layer
            })
        })
    }

    pub(crate) fn mapped_layers<'a>(
        &'a self,
        output: &'a Output,
    ) -> impl Iterator<Item = (&'static str, &'a str)> {
        FRONT_TO_BACK.into_iter().rev().flat_map(move |layer| {
            let name = match layer {
                Layer::Background => "background",
                Layer::Bottom => "bottom",
                Layer::Top => "top",
                Layer::Overlay => "overlay",
            };
            self.panels
                .iter()
                .rev()
                .filter(move |panel| {
                    &panel.output == output && panel.state.layer == layer && panel.mapped()
                })
                .map(move |panel| (name, panel.surface.namespace()))
        })
    }

    pub(crate) fn exclusive_focus(&self, output: &Output, overlay_only: bool) -> Option<WlSurface> {
        self.front_to_back(output)
            .find(|panel| {
                panel.state.layer != Layer::Background
                    && (!overlay_only || panel.state.layer == Layer::Overlay)
                    && panel.state.keyboard_interactivity == KeyboardInteractivity::Exclusive
            })
            .map(|panel| panel.surface.wl_surface().clone())
    }

    pub(crate) fn panel_under(
        &self,
        output: &Output,
        point: Point<f64, Logical>,
        pass: LayerPass,
    ) -> Option<(WlSurface, Point<f64, Logical>, Option<WlSurface>)> {
        self.front_to_back(output).find_map(|panel| {
            let kinds = match (pass, panel.is_upper()) {
                (LayerPass::Above, true) => WindowSurfaceType::ALL,
                (LayerPass::Above, false) => {
                    WindowSurfaceType::POPUP | WindowSurfaceType::SUBSURFACE
                }
                (LayerPass::Below, false) => {
                    WindowSurfaceType::TOPLEVEL | WindowSurfaceType::SUBSURFACE
                }
                (LayerPass::Overlay, _) if panel.state.layer == Layer::Overlay => {
                    WindowSurfaceType::ALL
                }
                _ => return None,
            };
            let origin = panel.geometry.loc.to_f64();
            let (surface, offset) = panel.surface.surface_under(point - origin, kinds)?;
            let focus = panel
                .surface
                .can_receive_keyboard_focus()
                .then(|| panel.surface.wl_surface().clone());
            Some((surface, origin + offset.to_f64(), focus))
        })
    }

    pub(crate) fn can_keep_focus(
        &self,
        output: &Output,
        surface: &WlSurface,
        overlay_only: bool,
    ) -> bool {
        self.panels.iter().any(|panel| {
            &panel.output == output
                && panel.mapped()
                && (!overlay_only || panel.state.layer == Layer::Overlay)
                && panel.surface.wl_surface() == surface
                && panel.surface.can_receive_keyboard_focus()
        })
    }

    pub(crate) fn send_frames(&self, output: &Output, elapsed: Duration) {
        for panel in self.front_to_back(output) {
            panel
                .surface
                .send_frame(output, elapsed, Some(Duration::ZERO), |_, _| {
                    Some(output.clone())
                });
        }
    }

    pub(crate) fn render_elements<R: Renderer + ImportAll>(
        &self,
        renderer: &mut R,
        output: &Output,
        output_origin: Point<i32, Logical>,
        pass: LayerPass,
    ) -> Vec<WaylandSurfaceRenderElement<R>>
    where
        R::TextureId: Clone + 'static,
    {
        let scale = Scale::from(output.current_scale().fractional_scale());
        let mut elements = Vec::new();
        for panel in self.front_to_back(output) {
            if pass == LayerPass::Overlay && panel.state.layer != Layer::Overlay {
                continue;
            }
            let above_windows = pass != LayerPass::Below;
            let surface = panel.surface.wl_surface();
            let origin = panel.geometry.loc - output_origin;
            // Menus from the bottom and background layers also appear above windows.
            if above_windows {
                for (popup, offset) in PopupManager::popups_for_surface(surface) {
                    let location = origin + offset - popup.geometry().loc;
                    elements.extend(render_elements_from_surface_tree::<
                        R,
                        WaylandSurfaceRenderElement<R>,
                    >(
                        renderer,
                        popup.wl_surface(),
                        location.to_physical_precise_round(scale),
                        scale,
                        1.0,
                        Kind::Unspecified,
                    ));
                }
            }
            if panel.is_upper() == above_windows {
                elements.extend(render_elements_from_surface_tree::<
                    R,
                    WaylandSurfaceRenderElement<R>,
                >(
                    renderer,
                    surface,
                    origin.to_physical_precise_round(scale),
                    scale,
                    1.0,
                    Kind::Unspecified,
                ));
            }
        }
        elements
    }
}

#[cfg(test)]
mod tests;

impl Panel {
    fn is_upper(&self) -> bool {
        matches!(self.state.layer, Layer::Top | Layer::Overlay)
    }
}

impl WlrLayerShellHandler for Desktop {
    fn shell_state(&mut self) -> &mut WlrLayerShellState {
        &mut self.layers.protocol
    }

    fn new_layer_surface(
        &mut self,
        surface: ProtocolSurface,
        output: Option<WlOutput>,
        layer: Layer,
        namespace: String,
    ) {
        let output = match output {
            Some(output) => Output::from_resource(&output)
                .filter(|output| self.space.output_geometry(output).is_some()),
            None => {
                let active = self.active_output_name();
                self.space
                    .outputs()
                    .find(|output| Some(output.name()) == active)
                    .cloned()
            }
        };
        let Some(output) = output else {
            surface.send_close();
            return;
        };
        self.layers.panels.push(Panel {
            output,
            surface: LayerSurface::new(surface, namespace),
            initial_layer: layer,
            state: LayerSurfaceCachedState::default(),
            mapping: Mapping::New,
            geometry: Geometry::default(),
        });
    }

    fn new_popup(&mut self, _parent: ProtocolSurface, popup: PopupSurface) {
        let positioner = popup.with_pending_state(|state| state.positioner);
        self.position_popup(&popup, positioner);
    }

    fn layer_destroyed(&mut self, surface: ProtocolSurface) {
        if let Some(index) = self
            .layers
            .panels
            .iter()
            .position(|panel| panel.surface.layer_surface() == &surface)
        {
            let panel = self.layers.panels.remove(index);
            panel.update_output_membership(false);
            self.relayout();
        }
    }
}

delegate_layer_shell!(Desktop);

fn margin_values(state: LayerSurfaceCachedState) -> [i32; 4] {
    [
        state.margin.top,
        state.margin.right,
        state.margin.bottom,
        state.margin.left,
    ]
}

fn layer_geometry(bounds: Geometry, state: LayerSurfaceCachedState) -> Geometry {
    let axis =
        |origin: i32, span: i32, requested: i32, start, end, start_margin: i32, end_margin: i32| {
            let available = i64::from(span) - i64::from(start_margin) - i64::from(end_margin);
            let size = if requested == 0 {
                available
            } else {
                i64::from(requested)
            };
            let size = size.clamp(1, i64::from(i32::MAX)) as i32;
            let remaining = available - i64::from(size);
            let offset = match (start, end) {
                (true, false) => 0,
                (false, true) => remaining,
                _ => remaining / 2,
            };
            let position = i64::from(origin) + i64::from(start_margin) + offset;
            (
                position.clamp(i64::from(i32::MIN), i64::from(i32::MAX - size)) as i32,
                size,
            )
        };
    let [top, right, bottom, left] = margin_values(state);
    let anchor = state.anchor;
    let left_anchor = anchor.contains(Anchor::LEFT);
    let right_anchor = anchor.contains(Anchor::RIGHT);
    let top_anchor = anchor.contains(Anchor::TOP);
    let bottom_anchor = anchor.contains(Anchor::BOTTOM);
    let (x, w) = axis(
        bounds.loc.x,
        bounds.size.w,
        state.size.w,
        left_anchor,
        right_anchor,
        if left_anchor { left } else { 0 },
        if right_anchor { right } else { 0 },
    );
    let (y, h) = axis(
        bounds.loc.y,
        bounds.size.h,
        state.size.h,
        top_anchor,
        bottom_anchor,
        if top_anchor { top } else { 0 },
        if bottom_anchor { bottom } else { 0 },
    );
    Geometry::new((x, y).into(), (w, h).into())
}

fn reservation(state: LayerSurfaceCachedState) -> Option<(Anchor, i64)> {
    let ExclusiveZone::Exclusive(amount) = state.exclusive_zone else {
        return None;
    };
    [Anchor::TOP, Anchor::RIGHT, Anchor::BOTTOM, Anchor::LEFT]
        .into_iter()
        .zip(margin_values(state))
        .find(|&(edge, _)| {
            let perpendicular = if edge.intersects(Anchor::TOP | Anchor::BOTTOM) {
                Anchor::LEFT | Anchor::RIGHT
            } else {
                Anchor::TOP | Anchor::BOTTOM
            };
            state.anchor == edge || state.anchor == edge | perpendicular
        })
        .map(|(edge, margin)| (edge, i64::from(amount) + i64::from(margin)))
}

fn reserve_space(bounds: &mut Geometry, state: LayerSurfaceCachedState) {
    if let Some((edge, amount)) = reservation(state) {
        let vertical = edge.intersects(Anchor::TOP | Anchor::BOTTOM);
        let span = if vertical {
            &mut bounds.size.h
        } else {
            &mut bounds.size.w
        };
        let reserved = amount.clamp(0, i64::from(*span)) as i32;
        *span -= reserved;
        if edge == Anchor::TOP {
            bounds.loc.y = bounds.loc.y.saturating_add(reserved);
        } else if edge == Anchor::LEFT {
            bounds.loc.x = bounds.loc.x.saturating_add(reserved);
        }
    }
}
