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
    wayland::pointer_constraints::{PointerConstraint, with_pointer_constraint},
};

use crate::{
    config::binding::{AxisDirection, BindModifiers, GestureDirection, SwitchEventKind},
    desktop::{Desktop, SwipeGestureState},
    dispatch::DispatchAction,
};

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

/// Resolves the dominant scroll axis direction from vertical/horizontal scroll deltas.
pub(crate) fn axis_direction_from_deltas(horiz: f64, vert: f64) -> Option<AxisDirection> {
    if vert == 0.0 && horiz == 0.0 {
        return None;
    }
    if vert.abs() >= horiz.abs() {
        if vert < 0.0 {
            Some(AxisDirection::Up)
        } else {
            Some(AxisDirection::Down)
        }
    } else if horiz < 0.0 {
        Some(AxisDirection::Left)
    } else {
        Some(AxisDirection::Right)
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
    fn current_modifiers(&self) -> BindModifiers {
        self.seat
            .get_keyboard()
            .map(|kbd| BindModifiers::from_smithay(kbd.modifier_state()))
            .unwrap_or_default()
    }

    pub(crate) fn trigger_mouse_binding(&mut self, button_code: u32, state: ButtonState) -> bool {
        if state == ButtonState::Released {
            let intercepted = self.held_mouse_bindings.remove(&button_code);
            if intercepted {
                self.finish_drag(Some(button_code));
            }
            return intercepted;
        }
        let mods = self.current_modifiers();
        let matched = self
            .config
            .mouse_bindings
            .iter()
            .find(|b| b.matches_mode(&self.key_mode) && b.mods == mods && b.button.0 == button_code)
            .map(|b| b.action.clone());
        let Some(action) = matched else {
            return false;
        };
        self.held_mouse_bindings.insert(button_code);
        match action {
            DispatchAction::MoveResize(mode) => {
                self.start_compositor_drag(mode, button_code);
            }
            other => {
                if let Err(err) = self.execute_dispatch(other, None) {
                    tracing::warn!("mousebind dispatch failed: {err}");
                }
            }
        }
        true
    }

    pub(crate) fn trigger_axis_binding(
        &mut self,
        direction: AxisDirection,
        time_msec: u32,
    ) -> bool {
        let mods = self.current_modifiers();
        let matched = self
            .config
            .axis_bindings
            .iter()
            .find(|b| b.matches_mode(&self.key_mode) && b.mods == mods && b.direction == direction)
            .map(|b| b.action.clone());
        let Some(action) = matched else {
            return false;
        };
        let timeout = self.config.layout.axis_bind_apply_timeout;
        if let Some(last_ms) = self.last_axis_bind_ms
            && time_msec.wrapping_sub(last_ms) < timeout
        {
            return true;
        }
        self.last_axis_bind_ms = Some(time_msec);
        if let Err(err) = self.execute_dispatch(action, None) {
            tracing::warn!("axisbind dispatch failed: {err}");
        }
        true
    }

    pub(crate) fn trigger_gesture_binding(
        &mut self,
        fingers: u32,
        direction: GestureDirection,
    ) -> bool {
        let mods = self.current_modifiers();
        let matched = self
            .config
            .gesture_bindings
            .iter()
            .find(|b| {
                b.matches_mode(&self.key_mode)
                    && b.mods == mods
                    && b.fingers == fingers
                    && b.direction == direction
            })
            .map(|b| b.action.clone());
        let Some(action) = matched else {
            return false;
        };
        if let Err(err) = self.execute_dispatch(action, None) {
            tracing::warn!("gesturebind dispatch failed: {err}");
        }
        true
    }

    pub(crate) fn trigger_switch_binding(&mut self, event: SwitchEventKind) -> bool {
        let actions: Vec<DispatchAction> = self
            .config
            .switch_bindings
            .iter()
            .filter(|b| b.matches_mode(&self.key_mode) && b.event == event)
            .map(|b| b.action.clone())
            .collect();
        if actions.is_empty() {
            return false;
        }
        for action in actions {
            if let Err(err) = self.execute_dispatch(action, None) {
                tracing::warn!("switchbind dispatch failed: {err}");
            }
        }
        true
    }

    pub(crate) fn key(&mut self, code: Keycode, state: KeyState, time: u32) {
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        // Sample pre-key modifiers and repeat state before Smithay updates internal XKB state,
        // matching wlroots `handle_keyboard_key` ordering (`src/input/keyboard.c:728`).
        let prev_mods = BindModifiers::from_smithay(keyboard.modifier_state());
        let is_repeat = state == KeyState::Pressed && keyboard.pressed_keys().contains(&code);
        if state == KeyState::Pressed && !is_repeat {
            self.last_hold_keycode = Some(code);
        }

        let mut matched_actions: Vec<DispatchAction> = Vec::new();
        keyboard.input(
            self,
            code,
            state,
            SERIAL_COUNTER.next_serial(),
            time,
            |desktop, mods, key| {
                let syms = key.modified_syms();
                let mut forward_only = true;
                for binding in &desktop.config.key_bindings {
                    if state == KeyState::Released && !binding.flags.release {
                        continue;
                    }
                    if state == KeyState::Pressed && binding.flags.release {
                        continue;
                    }
                    if state == KeyState::Released && desktop.last_hold_keycode != Some(code) {
                        continue;
                    }
                    if !binding.matches_mode(&desktop.key_mode) {
                        continue;
                    }
                    if binding.mods != prev_mods || !binding.key.matches(code, &syms) {
                        continue;
                    }
                    if is_repeat && binding.flags.no_repeat {
                        if state == KeyState::Pressed && !binding.flags.pass {
                            forward_only = false;
                        }
                        break;
                    }
                    if !binding.flags.pass {
                        forward_only = false;
                        if state == KeyState::Pressed {
                            desktop.shortcuts.insert(code);
                        }
                    }
                    let stops_dispatch = matches!(
                        binding.action,
                        DispatchAction::SetKeyMode(_)
                            | DispatchAction::ReloadConfig(_)
                            | DispatchAction::ChangeVt(_)
                    );
                    matched_actions.push(binding.action.clone());
                    if stops_dispatch || !binding.flags.allow_conflict {
                        break;
                    }
                }

                if matched_actions.is_empty()
                    && state == KeyState::Pressed
                    && let Some(vt) = vt_for_key(key.modified_sym(), *mods)
                {
                    desktop.shortcuts.insert(code);
                    matched_actions.push(DispatchAction::ChangeVt(vt));
                    return FilterResult::Intercept(());
                }

                if state == KeyState::Released {
                    let swallowed_press = desktop.shortcuts.remove(&code);
                    if !forward_only || swallowed_press {
                        return FilterResult::Intercept(());
                    }
                    return FilterResult::Forward;
                }

                if !forward_only {
                    FilterResult::Intercept(())
                } else {
                    FilterResult::Forward
                }
            },
        );
        if state == KeyState::Released && self.last_hold_keycode == Some(code) {
            self.last_hold_keycode = None;
        }
        if matched_actions.is_empty() {
            return;
        }
        for action in matched_actions {
            if let Err(err) = self.execute_dispatch(action, None) {
                tracing::warn!("keybinding dispatch failed: {err}");
            }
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
        self.held_mouse_bindings.clear();
        self.active_swipe = None;
        self.last_hold_keycode = None;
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
                let under_origin = self.surface_under(origin);
                pointer.relative_motion(
                    self,
                    under_origin.clone(),
                    &RelativeMotionEvent {
                        delta,
                        delta_unaccel: event.delta_unaccel(),
                        utime: event.time(),
                    },
                );
                let mut point = clamp_point_to_space(&self.space, origin + delta);
                if let Some((ref surface, _)) = under_origin {
                    let mut locked = false;
                    let mut confined = false;
                    with_pointer_constraint(surface, &pointer, |constraint| {
                        if let Some(constraint) = constraint {
                            if !constraint.is_active() {
                                constraint.activate();
                            }
                            match &*constraint {
                                PointerConstraint::Locked(_) => locked = true,
                                PointerConstraint::Confined(_) => confined = true,
                            }
                        }
                    });
                    if locked {
                        point = origin;
                    } else if confined {
                        let still_inside = self
                            .surface_under(point)
                            .is_some_and(|(target, _)| &target == surface);
                        if !still_inside {
                            point = origin;
                        }
                    }
                }
                self.update_window_drag(point);
                if !self.is_dragging() && !pointer.is_grabbed() {
                    self.focus_window_under_pointer_sloppy(point);
                }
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
                if !self.is_dragging() && !pointer.is_grabbed() {
                    self.focus_window_under_pointer_sloppy(point);
                }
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
                let button_code = event.button_code();
                if event.state() == ButtonState::Pressed {
                    self.last_hold_keycode = None;
                }
                if self.trigger_mouse_binding(button_code, event.state()) {
                    pointer.motion(
                        self,
                        self.surface_under(location),
                        &MotionEvent {
                            location,
                            serial,
                            time,
                        },
                    );
                    pointer.frame(self);
                    return;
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
                }
                pointer.button(
                    self,
                    &ButtonEvent {
                        serial,
                        time,
                        button: button_code,
                        state: event.state(),
                    },
                );
                if event.state() == ButtonState::Released {
                    self.finish_drag(Some(button_code));
                }
                pointer.frame(self);
            }
            InputEvent::PointerAxis { event, .. } => {
                self.last_hold_keycode = None;
                let Some(pointer) = self.seat.get_pointer() else {
                    return;
                };
                let horiz = event
                    .amount(Axis::Horizontal)
                    .unwrap_or_else(|| event.amount_v120(Axis::Horizontal).unwrap_or(0.0) / 8.0);
                let vert = event
                    .amount(Axis::Vertical)
                    .unwrap_or_else(|| event.amount_v120(Axis::Vertical).unwrap_or(0.0) / 8.0);
                if let Some(dir) = axis_direction_from_deltas(horiz, vert)
                    && self.trigger_axis_binding(dir, event.time_msec())
                {
                    return;
                }
                let source = event.source();
                let mut frame = AxisFrame::new(event.time_msec()).source(source);
                let scroll_factor = if source == AxisSource::Finger {
                    self.config.input.trackpad_scroll_factor
                } else {
                    self.config.input.axis_scroll_factor
                };
                for axis in [Axis::Horizontal, Axis::Vertical] {
                    let discrete = event.amount_v120(axis);
                    let delta = event
                        .amount(axis)
                        .unwrap_or_else(|| discrete.unwrap_or(0.0) / 8.0)
                        * scroll_factor;
                    if delta != 0.0 {
                        frame = frame.value(axis, delta);
                        if let Some(value) = discrete {
                            frame = frame.v120(axis, (value * scroll_factor).round() as i32);
                        }
                    } else if source == AxisSource::Finger && event.amount(axis) == Some(0.0) {
                        frame = frame.stop(axis);
                    }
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
                    let _ = self.trigger_gesture_binding(swipe.fingers, dir);
                }
            }
            InputEvent::SwitchToggle { event, .. } if event.switch() == Some(Switch::Lid) => {
                let kind = match event.state() {
                    SwitchState::On => SwitchEventKind::Fold,
                    SwitchState::Off => SwitchEventKind::Unfold,
                };
                let _ = self.trigger_switch_binding(kind);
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

    #[test]
    fn axis_and_swipe_direction_resolution_honors_dominant_axis_and_threshold() {
        assert_eq!(
            axis_direction_from_deltas(0.0, -15.0),
            Some(AxisDirection::Up)
        );
        assert_eq!(
            axis_direction_from_deltas(0.0, 15.0),
            Some(AxisDirection::Down)
        );
        assert_eq!(
            axis_direction_from_deltas(-20.0, 5.0),
            Some(AxisDirection::Left)
        );
        assert_eq!(
            axis_direction_from_deltas(20.0, -5.0),
            Some(AxisDirection::Right)
        );
        assert_eq!(axis_direction_from_deltas(0.0, 0.0), None);

        assert_eq!(swipe_direction_from_delta(1.0, 1.0, 5.0), None);
        assert_eq!(
            swipe_direction_from_delta(-12.0, 3.0, 5.0),
            Some(GestureDirection::Left)
        );
        assert_eq!(
            swipe_direction_from_delta(12.0, -2.0, 5.0),
            Some(GestureDirection::Right)
        );
        assert_eq!(
            swipe_direction_from_delta(2.0, -18.0, 5.0),
            Some(GestureDirection::Up)
        );
        assert_eq!(
            swipe_direction_from_delta(-1.0, 18.0, 5.0),
            Some(GestureDirection::Down)
        );
    }
}
