//! Build IPC snapshots only when libinput's device set changes.
use serde_json::{Value, json};
use smithay::reexports::input::{
    ClickMethod, Device, DeviceCapability, ScrollMethod, SendEventsMode, TapButtonMap,
};

struct Interface<'a, G> {
    group: G,
    name: &'a str,
    vendor: u32,
    product: u32,
    types: Vec<&'static str>,
}

fn pointer_type(dev: &Device) -> &'static str {
    if dev.config_tap_finger_count() > 0 {
        "trackpad"
    } else {
        "pointer"
    }
}

pub(super) fn event_info(
    input: &smithay::backend::input::InputEvent<smithay::backend::libinput::LibinputInputBackend>,
) -> Option<Value> {
    use smithay::backend::input::{Event, InputEvent::*};
    let (device, kind) = match input {
        Keyboard { event } => (event.device(), "keyboard"),
        PointerMotion { event } => (event.device(), "pointer"),
        PointerMotionAbsolute { event } => (event.device(), "pointer"),
        PointerAxis { event } => (event.device(), "pointer"),
        PointerButton { event } => (event.device(), "pointer"),
        TouchDown { event } => (event.device(), "touch"),
        TouchMotion { event } => (event.device(), "touch"),
        TouchUp { event } => (event.device(), "touch"),
        TouchCancel { event } => (event.device(), "touch"),
        SwitchToggle { event } => (event.device(), "switch"),
        _ => return None,
    };
    let kind = if kind == "pointer" {
        pointer_type(&device)
    } else {
        kind
    };
    Some(json!({"name":device.name(), "type":kind}))
}

pub(super) fn snapshot(devices: &[Device]) -> Vec<Value> {
    use DeviceCapability::*;
    grouped(devices.iter().map(|dev| {
        let types = [
            (Keyboard, "keyboard"),
            (Pointer, pointer_type(dev)),
            (Touch, "touch"),
            (Switch, "switch"),
            (TabletTool, "tablet"),
            (TabletPad, "pad"),
        ]
        .into_iter()
        .filter_map(|(cap, name)| dev.has_capability(cap).then_some(name))
        .collect();
        Interface {
            group: dev.device_group(),
            name: dev.name(),
            vendor: dev.id_vendor(),
            product: dev.id_product(),
            types,
        }
    }))
}

