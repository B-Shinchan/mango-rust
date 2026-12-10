use super::*;

#[test]
fn a_top_panel_reserves_its_zone_and_margin_on_its_own_output() {
    let mut output = Geometry::new((1280, 0).into(), (800, 600).into());
    let mut panel = LayerSurfaceCachedState {
        anchor: Anchor::TOP | Anchor::LEFT | Anchor::RIGHT,
        size: (0, 30).into(),
        exclusive_zone: ExclusiveZone::Exclusive(30),
        ..Default::default()
    };
    panel.margin.top = 4;
    panel.margin.left = 10;
    panel.margin.right = 20;
    assert_eq!(
        layer_geometry(output, panel),
        Geometry::new((1290, 4).into(), (770, 30).into())
    );
    reserve_space(&mut output, panel);
    assert_eq!(output, Geometry::new((1280, 34).into(), (800, 566).into()));
}

#[test]
fn only_a_single_edge_can_reserve_space_and_reservations_stop_at_the_output_edge() {
    let mut output = Geometry::from_size((16, 12).into());
    let mut panel = LayerSurfaceCachedState {
        anchor: Anchor::RIGHT | Anchor::TOP,
        exclusive_zone: ExclusiveZone::Exclusive(100),
        ..Default::default()
    };
    reserve_space(&mut output, panel);
    assert_eq!(output, Geometry::from_size((16, 12).into()));
    panel.anchor = Anchor::LEFT;
    reserve_space(&mut output, panel);
    assert_eq!(output, Geometry::new((16, 0).into(), (0, 12).into()));
}

