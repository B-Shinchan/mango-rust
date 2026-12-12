use std::time::{Duration, Instant};

use smithay::{
    backend::input::{
        AbsolutePositionEvent, Axis, AxisSource, ButtonState, Event, GestureBeginEvent,
        GestureEndEvent, GestureSwipeUpdateEvent, InputBackend, InputEvent, KeyState,
        KeyboardKeyEvent, PointerAxisEvent, PointerButtonEvent, PointerMotionEvent, Switch,
        SwitchState, SwitchToggleEvent,
    },
    desktop::Space,
    input::{
        keyboard::{FilterResult, Keycode, Keysym, ModifiersState, keysyms},
        pointer::{AxisFrame, ButtonEvent, MotionEvent, RelativeMotionEvent},
    },
    utils::{Logical, Point, Rectangle, SERIAL_COUNTER},
};

use crate::{
    config::binding::{
        BindModifiers, GestureDirection, KeyBinding, MouseAction, SwitchEventKind, Trigger,
    },
    desktop::{Desktop, SwipeGestureState},
    dispatch::DispatchAction,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ShortcutRepeatState {
    pub(crate) code: Keycode,
    pub(crate) mods: BindModifiers,
    pub(crate) syms: Vec<Keysym>,
    pub(crate) next_fire: Instant,
}

fn repeat_interval(rate: i32) -> Option<Duration> {
    (rate > 0).then(|| Duration::from_millis(u64::try_from(1000 / rate).unwrap_or(1).max(1)))
}

#[allow(clippy::too_many_arguments)]
fn evaluate_key_bindings(
    bindings: &[KeyBinding],
    key_mode: &str,
    code: Keycode,
    mods: BindModifiers,
    syms: &[Keysym],
    is_release: bool,
    is_repeat: bool,
    allow_release_trigger: bool,
) -> (Vec<DispatchAction>, bool) {
    let mut actions = Vec::new();
    let mut swallow = false;
    for binding in bindings {
        if is_release != binding.flags.release {
            continue;
        }
        if is_release && !allow_release_trigger {
            continue;
        }
        if !binding.matches_mode(key_mode) {
            continue;
        }
        if binding.mods != mods || !binding.key.matches(code, syms) {
            continue;
        }
        if is_repeat && binding.flags.no_repeat {
            if !is_release && !binding.flags.pass {
                swallow = true;
            }
            break;
        }
        if !binding.flags.pass {
            swallow = true;
        }
        let stops_dispatch = matches!(
            binding.action,
            DispatchAction::SetKeyMode(_)
                | DispatchAction::ReloadConfig(_)
                | DispatchAction::ChangeVt(_)
        );
        actions.push(binding.action.clone());
        if stops_dispatch || !binding.flags.allow_conflict {
            break;
        }
    }
    (actions, swallow)
}

#[cfg(test)]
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

#[cfg(not(test))]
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
    regions: impl IntoIterator<Item = Rectangle<i32, Logical>>,
) -> Point<f64, Logical> {
    let mut best = candidate;
    let mut best_dist_sq = f64::INFINITY;
    for rect in regions {
        if rect.size.w <= 0 || rect.size.h <= 0 {
            continue;
        }
        let min_x = f64::from(rect.loc.x);
        let min_y = f64::from(rect.loc.y);
        let right = min_x + f64::from(rect.size.w);
        let bottom = min_y + f64::from(rect.size.h);
        if candidate.x >= min_x
            && candidate.x < right
            && candidate.y >= min_y
            && candidate.y < bottom
        {
            return candidate;
        }
        let max_x = right - 0.01;
        let max_y = bottom - 0.01;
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
    let regions = space
        .outputs()
        .filter_map(|output| space.output_geometry(output));
    clamp_point_to_regions(candidate, regions)
}

impl Desktop {
    pub(crate) fn key(&mut self, code: Keycode, state: KeyState, time: u32) {
        self.key_at(code, state, time, Instant::now());
    }

    pub(crate) fn key_at(&mut self, code: Keycode, state: KeyState, time: u32, now: Instant) {
        self.last_input_time = time;
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        if self.session_lock.active() {
            self.focus_locker();
            keyboard.input(
                self,
                code,
                state,
                SERIAL_COUNTER.next_serial(),
                time,
                |_, _, _| FilterResult::<()>::Forward,
            );
            return;
        }
        // Sample pre-key modifiers and repeat state before Smithay updates internal XKB state,
        // matching wlroots `handle_keyboard_key` ordering (`src/input/keyboard.c:728`).
        let prev_mods = BindModifiers::from_smithay(keyboard.modifier_state());
        let is_repeat = state == KeyState::Pressed && keyboard.pressed_keys().contains(&code);
        if state == KeyState::Pressed && !is_repeat {
            self.last_hold_keycode = Some(code);
        }

        let mut matched_actions: Vec<DispatchAction> = Vec::new();
        let mut can_repeat = false;
        let mut repeat_syms: Vec<Keysym> = Vec::new();
        keyboard.input(
            self,
            code,
            state,
            SERIAL_COUNTER.next_serial(),
            time,
            |desktop, mods, key| {
                let syms = key.modified_syms();
                let (actions, mut swallow) = evaluate_key_bindings(
                    &desktop.config.key_bindings,
                    &desktop.key_mode,
                    code,
                    prev_mods,
                    &syms,
                    state == KeyState::Released,
                    is_repeat,
                    desktop.last_hold_keycode == Some(code),
                );
                matched_actions = actions;

                if matched_actions.is_empty()
                    && state == KeyState::Pressed
                    && let Some(vt) = vt_for_key(key.modified_sym(), *mods)
                {
                    desktop.shortcuts.insert(code);
                    matched_actions.push(DispatchAction::ChangeVt(vt));
                    return FilterResult::Intercept(());
                }

                if state == KeyState::Pressed && swallow {
                    desktop.shortcuts.insert(code);
                    if !is_repeat && !matched_actions.is_empty() {
                        let (rep_actions, rep_swallow) = evaluate_key_bindings(
                            &desktop.config.key_bindings,
                            &desktop.key_mode,
                            code,
                            prev_mods,
                            &syms,
                            false,
                            true,
                            false,
                        );
                        can_repeat = rep_swallow && !rep_actions.is_empty();
                        if can_repeat {
                            repeat_syms = syms.to_vec();
                        }
                    }
                } else if state == KeyState::Released {
                    let swallowed_press = desktop.shortcuts.remove(&code);
                    swallow |= swallowed_press;
                }

                if swallow {
                    FilterResult::Intercept(())
                } else {
                    FilterResult::Forward
                }
            },
        );
        if state == KeyState::Released && self.last_hold_keycode == Some(code) {
            self.last_hold_keycode = None;
        }
        // Any release, unhandled press, passed press, or new press replaces/clears prior repeat
        // matching upstream `handle_keyboard_key` (`src/input/keyboard.c:809-819`).
        self.shortcut_repeat = None;

        if matched_actions.is_empty() {
            return;
        }
        let mode_before = self.key_mode.clone();
        let config_gen_before = self.config_generation;
        for action in matched_actions {
            if let Err(err) = self.execute_dispatch(action, None) {
                tracing::warn!("keybinding dispatch failed: {err}");
            }
        }
        if state == KeyState::Pressed
            && !is_repeat
            && can_repeat
            && self.key_mode == mode_before
            && self.config_generation == config_gen_before
            && self.last_hold_keycode == Some(code)
            && self.config.keyboard.repeat_delay > 0
            && self.config.keyboard.repeat_rate > 0
        {
            let delay = Duration::from_millis(self.config.keyboard.repeat_delay as u64);
            self.shortcut_repeat = Some(ShortcutRepeatState {
                code,
                mods: prev_mods,
                syms: repeat_syms,
                next_fire: now + delay,
            });
        }
        self.refresh_pointer_focus(time);
    }

    pub(crate) fn next_shortcut_repeat_timeout(&self, now: Instant) -> Option<Duration> {
        self.shortcut_repeat
            .as_ref()
            .map(|rep| rep.next_fire.saturating_duration_since(now))
    }

    pub(crate) fn process_shortcut_repeats(&mut self, now: Instant) -> bool {
        let Some(rep) = self.shortcut_repeat.clone() else {
            return false;
        };
        if now < rep.next_fire {
            return false;
        }
        if !self
            .seat
            .get_keyboard()
            .is_some_and(|kbd| kbd.pressed_keys().contains(&rep.code))
        {
            self.shortcut_repeat = None;
            return false;
        }
        if repeat_interval(self.config.keyboard.repeat_rate).is_none() {
            self.shortcut_repeat = None;
            return false;
        }
        let (actions, swallow) = evaluate_key_bindings(
            &self.config.key_bindings,
            &self.key_mode,
            rep.code,
            rep.mods,
            &rep.syms,
            false,
            true,
            false,
        );
        if !swallow || actions.is_empty() {
            self.shortcut_repeat = None;
            return false;
        }

        let mode_before = self.key_mode.clone();
        let config_gen_before = self.config_generation;
        for action in actions {
            if let Err(err) = self.execute_dispatch(action, None) {
                tracing::warn!("shortcut repeat dispatch failed: {err}");
            }
        }
        if self.key_mode == mode_before
            && self.config_generation == config_gen_before
            && self.last_hold_keycode == Some(rep.code)
            && self
                .seat
                .get_keyboard()
                .is_some_and(|kbd| kbd.pressed_keys().contains(&rep.code))
            && let Some(interval) = repeat_interval(self.config.keyboard.repeat_rate)
        {
            self.shortcut_repeat = Some(ShortcutRepeatState {
                next_fire: now + interval,
                ..rep
            });
        } else {
            self.shortcut_repeat = None;
        }
        self.refresh_pointer_focus(self.last_input_time);
        true
    }

    pub(crate) fn reconcile_output_pointer(&mut self) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        let old = pointer.current_location();
        let next = clamp_point_to_space(&self.space, old);
        if old != next || self.space.outputs().next().is_none() {
            self.release_pointer_constraint();
            self.finish_drag(None);
            pointer.set_location(next);
        }
        self.refresh_pointer_focus(self.last_input_time);
    }

    fn refresh_pointer_focus(&mut self, time: u32) {
        if let Some(pointer) = self.seat.get_pointer() {
            let location = pointer.current_location();
            let target = self.surface_under(location);
            if pointer.current_focus().as_ref() != target.as_ref().map(|(surface, _)| surface) {
                self.release_pointer_constraint();
            }
            pointer.motion(
                self,
                target,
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
        self.active_swipe = None;
        self.last_axis = None;
        self.shortcut_repeat = None;
        self.last_hold_keycode = None;
        self.release_pointer_constraint();
        self.finish_drag(None);
        if !self.forwarded_buttons.is_empty() {
            let pressed = std::mem::take(&mut self.forwarded_buttons);
            if let Some(pointer) = self.seat.get_pointer() {
                for button in pressed {
                    pointer.button(
                        self,
                        &ButtonEvent {
                            serial: SERIAL_COUNTER.next_serial(),
                            time,
                            button,
                            state: ButtonState::Released,
                        },
                    );
                }
                pointer.frame(self);
            }
        }
        if let Some(keyboard) = self.seat.get_keyboard() {
            for key in keyboard.pressed_keys() {
                self.key(key, KeyState::Released, time);
            }
        }
    }

    fn pointer_modifiers(&self) -> BindModifiers {
        self.seat
            .get_keyboard()
            .map(|k| BindModifiers::from_smithay(k.modifier_state()))
            .unwrap_or_default()
    }

    fn dispatch_device_binding(&mut self, trigger: Trigger) {
        if self.session_lock.active() {
            return;
        }
        let actions: Vec<_> = self
            .config
            .device_bindings
            .iter()
            .filter(|b| b.trigger == trigger && (b.mode == "common" || b.mode == self.key_mode))
            .map(|b| b.action.clone())
            .collect();
        for action in actions {
            if let Err(err) = self.execute_dispatch(action, None) {
                tracing::warn!("device binding failed: {err}");
            }
            if matches!(trigger, Trigger::Swipe(..)) {
                break;
            }
        }
    }
    fn dispatch_mouse_binding(&mut self, button: u32) -> bool {
        if self.session_lock.active() {
            return false;
        }
        let mods = self.pointer_modifiers();
        let Some(binding) = self
            .config
            .mouse_bindings
            .iter()
            .find(|b| b.matches(&self.key_mode, mods, button))
        else {
            return false;
        };
        match &binding.action {
            MouseAction::Move => self.start_bound_drag(button, false),
            MouseAction::Resize => self.start_bound_drag(button, true),
            MouseAction::Dispatch(action) => {
                if let Err(err) = self.execute_dispatch((**action).clone(), None) {
                    tracing::warn!("mousebind failed: {err}");
                }
            }
        }
        true
    }

    pub(crate) fn input<I: InputBackend>(&mut self, event: InputEvent<I>) {
        if !matches!(
            event,
            InputEvent::DeviceAdded { .. } | InputEvent::DeviceRemoved { .. }
        ) {
            self.idle.activity(Instant::now());
        }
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
                let Some(point) = self.constrained_motion(&pointer, point) else {
                    pointer.frame(self);
                    return;
                };
                if !pointer.is_grabbed() {
                    self.focus_window_under_pointer_sloppy(point);
                }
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
                let Some(point) = self.constrained_motion(&pointer, point) else {
                    pointer.frame(self);
                    return;
                };
                if !pointer.is_grabbed() {
                    self.focus_window_under_pointer_sloppy(point);
                }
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
                self.last_input_time = time;
                if event.state() == ButtonState::Pressed {
                    self.last_hold_keycode = None;
                }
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
                    if self.dispatch_mouse_binding(event.button_code()) {
                        self.refresh_pointer_focus(time);
                        return;
                    }
                }
                // Pair releases with presses actually delivered to Smithay, even
                // across key mode changes, reloads and host focus transitions.
                let button = event.button_code();
                if event.state() == ButtonState::Pressed {
                    if !self.forwarded_buttons.insert(button) {
                        return;
                    }
                } else if !self.forwarded_buttons.remove(&button) {
                    self.finish_drag(Some(button));
                    self.refresh_pointer_focus(time);
                    return;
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
                self.last_input_time = event.time_msec();
                self.last_hold_keycode = None;
                let Some(pointer) = self.seat.get_pointer() else {
                    return;
                };
                let source = event.source();
                let finger = source == AxisSource::Finger;
                let mods = self.pointer_modifiers();
                let factor = f64::from(if finger {
                    self.config.pointer.finger_factor
                } else {
                    self.config.pointer.wheel_factor
                });
                let mut forward = false;
                let mut frame = AxisFrame::new(event.time_msec()).source(source);
                for axis in [Axis::Horizontal, Axis::Vertical] {
                    let discrete = event.amount_v120(axis);
                    let delta = event
                        .amount(axis)
                        .unwrap_or_else(|| discrete.unwrap_or(0.0) / 8.0);
                    if delta != 0.0 {
                        let direction = match (axis, delta > 0.) {
                            (Axis::Vertical, true) => "down",
                            (Axis::Vertical, false) => "up",
                            (Axis::Horizontal, true) => "right",
                            (Axis::Horizontal, false) => "left",
                        };
                        if !finger
                            && !self.session_lock.active()
                            && let Some(binding) = self
                                .config
                                .axis_bindings
                                .iter()
                                .find(|b| b.matches(&self.key_mode, mods, direction))
                        {
                            if axis_due(
                                &mut self.last_axis,
                                event.time_msec(),
                                delta > 0.,
                                self.config.pointer.timeout_ms,
                            ) {
                                let action = binding.action.clone();
                                if let Err(err) = self.execute_dispatch(action, None) {
                                    tracing::warn!("axisbind failed: {err}");
                                }
                                self.refresh_pointer_focus(event.time_msec());
                            }
                            continue;
                        }
                        forward = true;
                        frame = frame
                            .relative_direction(axis, event.relative_direction(axis))
                            .value(axis, delta * factor);
                        if let Some(value) = discrete {
                            frame = frame.v120(axis, (value * factor).round() as i32);
                        }
                    } else if source == AxisSource::Finger && event.amount(axis) == Some(0.0) {
                        forward = true;
                        frame = frame.stop(axis);
                    }
                }
                if !forward {
                    return;
                }
                // Mapping, unmapping or changing tags through IPC can replace
                // the surface under a stationary cursor between wheel ticks.
                if !pointer.is_grabbed()
                    && pointer.current_focus()
                        != self
                            .surface_under(pointer.current_location())
                            .map(|(s, _)| s)
                {
                    self.refresh_pointer_focus(event.time_msec());
                }
                pointer.axis(self, frame);
                pointer.frame(self);
            }
            InputEvent::GestureSwipeBegin { event, .. } => {
                self.active_swipe = Some(SwipeGestureState {
                    fingers: event.fingers(),
                    dx: 0.0,
                    dy: 0.0,
                });
            }
            InputEvent::GestureSwipeUpdate { event, .. } => {
                if let Some(swipe) = &mut self.active_swipe {
                    swipe.dx += event.delta_x();
                    swipe.dy += event.delta_y();
                }
            }
            InputEvent::GestureSwipeEnd { event, .. } => {
                if let Some(swipe) = self.active_swipe.take()
                    && !event.cancelled()
                    && let Some(dir) = swipe_direction_from_delta(
                        swipe.dx,
                        swipe.dy,
                        self.config.layout.swipe_min_threshold,
                    )
                {
                    self.dispatch_device_binding(Trigger::Swipe(
                        self.pointer_modifiers(),
                        dir,
                        swipe.fingers,
                    ));
                }
            }
            InputEvent::SwitchToggle { event, .. } if event.switch() == Some(Switch::Lid) => {
                let kind = match event.state() {
                    SwitchState::On => SwitchEventKind::Fold,
                    SwitchState::Off => SwitchEventKind::Unfold,
                };
                self.dispatch_device_binding(Trigger::Lid(kind));
            }
            _ => {}
        }
    }
}
/// Resolves the dominant 4-way swipe gesture direction when distance exceeds `threshold`.
pub(crate) fn swipe_direction_from_delta(
    dx: f64,
    dy: f64,
    threshold: f64,
) -> Option<GestureDirection> {
    let dist = dx.hypot(dy);
    if dist < threshold.max(0.0) || dist == 0.0 {
        return None;
    }
    if dx.abs() >= dy.abs() {
        if dx < 0.0 {
            Some(GestureDirection::Left)
        } else {
            Some(GestureDirection::Right)
        }
    } else if dy < 0.0 {
        Some(GestureDirection::Up)
    } else {
        Some(GestureDirection::Down)
    }
}
fn axis_due(last: &mut Option<(u32, bool)>, time: u32, positive: bool, timeout: u32) -> bool {
    last.replace((time, positive))
        .is_none_or(|(prev, sign)| sign != positive || time.wrapping_sub(prev) > timeout)
}
#[cfg(test)]
mod tests {
    #[test]
    fn swipe_and_lid_respect_modes_and_pause() {
        use crate::config::binding::DeviceBinding;
        let display = smithay::reexports::wayland_server::Display::<Desktop>::new().unwrap();
        let mut desktop = Desktop::new(display.handle()).unwrap();
        desktop.config.device_bindings = vec![
            DeviceBinding::parse("default", "gesturebind", "none,right,3,setkeymode,resize")
                .unwrap(),
            DeviceBinding::parse("resize", "switchbind", "fold,setkeymode,default").unwrap(),
        ];
        assert_eq!(swipe_direction_from_delta(1., 1., 4.), None);
        let dir = swipe_direction_from_delta(10., -2., 4.).unwrap();
        desktop.dispatch_device_binding(Trigger::Swipe(desktop.pointer_modifiers(), dir, 3));
        assert_eq!(desktop.key_mode, "resize");
        desktop.dispatch_device_binding(Trigger::Lid(SwitchEventKind::Fold));
        assert_eq!(desktop.key_mode, "default");
        desktop.active_swipe = Some(SwipeGestureState {
            fingers: 3,
            dx: 0.,
            dy: 0.,
        });
        desktop.release_host_input(42);
        assert!(desktop.active_swipe.is_none());
    }

