use serde_json::{Value, json};
use smithay::{output::Output, reexports::wayland_server::Resource, utils::Transform};

use crate::{
    desktop::{ClientWindow, Desktop, window_identifiers},
    dispatch::DispatchAction,
    layout::Layout,
    tags::TagSet,
    window_state::Presentation,
};

#[cfg(test)]
use crate::common::types::{Direction, MAX_TAGS};

pub(super) type Action = DispatchAction;

pub(super) enum Request {
    Get(Query),
    Watch(Query),
    Dispatch(Action, Option<u64>),
}

pub(super) enum Query {
    Version,
    Cursor,
    Keymode,
    KeyboardLayout,
    LastOpenSurface(Option<String>),
    Layouts,
    Layers,
    Devices,
    Monitor(String),
    Monitors,
    Tag(String, usize),
    Tags(String),
    AllTags,
    Client(u64),
    Clients,
    Focused,
}

impl Request {
    pub(super) fn parse(line: &str) -> Result<Self, &'static str> {
        if let Some(raw_dispatch) = line.strip_prefix("dispatch ") {
            return DispatchAction::parse_ipc_dispatch(raw_dispatch)
                .map(|(action, target_client)| Self::Dispatch(action, target_client));
        }

        let tokens: Vec<_> = line
            .split(|ch: char| ch == ',' || ch.is_ascii_whitespace())
            .filter(|token| !token.is_empty())
            .collect();
        match tokens.as_slice() {
            ["get", args @ ..] => Query::parse(args).map(Self::Get),
            ["watch", args @ ..] => {
                let query = Query::parse(args)?;
                match query {
                    Query::Keymode
                    | Query::KeyboardLayout
                    | Query::LastOpenSurface(_)
                    | Query::Devices
                    | Query::Monitor(_)
                    | Query::Monitors
                    | Query::Tags(_)
                    | Query::AllTags
                    | Query::Client(_)
                    | Query::Clients
                    | Query::Focused => Ok(Self::Watch(query)),
                    _ => Err("unknown command"),
                }
            }
            _ => Err("unknown command"),
        }
    }
}

