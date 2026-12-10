use serde_json::{Value, json};
use smithay::{
    output::Output,
    reexports::wayland_server::Resource,
    utils::Transform,
    wayland::{compositor::with_states, shell::xdg::XdgToplevelSurfaceData},
};

use crate::{
    common::types::Direction,
    desktop::{ClientWindow, Desktop},
    layout::{Layout, dwindle::SplitDirectionMode, scroll::StackDirection},
    output_navigation::{MonitorTarget, cardinal_direction},
    tags::{TagDirection, TagSet},
    window_state::{AxisChange, Presentation},
};

pub(super) enum Request {
    Get(Query),
    Watch(Query),
    Dispatch(Action),
}

pub(super) enum Query {
    Version,
    Cursor,
    Keymode,
    Layouts,
    Layers,
    Monitor(String),
    Monitors,
    Tag(String, usize),
    Tags(String),
    AllTags,
    Client(u64),
    Clients,
    Focused,
}

pub(super) enum Action {
    View(TagSet, bool),
    ViewAdjacent(TagDirection, bool),
    Retag(TagSet, bool),
    Layout(Layout),
    FocusStack(bool),
    ResizeWin(AxisChange, AxisChange),
    MoveWin(AxisChange, AxisChange),
    ToggleFloating,
    Minimize,
    RestoreMinimized,
    ToggleScratchpad,
    FocusDirection(Direction),
    FocusMonitor(MonitorTarget),
    SendToMonitor(MonitorTarget, bool),
    MasterFactor(f32),
    MasterCount(i32),
    SetProportion(f32),
    SwitchProportionPreset,
    ScrollerStack(StackDirection),
    DwindleSplitDir(SplitDirectionMode),
    DwindleToggleCurrentSplit,
    Close,
    TogglePresentation(Presentation),
}

impl Request {
    pub(super) fn parse(line: &str) -> Result<Self, &'static str> {
        if let Some((verb, arguments)) = line
            .strip_prefix("dispatch ")
            .and_then(|command| command.split_once(','))
            && matches!(verb.trim(), "focusmon" | "tagmon")
        {
            let mut fields = vec![verb.trim()];
            fields.extend(
                arguments
                    .split(',')
                    .map(str::trim)
                    .filter(|field| !field.is_empty()),
            );
            return Action::parse(&fields).map(Self::Dispatch);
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
            ["dispatch", args @ ..] => Action::parse(args).map(Self::Dispatch),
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
            ["layouts"] => Self::Layouts,
            ["all-layers"] => Self::Layers,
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
            Self::Keymode => json!({ "keymode": "default" }),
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
                    "is_urgent": false, "client_count": client_count_for(desktop, name, tag),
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

    pub(super) fn watch(&self, desktop: &Desktop) -> Value {
        if matches!(self, Self::Focused) && desktop.focused().is_none() {
            json!({ "id": null, "title": null, "appid": null })
        } else {
            self.read(desktop)
        }
    }
}

impl Action {
    fn parse(tokens: &[&str]) -> Result<Self, &'static str> {
        Ok(match tokens {
            ["view" | "toggleview" | "tag" | "toggletag", tags] => {
                let tags = TagSet::parse(tags).ok_or("invalid tags")?;
                match tokens[0] {
                    "view" => Self::View(tags, false),
                    "toggleview" => Self::View(tags, true),
                    "tag" => Self::Retag(tags, false),
                    _ => Self::Retag(tags, true),
                }
            }
            ["viewtoleft"] => Self::ViewAdjacent(TagDirection::Previous, false),
            ["viewtoright"] => Self::ViewAdjacent(TagDirection::Next, false),
            ["viewtoleft_have_client" | "viewprev_have_client"] => {
                Self::ViewAdjacent(TagDirection::Previous, true)
            }
            ["viewtoright_have_client" | "viewnext_have_client"] => {
                Self::ViewAdjacent(TagDirection::Next, true)
            }
            ["setlayout", name] => {
                Self::Layout(Layout::from_name(name).ok_or("unsupported layout")?)
            }
            ["focusstack", direction] => Self::FocusStack(!direction.eq_ignore_ascii_case("next")),
            ["focusstack"] => Self::FocusStack(true),
            ["resizewin", width, height] => {
                Self::ResizeWin(AxisChange::parse(width)?, AxisChange::parse(height)?)
            }
            ["resizewin", width] => {
                Self::ResizeWin(AxisChange::parse(width)?, AxisChange::Relative(0))
            }
            ["movewin", x, y] => Self::MoveWin(AxisChange::parse(x)?, AxisChange::parse(y)?),
            ["movewin", x] => Self::MoveWin(AxisChange::parse(x)?, AxisChange::Relative(0)),
            ["togglefloating"] => Self::ToggleFloating,
            ["minimized"] => Self::Minimize,
            ["restore_minimized"] => Self::RestoreMinimized,
            ["toggle_scratchpad"] => Self::ToggleScratchpad,
            ["focusdir", direction] => Self::FocusDirection(
                cardinal_direction(direction).ok_or("invalid focus direction")?,
            ),
            ["focusmon", target] => Self::FocusMonitor(MonitorTarget::parse(target)?),
            ["tagmon", target] | ["tagmon", target, "0"] => {
                Self::SendToMonitor(MonitorTarget::parse(target)?, false)
            }
            ["tagmon", target, "1"] => Self::SendToMonitor(MonitorTarget::parse(target)?, true),
            ["setmfact", adjustment] => {
                Self::MasterFactor(adjustment.parse().map_err(|_| "invalid master factor")?)
            }
            ["incnmaster", adjustment] => {
                Self::MasterCount(adjustment.parse().map_err(|_| "invalid master count")?)
            }
            ["set_proportion", proportion] => {
                let p = proportion
                    .parse::<f32>()
                    .map_err(|_| "invalid proportion")?;
                Self::SetProportion(p)
            }
            ["switch_proportion_preset"] => Self::SwitchProportionPreset,
            ["scroller_stack", direction] => {
                let dir = match direction.to_ascii_lowercase().as_str() {
                    "left" => StackDirection::Left,
                    "right" => StackDirection::Right,
                    "up" => StackDirection::Up,
                    "down" => StackDirection::Down,
                    _ => return Err("invalid stack direction"),
                };
                Self::ScrollerStack(dir)
            }
            ["dwindle_toggle_split_direction"] => Self::DwindleSplitDir(SplitDirectionMode::Toggle),
            ["dwindle_split_horizontal"] => Self::DwindleSplitDir(SplitDirectionMode::Horizontal),
            ["dwindle_split_vertical"] => Self::DwindleSplitDir(SplitDirectionMode::Vertical),
            ["dwindle_toggle_current_split"] => Self::DwindleToggleCurrentSplit,
            ["killclient"] => Self::Close,
            ["togglefullscreen"] => Self::TogglePresentation(Presentation::Fullscreen),
            ["togglemaximizescreen"] => Self::TogglePresentation(Presentation::Maximized),
            _ => return Err("unknown function"),
        })
    }

