//! Idle deadlines shared by the native and nested dispatch loops.
use super::Desktop;
use smithay::{
    reexports::wayland_server::{
        Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
        protocol::wl_surface::WlSurface,
    },
    wayland::{
        compositor::get_parent,
        idle_inhibit::{IdleInhibitHandler, IdleInhibitManagerState},
    },
};
use std::time::{Duration, Instant};
use wayland_protocols::ext::idle_notify::v1::server::{
    ext_idle_notification_v1::{self as notification, ExtIdleNotificationV1 as Notification},
    ext_idle_notifier_v1::{self as notifier, ExtIdleNotifierV1 as Notifier},
};

struct Deadline {
    timeout: Duration,
    since: Instant,
    idle: bool,
    input_only: bool,
}
impl Deadline {
    fn remaining(&self, now: Instant, inhibited: bool) -> Option<Duration> {
        if self.idle || (inhibited && !self.input_only) {
            return None;
        }
        Some(
            self.timeout
                .saturating_sub(now.saturating_duration_since(self.since)),
        )
    }
    fn reset(&mut self, now: Instant) -> bool {
        self.since = now;
        std::mem::take(&mut self.idle)
    }
}

#[derive(Default)]
pub(crate) struct Idle {
    inhibitors: Vec<WlSurface>,
    timers: Vec<(Notification, Deadline)>,
    inhibited: bool,
}
impl Idle {
    pub(crate) fn new(display: &DisplayHandle) -> Self {
        IdleInhibitManagerState::new::<Desktop>(display);
        display.create_global::<Desktop, Notifier, _>(2, ());
        Self::default()
    }
    pub(crate) fn activity(&mut self, now: Instant) {
        for (resource, timer) in &mut self.timers {
            if timer.reset(now) && resource.is_alive() {
                resource.resumed();
            }
        }
    }
}

impl Desktop {
    pub(crate) fn poll_idle(&mut self, now: Instant) -> Option<Duration> {
        self.idle.inhibitors.retain(Resource::is_alive);
        self.idle.timers.retain(|(r, _)| r.is_alive());
        if self.idle.timers.is_empty() {
            return None;
        }
        let inhibited = (self.config.layout.idle_inhibit_when_fullscreen
            && self
                .space
                .outputs()
                .any(|o| self.fullscreen_window(o).is_some()))
            || self.idle.inhibitors.iter().any(|s| {
                if self.config.layout.idle_inhibit_ignore_visible {
                    return true;
                }
                let mut root = s.clone();
                while let Some(parent) = get_parent(&root) {
                    root = parent;
                }
                self.layers.geometry(&root).is_some()
                    || self.space.elements().any(|window| {
                        let mut found = false;
                        window.with_surfaces(|surface, _| found |= surface == &root);
                        found
                    })
            });
        let changed = self.idle.inhibited != inhibited;
        self.idle.inhibited = inhibited;
        let mut next = None;
        for (resource, timer) in &mut self.idle.timers {
            if changed && !timer.input_only && timer.reset(now) {
                resource.resumed();
            }
            if let Some(delay) = timer.remaining(now, inhibited) {
                if delay.is_zero() {
                    resource.idled();
                    timer.idle = true;
                } else {
                    next = Some(delay.min(next.unwrap_or(delay)));
                }
            }
        }
        next
    }
}
impl IdleInhibitHandler for Desktop {
    fn inhibit(&mut self, surface: WlSurface) {
        self.idle.inhibitors.push(surface);
    }
    fn uninhibit(&mut self, surface: WlSurface) {
        if let Some(i) = self.idle.inhibitors.iter().position(|s| s == &surface) {
            self.idle.inhibitors.swap_remove(i);
        }
    }
}
smithay::delegate_idle_inhibit!(Desktop);

impl GlobalDispatch<Notifier, ()> for Desktop {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        r: New<Notifier>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(r, ());
    }
}
impl Dispatch<Notifier, ()> for Desktop {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &Notifier,
        req: notifier::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        let (id, timeout, input_only) = match req {
            notifier::Request::GetIdleNotification { id, timeout, .. } => (id, timeout, false),
            notifier::Request::GetInputIdleNotification { id, timeout, .. } => (id, timeout, true),
            _ => return,
        };
        state.idle.timers.push((
            init.init(id, ()),
            Deadline {
                timeout: Duration::from_millis(timeout.into()),
                since: Instant::now(),
                idle: false,
                input_only,
            },
        ));
    }
}
impl Dispatch<Notification, ()> for Desktop {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &Notification,
        _: notification::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn input_only_deadlines_ignore_inhibition_and_resume_once() {
        let start = Instant::now();
        let timeout = Duration::from_secs(2);
        let mut d = Deadline {
            timeout,
            since: start,
            idle: false,
            input_only: false,
        };
        let end = start + timeout;
        assert_eq!(d.remaining(end, true), None);
        d.input_only = true;
        assert_eq!(d.remaining(end, true), Some(Duration::ZERO));
        d.idle = true;
        assert_eq!(d.remaining(end, false), None);
        assert!(d.reset(end));
        assert!(!d.reset(end));
        assert_eq!(d.remaining(end, false), Some(timeout));
    }
}
