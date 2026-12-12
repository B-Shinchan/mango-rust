use std::{
    error::Error,
    ffi::OsString,
    io::{self, Write},
    os::{fd::AsFd, unix::net::UnixStream},
    sync::Arc,
    time::{Duration, Instant},
};

use smithay::{
    backend::{
        renderer::{damage::OutputDamageTracker, gles::GlesRenderer},
        winit::{self, WinitEvent, WinitGraphicsBackend},
    },
    desktop::space::SpaceRenderElements,
    output::{Mode, Output, PhysicalProperties, Subpixel},
    reexports::{
        calloop::{EventLoop, Interest, Mode as PollMode, PostAction, generic::Generic},
        wayland_server::Display,
        winit::raw_window_handle::{HasWindowHandle, RawWindowHandle},
    },
    utils::{Rectangle, Transform},
    wayland::socket::ListeningSocketSource,
};

use crate::{
    config::MangoConfig, desktop::Desktop, ipc, layer_shell::LayerPass, protocols::ClientState,
};

const REFRESH_HZ: u64 = 60;
const FRAME_INTERVAL: Duration = Duration::from_nanos(1_000_000_000 / REFRESH_HZ);

// None means the host owns the next wakeup. A zero timeout here would
// spin calloop for the entire time an occluded surface is throttled.
struct FrameClock(Option<Instant>);

impl FrameClock {
    fn timeout(&self, dirty: bool, now: Instant) -> Option<Duration> {
        self.0
            .filter(|_| dirty)
            .map(|at| at.saturating_duration_since(now))
    }

    fn presented(&mut self, now: Instant, await_callback: bool) {
        self.0 = (!await_callback).then_some(now + FRAME_INTERVAL);
    }

    fn redraw(&mut self, now: Instant) {
        self.0.get_or_insert(now);
    }
}

#[derive(Default)]
pub(crate) struct Ready {
    clients: Vec<UnixStream>,
    wayland: bool,
    host: Vec<WinitEvent>,
    pub(crate) ipc: ipc::Events,
}

impl ipc::HasIpcEvents for Ready {
    fn ipc_events_mut(&mut self) -> &mut ipc::Events {
        &mut self.ipc
    }
}

#[allow(dead_code)]
pub(crate) fn run(command: &[OsString], config: MangoConfig) -> Result<(), Box<dyn Error>> {
    run_with_readiness(command, None, config)
}

