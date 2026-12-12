use smithay::{
    reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::{ResizeEdge, State},
    utils::{Logical, Point, Rectangle, Size},
    wayland::{
        compositor::with_states,
        shell::xdg::{SurfaceCachedState, ToplevelState, ToplevelSurface},
    },
};

use crate::{config::LayoutConfig, layout::Layout};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Presentation {
    #[default]
    Tiled,
    Maximized,
    Fullscreen,
}

#[derive(Clone, Copy)]
pub(crate) enum Scratchpad {
    Hidden { was_floating: bool },
    Shown { was_floating: bool },
}

impl Scratchpad {
    pub(crate) fn was_floating(self) -> bool {
        match self {
            Self::Hidden { was_floating } | Self::Shown { was_floating } => was_floating,
        }
    }
}

impl Presentation {
    pub(crate) fn geometry(
        self,
        output: Rectangle<i32, Logical>,
        work_area: Rectangle<i32, Logical>,
        layout: Layout,
        config: &LayoutConfig,
    ) -> Option<Rectangle<i32, Logical>> {
        match self {
            Self::Tiled => None,
            Self::Fullscreen => Some(output),
            Self::Maximized => {
                let width = work_area.size.w.max(1);
                let height = work_area.size.h.max(1);
                let (x, y) = if layout == Layout::Monocle && config.monocle_no_gap {
                    (0, 0)
                } else {
                    (
                        config.gap_outer_horizontal.clamp(0, (width - 1) / 2),
                        config.gap_outer_vertical.clamp(0, (height - 1) / 2),
                    )
                };
                Some(Rectangle::new(
                    work_area.loc + Point::from((x, y)),
                    (width - 2 * x, height - 2 * y).into(),
                ))
            }
        }
    }