    #[test]
    fn mouse_dispatch_respects_active_mode_and_resets_buttons_on_pause() {
        use crate::config::binding::MouseBinding;
        use smithay::reexports::wayland_server::Display;
        let display = Display::<Desktop>::new().unwrap();
        let mut desktop = Desktop::new(display.handle()).unwrap();
        desktop.config.mouse_bindings = vec![
            MouseBinding::parse("default", "none,btn_side,setkeymode,resize").unwrap(),
            MouseBinding::parse("resize", "none,btn_extra,setkeymode,default").unwrap(),
        ];
        assert!(!desktop.dispatch_mouse_binding(0x114));
        assert!(desktop.dispatch_mouse_binding(0x113));
        assert_eq!(desktop.key_mode, "resize");
        assert!(!desktop.dispatch_mouse_binding(0x113));
        assert!(desktop.dispatch_mouse_binding(0x114));
        assert_eq!(desktop.key_mode, "default");
        desktop.forwarded_buttons.insert(0x110);
        desktop.release_host_input(120);
        assert!(desktop.forwarded_buttons.is_empty());
    }

    #[test]
    fn wheel_timeout_tracks_suppressed_ticks_and_reversals() {
        let mut last = None;
        for (time, positive, expected) in [
            (u32::MAX - 10, true, true),
            (3, true, false),
            (103, true, false),
            (104, false, true),
            (205, false, true),
        ] {
            assert_eq!(super::axis_due(&mut last, time, positive, 100), expected);
        }
    }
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
            clamp_point_to_regions((1920.5, 500.0).into(), regions),
            Point::from((1920.5, 500.0))
        );
        let top_left = clamp_point_to_regions((-10.0, -5.0).into(), regions);
        assert_eq!(top_left, Point::from((0.0, 0.0)));

        let below_first = clamp_point_to_regions((500.0, 1200.0).into(), regions);
        assert!((below_first.x - 500.0).abs() < 1e-6);
        assert!(below_first.y < 1080.0 && below_first.y > 1079.9);
    }

    #[test]
    fn evaluate_key_bindings_matches_multi_keysyms_and_terminates_chains() {
        use crate::config::binding::{BindFlags, KeyBinding, KeyMatch};

        let alt = BindModifiers {
            alt: true,
            ..Default::default()
        };
        let multi_sym_bindings = vec![KeyBinding {
            mode: "default".to_owned(),
            is_common_mode: false,
            is_default_mode: true,
            flags: BindFlags {
                sym: true,
                ..Default::default()
            },
            mods: alt,
            key: KeyMatch::Sym {
                keysym: Keysym::new(keysyms::KEY_j),
                unresolved: false,
            },
            action: DispatchAction::MasterCount(1),
            file: None,
            line: 1,
        }];
        let syms = [
            Keysym::new(keysyms::KEY_Cyrillic_o),
            Keysym::new(keysyms::KEY_j),
        ];
        for is_repeat in [false, true] {
            let (actions, swallow) = evaluate_key_bindings(
                &multi_sym_bindings,
                "default",
                Keycode::new(44),
                alt,
                &syms,
                false,
                is_repeat,
                false,
            );
            assert!(swallow);
            assert_eq!(actions, vec![DispatchAction::MasterCount(1)]);
        }

        let make_chain = |terminator: DispatchAction| {
            let sym = Keysym::new(keysyms::KEY_c);
            let binding = |action| KeyBinding {
                mode: "default".to_owned(),
                is_common_mode: false,
                is_default_mode: true,
                flags: BindFlags {
                    sym: true,
                    allow_conflict: true,
                    ..Default::default()
                },
                mods: alt,
                key: KeyMatch::Sym {
                    keysym: sym,
                    unresolved: false,
                },
                action,
                file: None,
                line: 1,
            };
            vec![
                binding(DispatchAction::MasterCount(1)),
                binding(terminator),
                binding(DispatchAction::MasterCount(99)),
            ]
        };

        for terminator in [
            DispatchAction::SetKeyMode("resize".to_owned()),
            DispatchAction::ReloadConfig(None),
            DispatchAction::ChangeVt(2),
        ] {
            let chain = make_chain(terminator.clone());
            let (actions, swallow) = evaluate_key_bindings(
                &chain,
                "default",
                Keycode::new(54),
                alt,
                &[Keysym::new(keysyms::KEY_c)],
                false,
                true,
                false,
            );
            assert!(swallow);
            assert_eq!(actions, vec![DispatchAction::MasterCount(1), terminator]);
        }
    }
}
