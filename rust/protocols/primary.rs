//! A primary device may be bound after keyboard enter, even by a focused client.
use super::Desktop;
use smithay::{
    input::Seat,
    reexports::{
        wayland_protocols::wp::primary_selection::zv1::server::{
            zwp_primary_selection_device_manager_v1::{
                Request, ZwpPrimarySelectionDeviceManagerV1 as Manager,
            },
            zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1 as Device,
            zwp_primary_selection_source_v1::ZwpPrimarySelectionSourceV1 as Source,
        },
        wayland_server::{
            Client, DataInit, Dispatch, DisplayHandle, Resource, delegate_dispatch,
            delegate_global_dispatch,
        },
    },
    wayland::selection::primary_selection::{
        PrimaryDeviceManagerGlobalData, PrimaryDeviceUserData, PrimarySelectionState,
        PrimarySourceUserData, set_primary_focus,
    },
};

delegate_global_dispatch!(Desktop: [Manager:PrimaryDeviceManagerGlobalData] => PrimarySelectionState);
delegate_dispatch!(Desktop: [Device:PrimaryDeviceUserData] => PrimarySelectionState);
delegate_dispatch!(Desktop: [Source:PrimarySourceUserData] => PrimarySelectionState);

impl Dispatch<Manager, ()> for Desktop {
    fn request(
        state: &mut Self,
        client: &Client,
        manager: &Manager,
        request: Request,
        data: &(),
        dh: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        let focused_seat = match &request {
            Request::GetDevice { seat, .. } if !state.session_lock.active() => {
                Seat::<Desktop>::from_resource(seat).filter(|seat| {
                    seat.get_keyboard()
                        .is_some_and(|kbd| kbd.client_of_object_has_focus(&manager.id()))
                })
            }
            _ => None,
        };
        <PrimarySelectionState as Dispatch<Manager, (), Desktop>>::request(
            state, client, manager, request, data, dh, init,
        );
        if let Some(seat) = focused_seat {
            // Smithay 0.7 only registers the device on GetDevice. Refresh its
            // primary offer without changing keyboard focus or the selection.
            set_primary_focus(dh, &seat, None);
            set_primary_focus(dh, &seat, Some(client.clone()));
        }
    }
}