impl Query {
    fn parse(tokens: &[&str]) -> Result<Self, &'static str> {
        Ok(match tokens {
            ["version"] => Self::Version,
            ["cursorpos"] => Self::Cursor,
            ["keymode"] => Self::Keymode,
            ["keyboardlayout"] => Self::KeyboardLayout,
            ["last_open_surface"] => Self::LastOpenSurface(None),
            ["last_open_surface", name] => Self::LastOpenSurface(Some((*name).to_owned())),
            ["layouts"] => Self::Layouts,
            ["all-layers"] => Self::Layers,
            ["all-devices"] => Self::Devices,
            ["monitor", name] => Self::Monitor((*name).to_owned()),
            ["all-monitors"] => Self::Monitors,
            ["tag", name, index] => {
                let index = index.parse().map_err(|_| "invalid monitor or tag index")?;
                Self::Tag((*name).to_owned(), index)
            }
            ["tags", name] => Self::Tags((*name).to_owned()),
            ["all-tags"] => Self::AllTags,
            ["client", id] => Self::Client(id.parse().map_err(|_| "client not found")?),
            ["all-clients"] => Self::Clients,
            ["focusing-client"] => Self::Focused,
            _ => return Err("unknown command"),
        })
    }

    pub(super) fn read(&self, desktop: &Desktop) -> Value {
        match self {
            Self::Version => json!({ "version": env!("CARGO_PKG_VERSION") }),
            Self::Keymode => json!({ "keymode": desktop.key_mode }),
            Self::KeyboardLayout => json!({ "layout": desktop.keyboard_layout_abbr() }),
            Self::LastOpenSurface(name) => {
                let resolved_name = match name {
                    Some(explicit) => {
                        if named_output(desktop, explicit).is_none() {
                            return error("monitor not found");
                        }
                        explicit.clone()
                    }
                    None => {
                        let Some(active) = desktop.active_output_name() else {
                            return error("no active monitor");
                        };
                        active
                    }
                };
                json!({
                    "monitor": resolved_name,
                    "last_open_surface": desktop.last_open_surface_for(&resolved_name),
                })
            }
            Self::Cursor => {
                let Some(pointer) = desktop.seat.get_pointer() else {
                    return json!({ "x": 0, "y": 0, "monitor": null });
                };
                let point = pointer.current_location();
                let monitor = desktop.space.output_under(point).next().map(Output::name);
                json!({ "x": point.x, "y": point.y, "monitor": monitor })
            }
            Self::Layouts => {
                let layouts = Layout::SUPPORTED.map(|layout| {
                    let (_, symbol, name) = layout.ipc_fields();
                    json!({ "symbol": symbol, "name": name })
                });
                json!({ "layouts": layouts })
            }
            Self::Layers => {
                let layers: Vec<_> = desktop
                    .space
                    .outputs()
                    .flat_map(|output| {
                        desktop.layers.mapped_layers(output).map(|(layer, name)| {
                            json!({ "monitor": output.name(), "layer": layer, "name": name })
                        })
                    })
                    .collect();
                json!({ "layers": layers })
            }
            Self::Devices => json!({ "devices": desktop.input_devices }),
            Self::Monitor(name) => named_output(desktop, name).map_or_else(
                || error("monitor not found"),
                |output| monitor(desktop, output),
            ),
            Self::Monitors => {
                let monitors = desktop
                    .space
                    .outputs()
                    .map(|o| monitor(desktop, o))
                    .collect::<Vec<_>>();
                json!({ "monitors": monitors })
            }
            Self::Tag(name, number) => {
                if named_output(desktop, name).is_none()
                    || !(1..=desktop.config.layout.tag_count).contains(number)
                {
                    return error("invalid monitor or tag index");
                }
                let tag = TagSet::single(number - 1);
                json!({
                    "monitor": name, "tag_index": number,
                    "is_active": desktop.view_for(name).intersects(tag),
                    "is_urgent": tag_is_urgent(desktop, name, tag),
                    "client_count": client_count_for(desktop, name, tag),
                    "focused_client": desktop.focused_for(name)
                        .and_then(|window| desktop.mapped_windows().find(|e| &e.window == window))
                        .is_some_and(|entry| entry.tags.intersects(tag)),
                })
            }
            Self::Tags(name) => {
                if named_output(desktop, name).is_none() {
                    return error("monitor not found");
                }
                json!({ "monitor": name, "tags": tags_for(desktop, name), "active_tags": active_tags_for(desktop, name) })
            }
            Self::AllTags => {
                let monitors = desktop
                    .space
                    .outputs()
                    .map(|output| {
                        let out_name = output.name();
                        json!({ "monitor": out_name, "tags": tags_for(desktop, &out_name) })
                    })
                    .collect::<Vec<_>>();
                json!({ "all_tags": monitors })
            }
            Self::Client(id) => desktop
                .mapped_windows()
                .find(|entry| entry.id == *id)
                .map_or_else(|| error("client not found"), |entry| client(desktop, entry)),
            Self::Clients => {
                let clients = desktop
                    .mapped_windows()
                    .map(|entry| client(desktop, entry))
                    .collect::<Vec<_>>();
                json!({ "clients": clients })
            }
            Self::Focused => focused_client(desktop).map_or_else(
                || error("no focused client"),
                |entry| client(desktop, entry),
            ),
        }
    }

    pub(super) fn watch(&self, desktop: &Desktop) -> Option<Value> {
        if matches!(self, Self::Devices) {
            return Some(json!({"name": null, "type": null}));
        }
        if matches!(self, Self::Focused) && desktop.focused().is_none() {
            return Some(json!({ "id": null, "title": null, "appid": null }));
        }
        let value = self.read(desktop);
        value.get("error").is_none().then_some(value)
    }
}

impl Action {
    pub(super) fn apply(self, desktop: &mut Desktop, target_client: Option<u64>) -> Value {
        match desktop.execute_dispatch(self, target_client) {
            Ok(()) => json!({ "success": true }),
            Err(err) => error(&err),
        }
    }
}

fn error(message: &str) -> Value {
    json!({ "error": message })
}

fn named_output<'a>(desktop: &'a Desktop, name: &str) -> Option<&'a Output> {
    desktop.space.outputs().find(|output| output.name() == name)
}