pub(crate) fn run_with_readiness(
    command: &[OsString],
    readiness_fd: Option<i32>,
    config: MangoConfig,
) -> Result<(), Box<dyn Error>> {
    let mut event_loop: EventLoop<Ready> = EventLoop::try_new()?;
    let mut display = Display::<Desktop>::new()?;
    let mut desktop = Desktop::new_with_config(display.handle(), config)?;
    let (mut backend, host) = winit::init::<GlesRenderer>()?;
    backend.window().set_title("Mango Rust");

    let mode = Mode {
        size: backend.window_size(),
        refresh: (REFRESH_HZ * 1000) as i32,
    };
    let output = Output::new(
        "MANGO-NESTED-1".into(),
        PhysicalProperties {
            size: (0, 0).into(),
            subpixel: Subpixel::Unknown,
            make: "Mango Rust".into(),
            model: "Nested".into(),
        },
    );
    output.create_global::<Desktop>(&desktop.display);
    output.change_current_state(
        Some(mode),
        Some(Transform::Flipped180),
        None,
        Some((0, 0).into()),
    );
    output.set_preferred(mode);
    desktop.space.map_output(&output, (0, 0));
    desktop.apply_tag_rules_for_output(&output);
    let mut last_lock_frame = None;
    let mut damage = OutputDamageTracker::from_output(&output);

    let socket = ListeningSocketSource::new_auto()?;
    let socket_name = socket.socket_name().to_owned();
    let handle = event_loop.handle();
    handle.insert_source(socket, |stream, _, ready| ready.clients.push(stream))?;
    let display_fd = display.as_fd().try_clone_to_owned()?;
    handle.insert_source(
        Generic::new(display_fd, Interest::READ, PollMode::Level),
        |_, _, ready| {
            ready.wayland = true;
            Ok(PostAction::Continue)
        },
    )?;
    handle.insert_source(host, |event, _, ready| ready.host.push(event))?;
    let mut ipc = ipc::Server::bind(&handle)?;

    let mut x11 = crate::x11::Runtime::start(&desktop, &handle);
    desktop.set_session_env(
        crate::backend::BackendKind::Nested,
        socket_name.clone(),
        ipc.path().to_path_buf(),
        x11.display().map(OsString::from),
    );
    desktop.run_startup_commands();
    crate::backend::notify_readiness_fd(readiness_fd);
    crate::backend::spawn_client(
        command,
        &socket_name,
        ipc.path(),
        x11.display(),
        &desktop.spawn_environment(),
    )?;
    println!("WAYLAND_DISPLAY={}", socket_name.to_string_lossy());
    println!("MANGO_INSTANCE_SIGNATURE={}", ipc.path().display());
    if let Some(display) = x11.display() {
        println!("DISPLAY={}", display.to_string_lossy());
    }
    io::stdout().flush()?;

    let start = Instant::now();
    let mut ready = Ready::default();
    let wayland_host = matches!(
        backend.window().window_handle()?.as_raw(),
        RawWindowHandle::Wayland(_)
    );
    let mut clock = FrameClock(Some(start));
    let mut redraw_pending = true;
    loop {
        // X11 hosts can acknowledge swaps without providing a frame clock.
        // Coalesce client commits into at most one presentation per refresh.
        let now = Instant::now();
        let frame_timeout = clock.timeout(redraw_pending, now);
        let repeat_timeout = desktop.next_shortcut_repeat_timeout(now);
        let timeout = match (frame_timeout, repeat_timeout) {
            (Some(frame), Some(repeat)) => Some(frame.min(repeat)),
            (frame, repeat) => frame.or(repeat),
        };
        let idle_timeout = desktop.poll_idle(now);
        display.flush_clients()?;
        event_loop.dispatch(timeout.into_iter().chain(idle_timeout).min(), &mut ready)?;
        for stream in ready.clients.drain(..) {
            let client_state = Arc::new(ClientState::for_connection(&stream));
            if let Err(error) = desktop.display.insert_client(stream, client_state) {
                eprintln!("mango-rust: could not accept client: {error}");
            }
        }
        if std::mem::take(&mut ready.wayland) {
            display.dispatch_clients(&mut desktop)?;
            redraw_pending = true;
        }
        redraw_pending |= x11.dispatch(&mut desktop);
        for event in ready.host.drain(..) {
            match event {
                WinitEvent::CloseRequested => return Ok(()),
                WinitEvent::Focus(false) => {
                    desktop.release_host_input(start.elapsed().as_millis() as u32);
                }
                WinitEvent::Input(event) => {
                    desktop.input(event);
                    redraw_pending = true;
                }
                WinitEvent::Resized { size, .. } if size.w > 0 && size.h > 0 => {
                    output.change_current_state(Some(Mode { size, ..mode }), None, None, None);
                    desktop.relayout();
                    desktop.reconcile_output_pointer();
                    redraw_pending = true;
                }
                WinitEvent::Redraw => {
                    clock.redraw(Instant::now());
                    redraw_pending = true;
                }
                _ => {}
            }
        }
        redraw_pending |= desktop.process_shortcut_repeats(Instant::now());
        redraw_pending |= ipc.process(&mut ready.ipc, &mut desktop, &handle);
        ipc.publish(&desktop, &handle);
        if desktop.should_quit() {
            return Ok(());
        }
        if redraw_pending {
            desktop.sync_taskbars();
        }
        let now = Instant::now();
        if clock.timeout(redraw_pending, now) == Some(Duration::ZERO) {
            if last_lock_frame != desktop.session_lock.frame() {
                damage = OutputDamageTracker::from_output(&output);
                last_lock_frame = desktop.session_lock.frame();
            }
            let submitted = draw(
                &mut backend,
                &mut desktop,
                &output,
                &mut damage,
                now.duration_since(start),
            )?;
            // Smithay calls pre_present_notify only on submit. Winit holds
            // redraw requests until the Wayland host returns its frame callback.
            // Keep servicing clients and IPC even when the window is hidden.
            let await_callback = submitted && wayland_host;
            clock.presented(now, await_callback);
            if await_callback {
                backend.window().request_redraw();
            }
            redraw_pending = false;
        }
        display.flush_clients()?;
    }
}