    pub(crate) fn apply(self, pending: &mut ToplevelState, floating: bool) {
        for (required, state) in [
            (Self::Tiled, State::TiledLeft),
            (Self::Tiled, State::TiledRight),
            (Self::Tiled, State::TiledTop),
            (Self::Tiled, State::TiledBottom),
            (Self::Maximized, State::Maximized),
            (Self::Fullscreen, State::Fullscreen),
        ] {
            if self == required && (required != Self::Tiled || !floating) {
                pending.states.set(state);
            } else {
                pending.states.unset(state);
            }
        }
        if self != Self::Fullscreen {
            pending.fullscreen_output = None;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AxisChange {
    Relative(i32),
    Absolute(i32),
}

impl AxisChange {
    pub(crate) fn parse(value: &str) -> Result<Self, &'static str> {
        let number = value.parse().map_err(|_| "invalid geometry coordinate")?;
        Ok(if value.starts_with(['+', '-']) {
            Self::Relative(number)
        } else {
            Self::Absolute(number)
        })
    }

    pub(crate) fn delta(self) -> i32 {
        match self {
            Self::Relative(value) | Self::Absolute(value) => value,
        }
    }

    pub(crate) fn apply(self, previous: i32) -> i32 {
        match self {
            Self::Relative(delta) => previous.saturating_add(delta),
            Self::Absolute(position) => position,
        }
    }
}

pub(crate) fn requested_size(
    surface: &ToplevelSurface,
    size: Size<i32, Logical>,
) -> Size<i32, Logical> {
    let hint = with_states(surface.wl_surface(), |states| {
        *states.cached_state.get::<SurfaceCachedState>().current()
    });
    let constrain = |value: i32, min: i32, max: i32| {
        let min = min.max(1);
        value.clamp(min, if max > 0 { max.max(min) } else { i32::MAX })
    };
    (
        constrain(size.w, hint.min_size.w, hint.max_size.w),
        constrain(size.h, hint.min_size.h, hint.max_size.h),
    )
        .into()
}

pub(crate) fn constrain_floating_location(
    mut geometry: Rectangle<i32, Logical>,
    work_area: Rectangle<i32, Logical>,
) -> Rectangle<i32, Logical> {
    let constrain = |location: i32, size: i32, edge: i32, extent: i32| {
        let shown = 32.min(size.max(1)).min(extent.max(1));
        let end = edge.saturating_add(extent).saturating_sub(shown);
        location.clamp(
            edge.saturating_add(shown).saturating_sub(size).min(end),
            end,
        )
    };
    geometry.loc.x = constrain(
        geometry.loc.x,
        geometry.size.w,
        work_area.loc.x,
        work_area.size.w,
    );
    geometry.loc.y = constrain(
        geometry.loc.y,
        geometry.size.h,
        work_area.loc.y,
        work_area.size.h,
    );
    geometry
}

#[derive(Clone, Copy)]
pub(crate) enum DragOperation {
    Move,
    Resize(ResizeEdge),
}

#[derive(Clone, Copy)]
pub(crate) struct WindowDrag {
    pub(crate) id: u64,
    pub(crate) button: u32,
    pub(crate) operation: DragOperation,
    pub(crate) pointer: Point<f64, Logical>,
    pub(crate) geometry: Rectangle<i32, Logical>,
}

pub(crate) fn resize_corner(
    geometry: Rectangle<i32, Logical>,
    pointer: Point<f64, Logical>,
) -> ResizeEdge {
    let local = pointer - geometry.loc.to_f64();
    match (
        local.x < f64::from(geometry.size.w) / 2.,
        local.y < f64::from(geometry.size.h) / 2.,
    ) {
        (true, true) => ResizeEdge::TopLeft,
        (false, true) => ResizeEdge::TopRight,
        (true, false) => ResizeEdge::BottomLeft,
        (false, false) => ResizeEdge::BottomRight,
    }
}
impl WindowDrag {
    pub(crate) fn at(
        self,
        point: Point<f64, Logical>,
        surface: Option<&ToplevelSurface>,
    ) -> Rectangle<i32, Logical> {
        let delta = (point - self.pointer).to_i32_round();
        let mut geometry = self.geometry;
        let DragOperation::Resize(edge) = self.operation else {
            geometry.loc.x = geometry.loc.x.saturating_add(delta.x);
            geometry.loc.y = geometry.loc.y.saturating_add(delta.y);
            return geometry;
        };
        let left = matches!(
            edge,
            ResizeEdge::Left | ResizeEdge::TopLeft | ResizeEdge::BottomLeft
        );
        let right = matches!(
            edge,
            ResizeEdge::Right | ResizeEdge::TopRight | ResizeEdge::BottomRight
        );
        let top = matches!(
            edge,
            ResizeEdge::Top | ResizeEdge::TopLeft | ResizeEdge::TopRight
        );
        let bottom = matches!(
            edge,
            ResizeEdge::Bottom | ResizeEdge::BottomLeft | ResizeEdge::BottomRight
        );
        let width = if left {
            geometry.size.w.saturating_sub(delta.x)
        } else if right {
            geometry.size.w.saturating_add(delta.x)
        } else {
            geometry.size.w
        };
        let height = if top {
            geometry.size.h.saturating_sub(delta.y)
        } else if bottom {
            geometry.size.h.saturating_add(delta.y)
        } else {
            geometry.size.h
        };
        let size = surface.map_or_else(
            || (width.max(1), height.max(1)).into(),
            |surface| requested_size(surface, (width, height).into()),
        );
        if left {
            geometry.loc.x = geometry
                .loc
                .x
                .saturating_add(geometry.size.w.saturating_sub(size.w));
        }
        if top {
            geometry.loc.y = geometry
                .loc
                .y
                .saturating_add(geometry.size.h.saturating_sub(size.h));
        }
        geometry.size = size;
        geometry
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mouse_resize_anchors_opposite_edges_on_offset_output() {
        let geometry = Rectangle::new((-200, 40).into(), (100, 80).into());
        for (position, edge, loc, size) in [
            ((-199., 41.), ResizeEdge::TopLeft, (-190, 50), (90, 70)),
            ((-101., 41.), ResizeEdge::TopRight, (-200, 50), (110, 70)),
            ((-199., 119.), ResizeEdge::BottomLeft, (-190, 40), (90, 90)),
            (
                (-101., 119.),
                ResizeEdge::BottomRight,
                (-200, 40),
                (110, 90),
            ),
        ] {
            let pointer = position.into();
            assert_eq!(resize_corner(geometry, pointer), edge);
            let drag = WindowDrag {
                id: 1,
                button: 0x111,
                operation: DragOperation::Resize(edge),
                pointer,
                geometry,
            };
            assert_eq!(
                drag.at(pointer + Point::from((10., 10.)), None),
                Rectangle::new(loc.into(), size.into())
            );
        }
    }
}
