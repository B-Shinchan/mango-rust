use smithay::{
    reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State,
    utils::{Logical, Point, Rectangle},
    wayland::shell::xdg::ToplevelState,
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

    pub(crate) fn apply(self, pending: &mut ToplevelState) {
        for (required, state) in [
            (Self::Tiled, State::TiledLeft),
            (Self::Tiled, State::TiledRight),
            (Self::Tiled, State::TiledTop),
            (Self::Tiled, State::TiledBottom),
            (Self::Maximized, State::Maximized),
            (Self::Fullscreen, State::Fullscreen),
        ] {
            if self == required {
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
