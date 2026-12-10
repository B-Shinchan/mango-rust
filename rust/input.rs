use smithay::{
    backend::input::{
        AbsolutePositionEvent, Axis, AxisSource, ButtonState, Event, InputBackend, InputEvent,
        KeyState, KeyboardKeyEvent, PointerAxisEvent, PointerButtonEvent, PointerMotionEvent,
    },
    desktop::Space,
    input::{
        keyboard::{FilterResult, Keycode, Keysym, ModifiersState, keysyms},
        pointer::{AxisFrame, ButtonEvent, MotionEvent, RelativeMotionEvent},
    },
    utils::{Logical, Point, Rectangle, SERIAL_COUNTER},
};

use crate::{desktop::Desktop, layout::Layout, tags::TagSet};

enum Shortcut {
    ShowTag(TagSet),
    ToggleView(TagSet),
    Retag(TagSet, bool),
    FocusNext,
    Close,
    Layout(Layout),
}

fn shortcut(key: Keysym, ctrl: bool, shift: bool) -> Option<Shortcut> {
    let raw = key.raw();
    if (keysyms::KEY_1..=keysyms::KEY_9).contains(&raw) {
        let tag = TagSet::single((raw - keysyms::KEY_1) as usize);
        return Some(match (ctrl, shift) {
            (ctrl, true) => Shortcut::Retag(tag, ctrl),
            (true, false) => Shortcut::ToggleView(tag),
            (false, false) => Shortcut::ShowTag(tag),
        });
    }
    match (raw, ctrl, shift) {
        (keysyms::KEY_j, false, false) => Some(Shortcut::FocusNext),
        (keysyms::KEY_q, false, true) => Some(Shortcut::Close),
        (keysyms::KEY_t, false, false) => Some(Shortcut::Layout(Layout::Tile)),
        (keysyms::KEY_m, false, false) => Some(Shortcut::Layout(Layout::Monocle)),
        _ => None,
    }
}

fn vt_for_key(sym: Keysym, mods: ModifiersState) -> Option<i32> {
    let raw = sym.raw();
    if (keysyms::KEY_XF86Switch_VT_1..=keysyms::KEY_XF86Switch_VT_12).contains(&raw) {
        return Some((raw - keysyms::KEY_XF86Switch_VT_1 + 1) as i32);
    }
    if mods.ctrl
        && mods.alt
        && !mods.logo
        && !mods.shift
        && (keysyms::KEY_F1..=keysyms::KEY_F12).contains(&raw)
    {
        return Some((raw - keysyms::KEY_F1 + 1) as i32);
    }
    None
}

/// Clamps `candidate` so it always lands inside one of the mapped output rectangles.
pub(crate) fn clamp_point_to_regions(
    candidate: Point<f64, Logical>,
    regions: &[Rectangle<i32, Logical>],
) -> Point<f64, Logical> {
    if regions.is_empty() {
        return candidate;
    }
    for rect in regions {
        if rect.size.w > 0
            && rect.size.h > 0
            && candidate.x >= f64::from(rect.loc.x)
            && candidate.x < f64::from(rect.loc.x + rect.size.w)
            && candidate.y >= f64::from(rect.loc.y)
            && candidate.y < f64::from(rect.loc.y + rect.size.h)
        {
            return candidate;
        }
    }

    let mut best = candidate;
    let mut best_dist_sq = f64::INFINITY;
    for rect in regions {
        if rect.size.w <= 0 || rect.size.h <= 0 {
            continue;
        }
        let min_x = f64::from(rect.loc.x);
        let min_y = f64::from(rect.loc.y);
        let max_x = (f64::from(rect.loc.x + rect.size.w) - 0.01).max(min_x);
        let max_y = (f64::from(rect.loc.y + rect.size.h) - 0.01).max(min_y);
        let clamped_x = candidate.x.clamp(min_x, max_x);
        let clamped_y = candidate.y.clamp(min_y, max_y);
        let dx = candidate.x - clamped_x;
        let dy = candidate.y - clamped_y;
        let dist_sq = dx * dx + dy * dy;
        if dist_sq < best_dist_sq {
            best_dist_sq = dist_sq;
            best = (clamped_x, clamped_y).into();
        }
    }
    best
}