fn grouped<'a, G: PartialEq + 'a>(
    interfaces: impl Iterator<Item = Interface<'a, G>>,
) -> Vec<Value> {
    let mut groups: Vec<(Interface<'a, G>, usize)> = Vec::new();
    for interface in interfaces {
        let count = interface.types.len();
        if count == 0 {
            continue;
        }
        if let Some((existing, total)) = groups.iter_mut().find(|(g, _)| g.group == interface.group)
        {
            *total += count;
            for kind in interface.types {
                if !existing.types.contains(&kind) {
                    existing.types.push(kind);
                }
            }
        } else {
            groups.push((interface, count));
        }
    }
    groups
        .into_iter()
        .map(|(dev, count)| {
            json!({
                "name": dev.name, "types": dev.types, "vendor": dev.vendor, "product": dev.product,
                "identifier": format!("{}:{}:{}",dev.vendor,dev.product,dev.name),
                "interfaces": count, "matched": false
            })
        })
        .collect()
}

fn event_mode(mode: i32, disabled: bool) -> SendEventsMode {
    match (disabled, mode) {
        (true, _) | (_, 1) => SendEventsMode::DISABLED,
        (_, 2) => SendEventsMode::DISABLED_ON_EXTERNAL_MOUSE,
        _ => SendEventsMode::ENABLED,
    }
}

fn set_events(dev: &Device, mode: SendEventsMode) {
    let supported = dev.config_send_events_modes();
    if !supported.contains(mode) {
        tracing::warn!(
            device = dev.name(),
            ?mode,
            "unsupported libinput send-events mode"
        );
    } else if dev.config_send_events_mode() != mode
        && let Err(error) = dev.config_send_events_set_mode(mode)
    {
        tracing::warn!(
            device = dev.name(),
            ?mode,
            ?error,
            "libinput rejected send-events mode"
        );
    }
}

fn scroll_method(value: i32) -> ScrollMethod {
    match value {
        1 => ScrollMethod::TwoFinger,
        2 => ScrollMethod::Edge,
        4 => ScrollMethod::OnButtonDown,
        _ => ScrollMethod::NoScroll,
    }
}

pub(super) fn configure(dev: &mut Device, cfg: crate::config::pointer::PointerConfig) {
    use smithay::reexports::input::AccelProfile;
    if !dev.has_capability(DeviceCapability::Pointer) {
        if dev.has_capability(DeviceCapability::Touch)
            || dev.has_capability(DeviceCapability::TabletTool)
        {
            set_events(dev, event_mode(cfg.send_events, false));
        }
        return;
    }
    macro_rules! apply {
        ($method:ident, $value:expr) => {
            if let Err(error) = dev.$method($value) {
                tracing::warn!(
                    device = dev.name(),
                    setting = stringify!($method),
                    ?error,
                    "libinput rejected setting"
                );
            }
        };
    }
    let trackpad = dev.config_tap_finger_count() > 0;
    let settings = if trackpad {
        apply!(
            config_tap_set_button_map,
            if cfg.button_map == 1 {
                TapButtonMap::LeftMiddleRight
            } else {
                TapButtonMap::LeftRightMiddle
            }
        );
        apply!(config_tap_set_enabled, cfg.tap);
        apply!(config_tap_set_drag_enabled, cfg.drag);
        apply!(config_tap_set_drag_lock_enabled, cfg.lock);
        if dev.config_dwt_is_available() {
            apply!(config_dwt_set_enabled, cfg.dwt);
        }
        cfg.trackpad
    } else {
        cfg.mouse
    };
    let methods = dev.config_scroll_methods();
    let method = scroll_method(settings.scroll_method);
    if methods.contains(&method) || (method == ScrollMethod::NoScroll && !methods.is_empty()) {
        apply!(config_scroll_set_method, method);
    }
    if methods.contains(&ScrollMethod::OnButtonDown) {
        apply!(config_scroll_set_button, settings.scroll_button);
    }
    let click = if settings.click_method == 2 {
        ClickMethod::Clickfinger
    } else {
        ClickMethod::ButtonAreas
    };
    if dev.config_click_methods().contains(&click) {
        apply!(config_click_set_method, click);
    }
    set_events(
        dev,
        event_mode(settings.send_events, trackpad && cfg.disable_trackpad),
    );
    if dev.config_scroll_has_natural_scroll() {
        apply!(config_scroll_set_natural_scroll_enabled, settings.natural);
    }
    if dev.config_left_handed_is_available() {
        apply!(config_left_handed_set, settings.left);
    }
    if dev.config_middle_emulation_is_available() {
        apply!(config_middle_emulation_set_enabled, settings.middle);
    }
    if dev.config_accel_is_available() {
        let profile = match settings.profile {
            1 => Some(AccelProfile::Flat),
            2 => Some(AccelProfile::Adaptive),
            _ => dev.config_accel_default_profile(),
        };
        if let Some(profile) = profile
            && dev.config_accel_profiles().contains(&profile)
        {
            apply!(config_accel_set_profile, profile);
        }
        apply!(config_accel_set_speed, f64::from(settings.speed));
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn libinput_modes_preserve_disable_override_and_scroll_bit_values() {
        assert_eq!(event_mode(2, true), SendEventsMode::DISABLED);
        assert_eq!(
            event_mode(2, false),
            SendEventsMode::DISABLED_ON_EXTERNAL_MOUSE
        );
        assert_eq!(event_mode(0, false), SendEventsMode::ENABLED);
        assert_eq!(scroll_method(0), ScrollMethod::NoScroll);
        assert_eq!(scroll_method(1), ScrollMethod::TwoFinger);
        assert_eq!(scroll_method(2), ScrollMethod::Edge);
        assert_eq!(scroll_method(4), ScrollMethod::OnButtonDown);
    }
    #[test]
    fn group_identity_is_distinct_from_model_and_types_are_unique() {
        let device = |group, types| Interface {
            group,
            types,
            name: "USB",
            vendor: 10,
            product: 20,
        };
        let rows = grouped(
            [
                device(1, vec!["keyboard", "pointer"]),
                device(1, vec!["keyboard"]),
                device(2, vec!["keyboard"]),
            ]
            .into_iter(),
        );
        assert_eq!(rows.len(), 2);
        assert_eq!(
            rows[0],
            json!({"name":"USB","types":["keyboard","pointer"],"vendor":10,
            "product":20,"identifier":"10:20:USB","interfaces":3,"matched":false})
        );
        assert_eq!(rows[1]["interfaces"], 1);
    }
}
