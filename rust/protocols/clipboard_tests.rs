use std::{
    fs::File,
    io::Write,
    os::{fd::AsFd, unix::fs::FileExt, unix::net::UnixStream},
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};

use smithay::reexports::wayland_server::Display;
use wayland_client::{
    Connection, Dispatch, QueueHandle, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_registry, wl_seat},
};
use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1 as ext_device, ext_data_control_manager_v1 as ext_manager,
    ext_data_control_offer_v1 as ext_offer, ext_data_control_source_v1 as ext_source,
};
use wayland_protocols_wlr::data_control::v1::client::{
    zwlr_data_control_device_v1 as wlr_device, zwlr_data_control_manager_v1 as wlr_manager,
    zwlr_data_control_offer_v1 as wlr_offer,
};

use super::{ClientState, Desktop};

const CLIPBOARD_TEXT: &[u8] = b"Mango clipboard test";

#[derive(Default)]
struct ClipboardClient {
    primary: Option<wlr_offer::ZwlrDataControlOfferV1>,
    selection: Option<wlr_offer::ZwlrDataControlOfferV1>,
}

delegate_noop!(ClipboardClient: ignore wl_seat::WlSeat);
delegate_noop!(ClipboardClient: ignore ext_manager::ExtDataControlManagerV1);
delegate_noop!(ClipboardClient: ignore ext_offer::ExtDataControlOfferV1);
delegate_noop!(ClipboardClient: ignore wlr_manager::ZwlrDataControlManagerV1);
delegate_noop!(ClipboardClient: ignore wlr_offer::ZwlrDataControlOfferV1);

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for ClipboardClient {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ext_device::ExtDataControlDeviceV1, ()> for ClipboardClient {
    fn event(
        _: &mut Self,
        _: &ext_device::ExtDataControlDeviceV1,
        _: ext_device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }

    wayland_client::event_created_child!(ClipboardClient, ext_device::ExtDataControlDeviceV1, [
        ext_device::EVT_DATA_OFFER_OPCODE => (ext_offer::ExtDataControlOfferV1, ()),
    ]);
}

impl Dispatch<wlr_device::ZwlrDataControlDeviceV1, ()> for ClipboardClient {
    fn event(
        state: &mut Self,
        _: &wlr_device::ZwlrDataControlDeviceV1,
        event: wlr_device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wlr_device::Event::Selection { id } => state.selection = id,
            wlr_device::Event::PrimarySelection { id } => state.primary = id,
            _ => {}
        }
    }

    wayland_client::event_created_child!(ClipboardClient, wlr_device::ZwlrDataControlDeviceV1, [
        wlr_device::EVT_DATA_OFFER_OPCODE => (wlr_offer::ZwlrDataControlOfferV1, ()),
    ]);
}

impl Dispatch<ext_source::ExtDataControlSourceV1, ()> for ClipboardClient {
    fn event(
        _: &mut Self,
        _: &ext_source::ExtDataControlSourceV1,
        event: ext_source::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_source::Event::Send { mime_type, fd } = event {
            assert_eq!(mime_type, "text/plain");
            File::from(fd).write_all(CLIPBOARD_TEXT).unwrap();
        }
    }
}

#[test]
fn clipboard_managers_share_selection_on_permitted_connections() {
    let (server_socket, client_socket) = UnixStream::pair().unwrap();
    let (denied_server, denied_client) = UnixStream::pair().unwrap();
    let (stop, stopped) = mpsc::channel::<()>();
    let (ready, started) = mpsc::channel();
    let server = thread::spawn(move || {
        let mut display = Display::<Desktop>::new().unwrap();
        let mut desktop = Desktop::new(display.handle()).unwrap();
        let state = Arc::new(ClientState {
            can_manage_clipboard: true,
            ..ClientState::default()
        });
        display
            .handle()
            .insert_client(server_socket, state)
            .unwrap();
        display
            .handle()
            .insert_client(denied_server, Arc::new(ClientState::default()))
            .unwrap();
        ready.send(()).unwrap();
        loop {
            display.dispatch_clients(&mut desktop).unwrap();
            display.flush_clients().unwrap();
            if !matches!(
                stopped.recv_timeout(Duration::from_millis(1)),
                Err(mpsc::RecvTimeoutError::Timeout)
            ) {
                break;
            }
        }
    });
    started.recv_timeout(Duration::from_secs(5)).unwrap();

    let denied = Connection::from_socket(denied_client).unwrap();
    let (denied_globals, _) = registry_queue_init::<ClipboardClient>(&denied).unwrap();
    denied_globals.contents().with_list(|globals| {
        assert!(
            !globals
                .iter()
                .any(|global| global.interface.ends_with("data_control_manager_v1"))
        );
    });

    let connection = Connection::from_socket(client_socket).unwrap();
    let (globals, mut queue) = registry_queue_init::<ClipboardClient>(&connection).unwrap();
    let handle = queue.handle();
    let seat: wl_seat::WlSeat = globals.bind(&handle, 1..=1, ()).unwrap();
    let ext: ext_manager::ExtDataControlManagerV1 = globals.bind(&handle, 1..=1, ()).unwrap();
    let wlr: wlr_manager::ZwlrDataControlManagerV1 = globals.bind(&handle, 1..=2, ()).unwrap();
    let writer = ext.get_data_device(&seat, &handle, ());
    let _reader = wlr.get_data_device(&seat, &handle, ());
    let source = ext.create_data_source(&handle, ());
    source.offer("text/plain".into());
    writer.set_selection(Some(&source));

    let mut client = ClipboardClient::default();
    queue.roundtrip(&mut client).unwrap();
    let offer = client.selection.clone().expect("clipboard selection offer");
    let capture = tempfile::tempfile().unwrap();
    offer.receive("text/plain".into(), capture.as_fd());
    queue.roundtrip(&mut client).unwrap();
    let mut text = [0; CLIPBOARD_TEXT.len()];
    capture.read_exact_at(&mut text, 0).unwrap();
    assert_eq!(text, CLIPBOARD_TEXT);

    let primary = ext.create_data_source(&handle, ());
    primary.offer("text/plain".into());
    writer.set_primary_selection(Some(&primary));
    queue.roundtrip(&mut client).unwrap();
    let primary_offer = client.primary.clone().expect("primary selection offer");
    let file = tempfile::tempfile().unwrap();
    primary_offer.receive("text/plain".into(), file.as_fd());
    queue.roundtrip(&mut client).unwrap();
    file.read_exact_at(&mut text, 0).unwrap();
    assert_eq!(text, CLIPBOARD_TEXT);

    writer.set_selection(None);
    queue.roundtrip(&mut client).unwrap();
    assert!(client.selection.is_none());
    assert!(client.primary.is_some());
    writer.set_primary_selection(None);
    queue.roundtrip(&mut client).unwrap();
    assert!(client.primary.is_none());
    stop.send(()).unwrap();
    server.join().unwrap();
}