#[test]
fn a_wayland_panel_maps_reserves_space_and_releases_focus_on_unmap() {
    use std::{
        os::unix::net::UnixStream,
        sync::{Arc, mpsc},
        thread,
    };

    use smithay::{
        output::{Mode, PhysicalProperties, Subpixel},
        reexports::wayland_server::Display,
    };
    use wayland_client::{
        Connection, Dispatch, delegate_noop,
        globals::{GlobalListContents, registry_queue_init},
        protocol::{wl_buffer, wl_compositor, wl_registry, wl_shm, wl_shm_pool, wl_surface},
    };
    use wayland_protocols_wlr::layer_shell::v1::client::{
        zwlr_layer_shell_v1, zwlr_layer_surface_v1,
    };

    #[derive(Default)]
    struct Client {
        configures: Vec<(u32, u32)>,
    }
    impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Client {
        fn event(
            _: &mut Self,
            _: &wl_registry::WlRegistry,
            _: wl_registry::Event,
            _: &GlobalListContents,
            _: &Connection,
            _: &wayland_client::QueueHandle<Self>,
        ) {
        }
    }
    impl Dispatch<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, ()> for Client {
        fn event(
            client: &mut Self,
            surface: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
            event: zwlr_layer_surface_v1::Event,
            _: &(),
            _: &Connection,
            _: &wayland_client::QueueHandle<Self>,
        ) {
            if let zwlr_layer_surface_v1::Event::Configure {
                serial,
                width,
                height,
            } = event
            {
                client.configures.push((width, height));
                surface.ack_configure(serial);
            }
        }
    }
    delegate_noop!(Client: ignore wl_compositor::WlCompositor);
    delegate_noop!(Client: ignore wl_surface::WlSurface);
    delegate_noop!(Client: ignore wl_shm::WlShm);
    delegate_noop!(Client: ignore wl_shm_pool::WlShmPool);
    delegate_noop!(Client: ignore wl_buffer::WlBuffer);
    delegate_noop!(Client: ignore zwlr_layer_shell_v1::ZwlrLayerShellV1);

    let (server_socket, client_socket) = UnixStream::pair().unwrap();
    let (query, requests) = mpsc::channel::<mpsc::Sender<(Geometry, bool)>>();
    let (ready, started) = mpsc::channel();
    let server = thread::spawn(move || {
        let mut display = Display::<Desktop>::new().unwrap();
        let mut desktop = Desktop::new(display.handle()).unwrap();
        let output = Output::new(
            "test-output".into(),
            PhysicalProperties {
                size: (0, 0).into(),
                subpixel: Subpixel::Unknown,
                make: "test".into(),
                model: "test".into(),
            },
        );
        let mode = Mode {
            size: (800, 600).into(),
            refresh: 60_000,
        };
        output.change_current_state(Some(mode), None, None, None);
        desktop.space.map_output(&output, (0, 0));
        desktop.apply_tag_rules_for_output(&output);
        display
            .handle()
            .insert_client(
                server_socket,
                Arc::new(crate::protocols::ClientState::default()),
            )
            .unwrap();
        ready.send(()).unwrap();
        loop {
            display.dispatch_clients(&mut desktop).unwrap();
            display.flush_clients().unwrap();
            match requests.recv_timeout(Duration::from_millis(1)) {
                Ok(reply) => {
                    let full = desktop.space.output_geometry(&output).unwrap();
                    let area = desktop.layers.arrange(&output, full);
                    let focused = desktop
                        .seat
                        .get_keyboard()
                        .unwrap()
                        .current_focus()
                        .is_some();
                    let _ = reply.send((area, focused));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
    });
    started.recv_timeout(Duration::from_secs(5)).unwrap();
    let snapshot = || {
        let (reply, result) = mpsc::channel();
        query.send(reply).unwrap();
        result.recv_timeout(Duration::from_secs(5)).unwrap()
    };

    let connection = Connection::from_socket(client_socket).unwrap();
    let (globals, mut queue) = registry_queue_init::<Client>(&connection).unwrap();
    let handle = queue.handle();
    let compositor: wl_compositor::WlCompositor = globals.bind(&handle, 1..=1, ()).unwrap();
    let shell: zwlr_layer_shell_v1::ZwlrLayerShellV1 = globals.bind(&handle, 1..=1, ()).unwrap();
    let shm: wl_shm::WlShm = globals.bind(&handle, 1..=1, ()).unwrap();
    let surface = compositor.create_surface(&handle, ());
    let panel = shell.get_layer_surface(
        &surface,
        None,
        zwlr_layer_shell_v1::Layer::Top,
        "test-panel".into(),
        &handle,
        (),
    );
    let configure_panel = || {
        panel.set_anchor(
            zwlr_layer_surface_v1::Anchor::Top
                | zwlr_layer_surface_v1::Anchor::Left
                | zwlr_layer_surface_v1::Anchor::Right,
        );
        panel.set_size(0, 30);
        panel.set_exclusive_zone(30);
        panel.set_keyboard_interactivity(zwlr_layer_surface_v1::KeyboardInteractivity::Exclusive);
        surface.commit();
    };
    let mut client = Client::default();
    let full = Geometry::from_size((800, 600).into());
    let reserved = Geometry::new((0, 30).into(), (800, 570).into());
    configure_panel();
    queue.roundtrip(&mut client).unwrap();
    assert_eq!(client.configures, [(800, 30)]);
    assert_eq!(snapshot(), (full, false));

    let file = tempfile::tempfile().unwrap();
    file.set_len(800 * 30 * 4).unwrap();
    let pool = shm.create_pool(std::os::fd::AsFd::as_fd(&file), 800 * 30 * 4, &handle, ());
    let buffer = pool.create_buffer(0, 800, 30, 800 * 4, wl_shm::Format::Argb8888, &handle, ());
    surface.attach(Some(&buffer), 0, 0);
    surface.commit();
    queue.roundtrip(&mut client).unwrap();
    assert_eq!(snapshot(), (reserved, true));

    surface.attach(None, 0, 0);
    surface.commit();
    queue.roundtrip(&mut client).unwrap();
    assert_eq!(snapshot(), (full, false));

    configure_panel();
    queue.roundtrip(&mut client).unwrap();
    assert_eq!(client.configures, [(800, 30), (800, 30)]);
    surface.attach(Some(&buffer), 0, 0);
    surface.commit();
    queue.roundtrip(&mut client).unwrap();
    assert_eq!(snapshot(), (reserved, true));
    panel.destroy();
    queue.roundtrip(&mut client).unwrap();
    assert_eq!(snapshot(), (full, false));

    drop(query);
    server.join().unwrap();
}