fn client_count_for(desktop: &Desktop, output_name: &str, tags: TagSet) -> usize {
    desktop
        .mapped_windows()
        .filter(|entry| {
            !entry.minimized()
                && entry.output_name.as_deref() == Some(output_name)
                && entry.tags.intersects(tags)
        })
        .count()
}

fn focused_client(desktop: &Desktop) -> Option<&ClientWindow> {
    let focused = desktop.focused()?;
    desktop
        .mapped_windows()
        .find(|entry| &entry.window == focused)
}

fn tag_is_urgent(desktop: &Desktop, output_name: &str, tags: TagSet) -> bool {
    desktop.mapped_windows().any(|entry| {
        entry.urgent
            && entry.output_name.as_deref() == Some(output_name)
            && entry.tags.intersects(tags)
    })
}

fn tags_for(desktop: &Desktop, output_name: &str) -> Vec<Value> {
    let view = desktop.view_for(output_name);
    (0..desktop.config.layout.tag_count)
        .map(|index| {
            let tag = TagSet::single(index);
            json!({
                "index": index + 1,
                "is_active": view.intersects(tag),
                "is_urgent": tag_is_urgent(desktop, output_name, tag),
                "layout": desktop.layout_for(output_name, index).ipc_fields().1,
                "client_count": client_count_for(desktop, output_name, tag),
            })
        })
        .collect()
}

fn active_tags_for(desktop: &Desktop, output_name: &str) -> Vec<usize> {
    desktop.view_for(output_name).numbers().collect()
}

fn monitor(desktop: &Desktop, output: &Output) -> Value {
    let name = output.name();
    let geometry = desktop.space.output_geometry(output).unwrap_or_default();
    let view = desktop.view_for(&name);
    let (layout_index, layout_symbol, _) = desktop.layout_for(&name, view.first()).ipc_fields();
    let active_client = desktop
        .focused_for(&name)
        .and_then(|window| {
            desktop
                .mapped_windows()
                .find(|entry| &entry.window == window)
        })
        .map_or_else(
            || json!({ "id": null, "title": null, "appid": null }),
            |entry| {
                let (title, appid) = window_names(entry);
                json!({ "id": entry.id, "title": title, "appid": appid })
            },
        );
    let transform = match output.current_transform() {
        Transform::Normal => "normal",
        Transform::_90 => "90",
        Transform::_180 => "180",
        Transform::_270 => "270",
        Transform::Flipped => "flipped",
        Transform::Flipped90 => "flipped-90",
        Transform::Flipped180 => "flipped-180",
        Transform::Flipped270 => "flipped-270",
    };
    let is_active = desktop.active_output_name().as_deref() == Some(name.as_str());
    json!({
        "name": name, "active": is_active, "is_hdr": false, "is_vrr": false,
        "x": geometry.loc.x, "y": geometry.loc.y,
        "width": geometry.size.w, "height": geometry.size.h,
        "scale": output.current_scale().fractional_scale(), "transform": transform,
        "layout_index": layout_index, "layout_symbol": layout_symbol,
        "last_open_surface": desktop.last_open_surface_for(&name),
        "tag_num": desktop.config.layout.tag_count, "hide_clients": 0,
        "tags": tags_for(desktop, &output.name()), "active_tags": active_tags_for(desktop, &output.name()),
        "active_client": active_client, "keymode": desktop.key_mode,
        "keyboardlayout": desktop.keyboard_layout_abbr(),
    })
}

fn window_names(entry: &ClientWindow) -> (String, String) {
    let (app_id, title) = window_identifiers(&entry.window);
    (title.unwrap_or_default(), app_id.unwrap_or_default())
}