fn clamp_point_to_space(
    space: &Space<smithay::desktop::Window>,
    candidate: Point<f64, Logical>,
) -> Point<f64, Logical> {
    let regions: Vec<_> = space
        .outputs()
        .filter_map(|output| space.output_geometry(output))
        .collect();
    clamp_point_to_regions(candidate, &regions)
}

impl Desktop {
    fn key(&mut self, code: Keycode, state: KeyState, time: u32) {
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        let action = keyboard.input(
            self,
            code,
            state,
            SERIAL_COUNTER.next_serial(),
            time,
            |desktop, mods, key| {
                if state == KeyState::Released && desktop.shortcuts.remove(&code) {
                    return FilterResult::Intercept(None);
                }
                if state == KeyState::Pressed
                    && let Some(vt) = vt_for_key(key.modified_sym(), *mods)
                {
                    desktop.pending_vt = Some(vt);
                    desktop.shortcuts.insert(code);
                    return FilterResult::Intercept(None);
                }
                if state == KeyState::Pressed
                    && mods.alt
                    && !mods.logo
                    && let Some(action) = key
                        .raw_latin_sym_or_raw_current_sym()
                        .and_then(|sym| shortcut(sym, mods.ctrl, mods.shift))
                {
                    desktop.shortcuts.insert(code);
                    return FilterResult::Intercept(Some(action));
                }
                FilterResult::Forward
            },
        );
        match action.flatten() {
            Some(Shortcut::ShowTag(tag)) => self.set_view(tag),
            Some(Shortcut::ToggleView(tag)) => self.toggle_view(tag),
            Some(Shortcut::Retag(tag, toggle)) => self.retag_focused(tag, toggle),
            Some(Shortcut::FocusNext) => self.cycle_focus(false),
            Some(Shortcut::Close) => self.close_focused(),
            Some(Shortcut::Layout(layout)) => self.set_layout(layout),
            None => return,
        }
        if let Some(pointer) = self.seat.get_pointer() {
            let location = pointer.current_location();
            pointer.motion(
                self,
                self.surface_under(location),
                &MotionEvent {
                    location,
                    serial: SERIAL_COUNTER.next_serial(),
                    time,
                },
            );
            pointer.frame(self);
        }
    }

    pub(crate) fn release_host_input(&mut self, time: u32) {
        self.finish_drag(None);
        if let Some(keyboard) = self.seat.get_keyboard() {
            for key in keyboard.pressed_keys() {
                self.key(key, KeyState::Released, time);
            }
        }
    }