    pub(super) fn apply(self, desktop: &mut Desktop) -> Value {
        match self {
            Self::View(tags, _) | Self::Retag(tags, _)
                if !tags.within(desktop.config.layout.tag_count) =>
            {
                return error("tag is outside the configured range");
            }
            Self::View(tags, false) => desktop.set_view(tags),
            Self::View(tags, true) => desktop.toggle_view(tags),
            Self::ViewAdjacent(direction, occupied_only) => {
                desktop.view_adjacent_tags(direction, occupied_only);
            }
            Self::Retag(tags, toggle) => desktop.retag_focused(tags, toggle),
            Self::Layout(layout) => desktop.set_layout(layout),
            Self::FocusStack(backwards) => desktop.cycle_focus(backwards),
            Self::ResizeWin(width, height) => desktop.resize_focused(width, height),
            Self::MoveWin(x, y) => desktop.move_focused(x, y),
            Self::ToggleFloating => desktop.toggle_floating(),
            Self::Minimize => desktop.minimize_focused(),
            Self::RestoreMinimized => desktop.restore_minimized(),
            Self::ToggleScratchpad => desktop.toggle_scratchpad(),
            Self::FocusDirection(direction) => desktop.focus_direction(direction),
            Self::FocusMonitor(target) => desktop.focus_monitor(&target),
            Self::SendToMonitor(target, keep_tags) => desktop.send_to_monitor(&target, keep_tags),
            Self::MasterFactor(adjustment) => desktop.set_master_factor(adjustment),
            Self::MasterCount(adjustment) => desktop.change_master_count(adjustment),
            Self::SetProportion(proportion) => desktop.set_proportion(proportion),
            Self::SwitchProportionPreset => desktop.switch_proportion_preset(),
            Self::ScrollerStack(dir) => desktop.scroller_stack(dir),
            Self::DwindleSplitDir(mode) => desktop.dwindle_set_split_direction(mode),
            Self::DwindleToggleCurrentSplit => desktop.dwindle_toggle_current_split(),
            Self::Close => desktop.close_focused(),
            Self::TogglePresentation(mode) => desktop.toggle_presentation(mode),
        }
        json!({ "success": true })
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

fn tags_for(desktop: &Desktop, output_name: &str) -> Vec<Value> {
    let view = desktop.view_for(output_name);
    (0..desktop.config.layout.tag_count)
        .map(|index| {
            let tag = TagSet::single(index);
            json!({
                "index": index + 1,
                "is_active": view.intersects(tag),
                "is_urgent": false,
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
    json!({
        "name": name, "active": true, "is_hdr": false, "is_vrr": false,
        "x": geometry.loc.x, "y": geometry.loc.y,
        "width": geometry.size.w, "height": geometry.size.h,
        "scale": output.current_scale().fractional_scale(), "transform": transform,
        "layout_index": layout_index, "layout_symbol": layout_symbol,
        "last_open_surface": "", "tag_num": desktop.config.layout.tag_count, "hide_clients": 0,
        "tags": tags_for(desktop, &output.name()), "active_tags": active_tags_for(desktop, &output.name()),
        "active_client": active_client, "keymode": "default",
    })
}

fn window_names(entry: &ClientWindow) -> (String, String) {
    #[cfg(feature = "xwayland")]
    if let Some(surface) = entry.window.x11_surface() {
        return (surface.title(), surface.class());
    }
    let Some(toplevel) = entry.window.toplevel() else {
        return (String::new(), String::new());
    };
    with_states(toplevel.wl_surface(), |data| {
        let metadata = data
            .data_map
            .get::<XdgToplevelSurfaceData>()
            .and_then(|metadata| metadata.lock().ok());
        metadata.map_or_else(
            || (String::new(), String::new()),
            |metadata| {
                (
                    metadata.title.clone().unwrap_or_default(),
                    metadata.app_id.clone().unwrap_or_default(),
                )
            },
        )
    })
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
