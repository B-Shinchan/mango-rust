use smithay::{
    backend::input::{
        AbsolutePositionEvent, Axis, AxisSource, ButtonState, Event, InputBackend, InputEvent,
        KeyState, KeyboardKeyEvent, PointerAxisEvent, PointerButtonEvent,
    },
    input::{
        keyboard::{FilterResult, Keycode, Keysym, keysyms},
        pointer::{AxisFrame, ButtonEvent, MotionEvent},
    },
    utils::SERIAL_COUNTER,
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
            InputEvent::PointerMotionAbsolute { event, .. } => {
                let Some(pointer) = self.seat.get_pointer() else {
                    return;
                };
                let Some(bounds) = self
                    .space
                    .outputs()
                    .next()
                    .and_then(|output| self.space.output_geometry(output))
                else {
                    return;
                };
                let point = event.position_transformed(bounds.size) + bounds.loc.to_f64();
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
                    let window = self
                        .space
                        .element_under(location)
                        .map(|(window, _)| window.clone());
                    if let Some(window) = window {
                        self.focus(Some(window));
                    }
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