    pub(crate) fn input<I: InputBackend>(&mut self, event: InputEvent<I>) {
        match event {
            InputEvent::Keyboard { event, .. } => {
                self.key(event.key_code(), event.state(), event.time_msec());
            }
            InputEvent::PointerMotion { event, .. } => {
                let Some(pointer) = self.seat.get_pointer() else {
                    return;
                };
                let origin = pointer.current_location();
                let delta = event.delta();
                pointer.relative_motion(
                    self,
                    self.surface_under(origin),
                    &RelativeMotionEvent {
                        delta,
                        delta_unaccel: event.delta_unaccel(),
                        utime: event.time(),
                    },
                );
                let point = clamp_point_to_space(&self.space, origin + delta);
                self.update_window_drag(point);
                pointer.motion(
                    self,
                    self.surface_under(point),
                    &MotionEvent {
                        location: point,
                        serial: SERIAL_COUNTER.next_serial(),
                        time: event.time_msec(),
                    },
                );
                pointer.frame(self);
            }
            InputEvent::PointerMotionAbsolute { event, .. } => {
                let Some(pointer) = self.seat.get_pointer() else {
                    return;
                };
                let Some(bounds) = self
                    .space
                    .output_under(pointer.current_location())
                    .next()
                    .or_else(|| self.space.outputs().next())
                    .and_then(|output| self.space.output_geometry(output))
                else {
                    return;
                };
                let point = clamp_point_to_space(
                    &self.space,
                    event.position_transformed(bounds.size) + bounds.loc.to_f64(),
                );
                self.update_window_drag(point);
                pointer.motion(
                    self,
                    self.surface_under(point),
                    &MotionEvent {
                        location: point,
                        serial: SERIAL_COUNTER.next_serial(),
                        time: event.time_msec(),
                    },
                );
                pointer.frame(self);
            }
            InputEvent::PointerButton { event, .. } => {
                let Some(pointer) = self.seat.get_pointer() else {
                    return;
                };
                let location = pointer.current_location();
                let serial = SERIAL_COUNTER.next_serial();
                let time = event.time_msec();
                if event.state() == ButtonState::Pressed && !pointer.is_grabbed() {
                    self.focus_under_pointer(location);
                    pointer.motion(
                        self,
                        self.surface_under(location),
                        &MotionEvent {
                            location,
                            serial,
                            time,
                        },
                    );
                }
                pointer.button(
                    self,
                    &ButtonEvent {
                        serial,
                        time,
                        button: event.button_code(),
                        state: event.state(),
                    },
                );
                if event.state() == ButtonState::Released {
                    self.finish_drag(Some(event.button_code()));
                }
                pointer.frame(self);
            }
            InputEvent::PointerAxis { event, .. } => {
                let Some(pointer) = self.seat.get_pointer() else {
                    return;
                };
                let source = event.source();
                let mut frame = AxisFrame::new(event.time_msec()).source(source);
                for axis in [Axis::Horizontal, Axis::Vertical] {
                    let discrete = event.amount_v120(axis);
                    let delta = event
                        .amount(axis)
                        .unwrap_or_else(|| discrete.unwrap_or(0.0) / 8.0);
                    if delta != 0.0 {
                        frame = frame.value(axis, delta);
                        if let Some(value) = discrete {
                            frame = frame.v120(axis, value as i32);
                        }
                    } else if source == AxisSource::Finger && event.amount(axis) == Some(0.0) {
                        frame = frame.stop(axis);
                    }
                }
                pointer.axis(self, frame);
                pointer.frame(self);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vt_keysym_and_ctrl_alt_f_keys_resolve_vt_numbers() {
        let ctrl_alt = ModifiersState {
            ctrl: true,
            alt: true,
            ..Default::default()
        };
        assert_eq!(
            vt_for_key(Keysym::new(keysyms::KEY_XF86Switch_VT_3), ctrl_alt),
            Some(3)
        );
        assert_eq!(vt_for_key(Keysym::new(keysyms::KEY_F1), ctrl_alt), Some(1));
        assert_eq!(
            vt_for_key(Keysym::new(keysyms::KEY_F12), ctrl_alt),
            Some(12)
        );
        assert_eq!(
            vt_for_key(
                Keysym::new(keysyms::KEY_F1),
                ModifiersState {
                    alt: true,
                    ..Default::default()
                }
            ),
            None
        );
    }

    #[test]
    fn pointer_clamping_crosses_between_outputs_and_sticks_to_outer_edges() {
        let regions = [
            Rectangle::new((0, 0).into(), (1920, 1080).into()),
            Rectangle::new((1920, 0).into(), (2560, 1440).into()),
        ];

        assert_eq!(
            clamp_point_to_regions((1920.5, 500.0).into(), &regions),
            Point::from((1920.5, 500.0))
        );
        let top_left = clamp_point_to_regions((-10.0, -5.0).into(), &regions);
        assert_eq!(top_left, Point::from((0.0, 0.0)));

        let below_first = clamp_point_to_regions((500.0, 1200.0).into(), &regions);
        assert!((below_first.x - 500.0).abs() < 1e-6);
        assert!(below_first.y < 1080.0 && below_first.y > 1079.9);
    }
}
