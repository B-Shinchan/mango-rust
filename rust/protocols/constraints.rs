//! Keep relative events flowing while a client holds the absolute pointer.
use super::Desktop;
use smithay::{
    input::pointer::PointerHandle,
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Point},
    wayland::pointer_constraints::{
        PointerConstraint, PointerConstraintsHandler, with_pointer_constraint,
    },
};

type Position = Point<f64, Logical>;

fn clip_motion(from: Position, to: Position, inside: impl Fn(Position) -> bool) -> Position {
    if inside(to) {
        return to;
    }
    // Preserve motion up to the edge, including the unconstrained axis.
    let mut low = from;
    let mut high = to;
    for _ in 0..16 {
        let mid = Position::from(((low.x + high.x) * 0.5, (low.y + high.y) * 0.5));
        if inside(mid) {
            low = mid;
        } else {
            high = mid;
        }
    }
    for candidate in [Position::from((low.x, to.y)), Position::from((to.x, low.y))] {
        if inside(candidate) {
            return candidate;
        }
    }
    low
}

impl Desktop {
    pub(crate) fn release_pointer_constraint(&self) {
        if let Some(pointer) = self.seat.get_pointer()
            && let Some(surface) = pointer.current_focus()
        {
            with_pointer_constraint(&surface, &pointer, |c| {
                if let Some(c) = c
                    && c.is_active()
                {
                    c.deactivate();
                }
            });
        }
    }

    pub(crate) fn constrained_motion(
        &self,
        pointer: &PointerHandle<Self>,
        to: Position,
    ) -> Option<Position> {
        let from = pointer.current_location();
        let Some(surface) = pointer.current_focus() else {
            return Some(to);
        };
        let origin = self
            .surface_under(from)
            .filter(|(s, _)| s == &surface)
            .map(|(_, p)| p);
        // Smithay holds the surface state and constraint mutex here. Hit testing
        // visits the same surface tree, so do it only after the callback returns.
        let mut region = None;
        let constrained = with_pointer_constraint(&surface, pointer, |constraint| {
            let Some(c) = constraint else {
                return false;
            };
            if !origin.is_some_and(|p| {
                c.region()
                    .is_none_or(|r| r.contains((from - p).to_i32_floor()))
            }) {
                if c.is_active() {
                    c.deactivate();
                }
                return false;
            }
            if !c.is_active() {
                c.activate();
            }
            if let PointerConstraint::Confined(confined) = &*c {
                region = Some(confined.region().cloned());
            }
            true
        });
        if !constrained {
            return Some(to);
        }
        let region = region?;
        Some(clip_motion(from, to, |point| {
            self.surface_under(point).is_some_and(|(s, p)| {
                s == surface
                    && region
                        .as_ref()
                        .is_none_or(|r| r.contains((point - p).to_i32_floor()))
            })
        }))
    }
}
impl PointerConstraintsHandler for Desktop {
    fn new_constraint(&mut self, surface: &WlSurface, pointer: &PointerHandle<Self>) {
        if pointer.current_focus().as_ref() == Some(surface) {
            self.constrained_motion(pointer, pointer.current_location());
        }
    }
    fn cursor_position_hint(
        &mut self,
        surface: &WlSurface,
        pointer: &PointerHandle<Self>,
        location: Position,
    ) {
        if pointer.current_focus().as_ref() != Some(surface) {
            return;
        }
        let active = with_pointer_constraint(surface, pointer, |c| {
            c.is_some_and(|c| c.is_active() && matches!(&*c, PointerConstraint::Locked(_)))
        });
        if active
            && let Some((s, origin)) = self.surface_under(pointer.current_location())
            && &s == surface
        {
            let target = origin + location;
            if self
                .surface_under(target)
                .is_some_and(|(s, _)| &s == surface)
            {
                pointer.set_location(target);
            }
        }
    }
}
smithay::delegate_pointer_constraints!(Desktop);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn diagonal_motion_slides_along_confinement_edges() {
        let valid = |p: Position| (0.0..100.0).contains(&p.x) && (0.0..100.0).contains(&p.y);
        let start = (5., 5.).into();
        let end = clip_motion(start, (120., 45.).into(), valid);
        assert!(valid(end) && end.x > 99.9 && end.y == 45.);
        assert_eq!(clip_motion(start, (8., 9.).into(), valid), (8., 9.).into());
    }
}