fn draw(
    backend: &mut WinitGraphicsBackend<GlesRenderer>,
    desktop: &mut Desktop,
    output: &Output,
    damage: &mut OutputDamageTracker,
    elapsed: Duration,
) -> Result<bool, Box<dyn Error>> {
    let size = backend.window_size();
    if size.w <= 0 || size.h <= 0 {
        return Ok(false);
    }
    desktop.space.refresh();
    desktop.popups.cleanup();

    let damaged = {
        let buffer_age = backend.buffer_age().unwrap_or(0);
        let (renderer, mut framebuffer) = backend
            .bind()
            .map_err(|error| io::Error::other(format!("binding nested frame: {error}")))?;
        let origin = desktop
            .space
            .output_geometry(output)
            .unwrap_or_default()
            .loc;
        let fullscreen = desktop.fullscreen_window(output);
        let front = if fullscreen.is_some() {
            LayerPass::Overlay
        } else {
            LayerPass::Above
        };
        let mut elements: Vec<_> = if desktop.session_lock.active() {
            Vec::new()
        } else {
            desktop
                .layers
                .render_elements(renderer, output, origin, front)
                .into_iter()
                .map(SpaceRenderElements::Surface)
                .collect()
        };
        let clear_color = if desktop.session_lock.active() {
            if let Some(surface) = desktop.session_lock.surface(output) {
                use smithay::backend::renderer::element::{
                    Kind,
                    surface::{WaylandSurfaceRenderElement, render_elements_from_surface_tree},
                };
                let tree: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
                    render_elements_from_surface_tree(
                        renderer,
                        surface,
                        (0, 0),
                        output.current_scale().fractional_scale(),
                        1.0,
                        Kind::Unspecified,
                    );
                elements.extend(tree.into_iter().map(SpaceRenderElements::Surface));
            }
            [0., 0., 0., 1.]
        } else if let Some(window) = fullscreen {
            elements.extend(
                desktop
                    .fullscreen_elements(renderer, output, window, origin)
                    .into_iter()
                    .map(SpaceRenderElements::Surface),
            );
            [0.0, 0.0, 0.0, 1.0]
        } else {
            elements.extend(desktop.scene(renderer, output));
            elements.extend(
                desktop
                    .layers
                    .render_elements(renderer, output, origin, LayerPass::Below)
                    .into_iter()
                    .map(SpaceRenderElements::Surface),
            );
            desktop.config.layout.root_color.to_premultiplied()
        };
        damage
            .render_output(
                renderer,
                &mut framebuffer,
                buffer_age,
                &elements,
                clear_color,
            )?
            .damage
            .is_some()
    };
    if damaged {
        backend
            .submit(Some(&[Rectangle::from_size(size)]))
            .map_err(|error| io::Error::other(format!("presenting nested frame: {error}")))?;
    }

    if desktop.session_lock.active() {
        if damaged {
            desktop
                .session_lock
                .presented(output, desktop.session_lock.frame());
        }
        if let Some(surface) = desktop.session_lock.surface(output) {
            smithay::desktop::utils::send_frames_surface_tree(
                surface,
                output,
                elapsed,
                Some(Duration::ZERO),
                |_, _| Some(output.clone()),
            );
        }
        return Ok(damaged);
    }
    for window in desktop.space.elements() {
        window.send_frame(output, elapsed, Some(Duration::ZERO), |_, _| {
            Some(output.clone())
        });
    }
    desktop.layers.send_frames(output, elapsed);
    Ok(damaged)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn throttled_host_disarms_only_frame_deadline_until_redraw() {
        let start = Instant::now();
        let mut clock = FrameClock(Some(start));
        clock.presented(start, true);
        let later = start + Duration::from_secs(3);
        assert_eq!(clock.timeout(true, later), None);
        clock.redraw(later);
        assert_eq!(clock.timeout(true, later), Some(Duration::ZERO));
        // No submit means no host callback. Keep the timer for X11 too.
        clock.presented(later, false);
        clock.redraw(later);
        assert_eq!(clock.timeout(false, later), None);
        assert_eq!(clock.timeout(true, later), Some(FRAME_INTERVAL));
        assert_eq!(
            clock.timeout(true, later + FRAME_INTERVAL),
            Some(Duration::ZERO)
        );
    }
}
