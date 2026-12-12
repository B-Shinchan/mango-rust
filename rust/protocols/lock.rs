//! Session lock. Only acknowledge after each output presents a protected frame.
//! The owner resource remains recorded after disconnect so a crash fails closed.
use super::{ClientState, Desktop};
use crate::keyboard_focus::KeyboardFocus;
use smithay::{
    input::pointer::{CursorImageStatus, MotionEvent},
    output::Output,
    reexports::{
        wayland_protocols::ext::session_lock::v1::server::{
            ext_session_lock_manager_v1::ExtSessionLockManagerV1 as Manager,
            ext_session_lock_surface_v1::ExtSessionLockSurfaceV1 as Surface,
            ext_session_lock_v1::{self as lock, ExtSessionLockV1 as Lock},
        },
        wayland_server::{
            Client, DataInit, Dispatch, DisplayHandle, Resource, delegate_dispatch,
            delegate_global_dispatch,
            protocol::{wl_output::WlOutput, wl_surface::WlSurface},
        },
    },
    utils::{Logical, SERIAL_COUNTER, Size},
    wayland::session_lock::{
        ExtLockSurfaceUserData, LockSurface, SessionLockHandler, SessionLockManagerGlobalData,
        SessionLockManagerState as Protocol, SessionLockState, SessionLocker,
    },
};

fn acknowledge_output<T: PartialEq>(
    waiting: &mut Vec<T>,
    output: &T,
    expected: u64,
    submitted: Option<u64>,
) -> bool {
    if submitted != Some(expected) {
        return false;
    }
    let Some(index) = waiting.iter().position(|o| o == output) else {
        return false;
    };
    waiting.swap_remove(index);
    waiting.is_empty()
}

pub(crate) struct Session {
    protocol: Protocol,
    owner: Option<Lock>,
    pending: Option<SessionLocker>,
    waiting: Vec<Output>,
    surfaces: Vec<(Output, LockSurface, Size<u32, Logical>)>,
    generation: u64,
}
impl Session {
    pub(crate) fn new(display: &DisplayHandle) -> Self {
        // Keep this unavailable to normal desktops until the hardware lock suite passes.
        let testing = std::env::var_os("MANGO_TEST_SESSION_LOCK").is_some_and(|s| s == "1");
        Self {
            protocol: Protocol::new::<Desktop, _>(display, move |client| {
                testing && ClientState::can_manage_clipboard(client)
            }),
            owner: None,
            pending: None,
            waiting: Vec::new(),
            surfaces: Vec::new(),
            generation: 0,
        }
    }
    pub(crate) fn active(&self) -> bool {
        self.owner.is_some()
    }
    pub(crate) fn frame(&self) -> Option<u64> {
        self.active().then_some(self.generation)
    }
    pub(crate) fn surface(&self, output: &Output) -> Option<&WlSurface> {
        self.surfaces
            .iter()
            .find(|(o, s, _)| o == output && s.alive())
            .map(|(_, s, _)| s.wl_surface())
    }
    pub(crate) fn presented(&mut self, output: &Output, generation: Option<u64>) {
        if self.pending.is_some()
            && acknowledge_output(&mut self.waiting, output, self.generation, generation)
            && let Some(lock) = self.pending.take()
        {
            lock.lock();
        }
    }
    pub(crate) fn add_output(&mut self, output: &Output) {
        if self.pending.is_some() && !self.waiting.contains(output) {
            self.waiting.push(output.clone());
        }
    }
    pub(crate) fn remove_output(&mut self, output: &Output) {
        self.surfaces.retain(|(o, _, _)| o != output);
        self.presented(output, self.frame());
    }
    pub(crate) fn resize(&mut self, output: &Output, size: Size<i32, Logical>) {
        let size = Size::from((size.w.max(1) as u32, size.h.max(1) as u32));
        for (o, s, old) in &mut self.surfaces {
            if o == output && s.alive() && *old != size {
                *old = size;
                s.with_pending_state(|p| p.size = Some(size));
                s.send_configure();
            }
        }
    }
}

