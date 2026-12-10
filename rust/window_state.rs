use smithay::{
    reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State,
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

#[derive(Clone, Copy, Debug)]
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