fn client(desktop: &Desktop, entry: &ClientWindow) -> Value {
    let (title, appid) = window_names(entry);
    let pid = entry
        .window
        .toplevel()
        .and_then(|toplevel| toplevel.wl_surface().client())
        .and_then(|client| client.get_credentials(&desktop.display).ok())
        .map_or(0, |credentials| credentials.pid);
    #[cfg(feature = "xwayland")]
    let (pid, is_xwayland) = entry.window.x11_surface().map_or((pid, false), |surface| {
        (surface.pid().unwrap_or_default() as i32, true)
    });
    #[cfg(not(feature = "xwayland"))]
    let is_xwayland = false;
    let geometry = entry.geometry;
    let monitor_name = entry
        .output_name
        .clone()
        .or_else(|| desktop.space.outputs().next().map(Output::name));
    let is_visible = !entry.minimized()
        && monitor_name
            .as_deref()
            .map_or_else(|| desktop.view(), |name| desktop.view_for(name))
            .intersects(entry.tags);
    json!({
        "id": entry.id, "pid": pid, "title": title, "appid": appid,
        "foreign_toplevel_id": entry.foreign_toplevel_id(),
        "monitor": monitor_name,
        "tags": if entry.minimized() { Vec::new() } else { entry.tags.numbers().collect::<Vec<_>>() },
        "is_xwayland": is_xwayland,
        "is_visible": is_visible,
        "is_focused": desktop.focused() == Some(&entry.window),
        "is_fullscreen": entry.presentation == Presentation::Fullscreen,
        "is_maximized": entry.presentation == Presentation::Maximized,
        "is_floating": entry.floating,
        "is_minimized": entry.minimized(),
        "is_scratchpad": entry.scratchpad.is_some(),
        "x": geometry.loc.x, "y": geometry.loc.y,
        "width": geometry.size.w, "height": geometry.size.h,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_output_watches_have_no_snapshot_while_the_output_is_absent() {
        use smithay::{
            output::{Mode, PhysicalProperties, Subpixel},
            reexports::wayland_server::Display,
        };

        let display = Display::<Desktop>::new().unwrap();
        let mut desktop = Desktop::new(display.handle()).unwrap();
        let name = "DP-Test";
        let queries = [
            Query::Monitor(name.to_owned()),
            Query::Tags(name.to_owned()),
            Query::LastOpenSurface(Some(name.to_owned())),
        ];
        for query in &queries {
            assert_eq!(query.read(&desktop), json!({"error": "monitor not found"}));
            assert!(query.watch(&desktop).is_none());
        }

        let output = Output::new(
            name.to_owned(),
            PhysicalProperties {
                size: (0, 0).into(),
                subpixel: Subpixel::Unknown,
                make: String::new(),
                model: String::new(),
            },
        );
        output.change_current_state(
            Some(Mode {
                size: (800, 600).into(),
                refresh: 60_000,
            }),
            None,
            None,
            Some((0, 0).into()),
        );
        desktop.space.map_output(&output, (0, 0));
        desktop.apply_tag_rules_for_output(&output);
        for query in &queries {
            assert_eq!(query.watch(&desktop), Some(query.read(&desktop)));
        }

        desktop.space.unmap_output(&output);
        desktop.remove_output(&output);
        for query in &queries {
            assert!(query.watch(&desktop).is_none());
        }
    }

    #[test]
    fn parses_new_ipc_queries_and_watch_targets() {
        assert!(matches!(
            Request::parse("get keyboardlayout"),
            Ok(Request::Get(Query::KeyboardLayout))
        ));
        assert!(matches!(
            Request::parse("watch keyboardlayout"),
            Ok(Request::Watch(Query::KeyboardLayout))
        ));
        assert!(matches!(
            Request::parse("get last_open_surface"),
            Ok(Request::Get(Query::LastOpenSurface(None)))
        ));
        assert!(matches!(
            Request::parse("watch last_open_surface HDMI-A-1"),
            Ok(Request::Watch(Query::LastOpenSurface(Some(ref n)))) if n == "HDMI-A-1"
        ));
        assert!(matches!(
            Request::parse("get all-devices"),
            Ok(Request::Get(Query::Devices))
        ));
    }

    #[test]
    fn device_watch_starts_without_a_triggering_device() {
        let display = smithay::reexports::wayland_server::Display::<Desktop>::new().unwrap();
        let mut desktop = Desktop::new(display.handle()).unwrap();
        desktop.input_devices.push(json!({"name":"USB"}));
        assert_eq!(
            Query::Devices.read(&desktop),
            json!({"devices":[{"name":"USB"}]})
        );
        assert_eq!(
            Query::Devices.watch(&desktop),
            Some(json!({"name":null,"type":null}))
        );
    }

    #[test]
    fn parses_new_dispatch_actions_and_client_targeting() {
        assert!(matches!(
            Request::parse("dispatch view,0"),
            Ok(Request::Dispatch(Action::View(t, false), None)) if t == TagSet::all(MAX_TAGS)
        ));
        assert!(matches!(
            Request::parse("dispatch comboview,2|3"),
            Ok(Request::Dispatch(Action::ComboView(_), None))
        ));
        assert!(matches!(
            Request::parse("dispatch tagsilent,4 client,7"),
            Ok(Request::Dispatch(Action::RetagSilent(_), Some(7)))
        ));
        assert!(matches!(
            Request::parse("dispatch tagtoleft"),
            Ok(Request::Dispatch(Action::TagAdjacent(_), None))
        ));
        assert!(matches!(
            Request::parse("dispatch view_insert,next"),
            Ok(Request::Dispatch(Action::ViewInsert(true), None))
        ));
        assert!(matches!(
            Request::parse("dispatch viewcrossmon,2,make:Dell Inc.&&model:U2723QE"),
            Ok(Request::Dispatch(Action::ViewCrossMonitor(_, _), None))
        ));
        assert!(matches!(
            Request::parse("dispatch switch_layout"),
            Ok(Request::Dispatch(Action::SwitchLayout, None))
        ));
        assert!(matches!(
            Request::parse("dispatch zoom"),
            Ok(Request::Dispatch(Action::Zoom, None))
        ));
        assert!(matches!(
            Request::parse("dispatch exchange_client,right"),
            Ok(Request::Dispatch(
                Action::ExchangeClient(Direction::Right),
                None
            ))
        ));
        assert!(matches!(
            Request::parse("dispatch exchange_stack_client,prev"),
            Ok(Request::Dispatch(Action::ExchangeStackClient(true), None))
        ));
        assert!(matches!(
            Request::parse("dispatch move_client,left"),
            Ok(Request::Dispatch(Action::MoveClient(Direction::Left), None))
        ));
        assert!(matches!(
            Request::parse("dispatch centerwin client,3"),
            Ok(Request::Dispatch(Action::CenterWin, Some(3)))
        ));
        assert!(matches!(
            Request::parse("dispatch focusid,12"),
            Ok(Request::Dispatch(Action::FocusId(12), None))
        ));
        assert!(matches!(
            Request::parse("dispatch focuslast"),
            Ok(Request::Dispatch(Action::FocusLast, None))
        ));
        assert!(matches!(
            Request::parse("dispatch smartkillclient"),
            Ok(Request::Dispatch(Action::SmartClose, None))
        ));
        assert!(matches!(
            Request::parse("dispatch toggle_all_floating"),
            Ok(Request::Dispatch(Action::ToggleAllFloating, None))
        ));
        assert!(matches!(
            Request::parse("dispatch incgaps,5"),
            Ok(Request::Dispatch(Action::AdjustGaps(5, 5, 5, 5), None))
        ));
        assert!(matches!(
            Request::parse("dispatch togglegaps"),
            Ok(Request::Dispatch(Action::ToggleGaps, None))
        ));
        assert!(matches!(
            Request::parse("dispatch reset_gaps"),
            Ok(Request::Dispatch(Action::ResetGaps, None))
        ));
        assert!(matches!(
            Request::parse("dispatch setoption,circle_layout,tile,scroller,monocle"),
            Ok(Request::Dispatch(Action::SetOption(ref k, ref v), None))
                if k == "circle_layout" && v == "tile,scroller,monocle"
        ));
        assert!(matches!(
            Request::parse("dispatch spawn_shell,foot -e htop"),
            Ok(Request::Dispatch(Action::Spawn(ref cmd, true), None)) if cmd == "foot -e htop"
        ));
        assert!(matches!(
            Request::parse("dispatch spawn_on_empty,foot -e nvim,3"),
            Ok(Request::Dispatch(Action::SpawnOnEmpty(ref cmd, tags), None))
                if cmd == "foot -e nvim" && tags == TagSet::single(2)
        ));
        assert!(matches!(
            Request::parse("dispatch quit"),
            Ok(Request::Dispatch(Action::Quit, None))
        ));
    }
}