impl Desktop {
    pub(crate) fn focus_locker(&mut self) {
        if !self.session_lock.active() {
            return;
        }
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        let target = self
            .space
            .output_under(self.pointer_location())
            .find_map(|o| self.session_lock.surface(o))
            .or_else(|| {
                self.space
                    .outputs()
                    .find_map(|o| self.session_lock.surface(o))
            })
            .cloned()
            .map(KeyboardFocus::Wayland);
        if keyboard.current_focus() != target {
            keyboard.set_focus(self, target, SERIAL_COUNTER.next_serial());
        }
    }
    fn clear_seat(&mut self) {
        self.release_host_input(self.last_input_time);
        if let Some(k) = self.seat.get_keyboard() {
            k.unset_grab(self);
            k.set_focus(self, None, SERIAL_COUNTER.next_serial());
        }
        if let Some(p) = self.seat.get_pointer() {
            let serial = SERIAL_COUNTER.next_serial();
            p.unset_grab(self, serial, self.last_input_time);
            p.motion(
                self,
                None,
                &MotionEvent {
                    serial,
                    time: self.last_input_time,
                    location: p.current_location(),
                },
            );
            p.frame(self);
        }
        self.cursor_status = CursorImageStatus::default_named();
    }
}

impl SessionLockHandler for Desktop {
    fn lock_state(&mut self) -> &mut Protocol {
        &mut self.session_lock.protocol
    }
    fn lock(&mut self, confirmation: SessionLocker) {
        if self.session_lock.active() || self.space.outputs().next().is_none() {
            return;
        }
        self.clear_seat();
        self.session_lock.generation = self.session_lock.generation.wrapping_add(1);
        self.session_lock.owner = Some(confirmation.ext_session_lock().clone());
        self.session_lock.pending = Some(confirmation);
        self.session_lock.waiting = self.space.outputs().cloned().collect();
    }
    fn unlock(&mut self) {
        self.clear_seat();
        self.session_lock.owner = None;
        self.session_lock.surfaces.clear();
        self.relayout();
    }
    fn new_surface(&mut self, s: LockSurface, resource: WlOutput) {
        let Some(output) = Output::from_resource(&resource) else {
            return;
        };
        let Some(bounds) = self.space.output_geometry(&output) else {
            return;
        };
        let size = Size::from((bounds.size.w.max(1) as u32, bounds.size.h.max(1) as u32));
        s.with_pending_state(|p| p.size = Some(size));
        self.session_lock.surfaces.push((output, s, size));
    }
}

// Gate requests on the exact accepted lock object before delegating to Smithay.
delegate_global_dispatch!(Desktop: [Manager:SessionLockManagerGlobalData] => Protocol);
delegate_dispatch!(Desktop: [Manager:()] => Protocol);
delegate_dispatch!(Desktop: [Surface:ExtLockSurfaceUserData] => Protocol);
impl Dispatch<Lock, SessionLockState> for Desktop {
    fn request(
        state: &mut Self,
        client: &Client,
        resource: &Lock,
        request: lock::Request,
        data: &SessionLockState,
        dh: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if state.session_lock.owner.as_ref() != Some(resource) {
            if !matches!(request, lock::Request::Destroy) {
                resource.post_error(lock::Error::InvalidUnlock, "not the session lock owner");
            }
            return;
        }
        if matches!(request, lock::Request::UnlockAndDestroy)
            && state.session_lock.pending.is_some()
        {
            resource.post_error(lock::Error::InvalidUnlock, "lock was not acknowledged");
            return;
        }
        <Protocol as Dispatch<Lock, SessionLockState, Desktop>>::request(
            state, client, resource, request, data, dh, init,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::acknowledge_output;
    #[test]
    fn lock_requires_current_protected_frames_for_every_output() {
        let mut waiting = vec![1, 2];
        assert!(!acknowledge_output(&mut waiting, &1, 5, None));
        assert!(!acknowledge_output(&mut waiting, &1, 5, Some(4)));
        assert_eq!(waiting.len(), 2);
        assert!(!acknowledge_output(&mut waiting, &2, 5, Some(5)));
        waiting.push(3);
        assert!(!acknowledge_output(&mut waiting, &2, 5, Some(5)));
        assert!(!acknowledge_output(&mut waiting, &1, 5, Some(5)));
        assert!(acknowledge_output(&mut waiting, &3, 5, Some(5)));
        assert!(!acknowledge_output(&mut waiting, &3, 5, Some(5)));
    }
}
