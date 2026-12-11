use std::path::Path;

use serde_json::{Value, json};
use smithay::{
    output::Output,
    reexports::wayland_server::Resource,
    utils::Transform,
    wayland::{compositor::with_states, shell::xdg::XdgToplevelSurfaceData},
};

use crate::{
    common::types::{Direction, MAX_TAGS},
    desktop::{ClientWindow, Desktop},
    layout::{Layout, dwindle::SplitDirectionMode, scroll::StackDirection},
    output_navigation::{MonitorTarget, cardinal_direction},
    tags::{TagDirection, TagSet},
    window_state::{AxisChange, Presentation},
};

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

pub(super) enum Action {
    View(TagSet, bool),
    ComboView(TagSet),
    ViewAdjacent(TagDirection, bool),
    ViewInsert(bool),
    Retag(TagSet, bool),
    RetagSilent(TagSet),
    TagAdjacent(TagDirection),
    ViewCrossMonitor(TagSet, MonitorTarget),
    TagCrossMonitor(TagSet, MonitorTarget),
    Layout(Layout),
    SwitchLayout,
    Zoom,
    ExchangeClient(Direction),
    ExchangeStackClient(bool),
    MoveClient(Direction),
    CenterWin,
    FocusId(u64),
    FocusLast,
    FocusStack(bool),
    ResizeWin(AxisChange, AxisChange),
    MoveWin(AxisChange, AxisChange),
    ToggleFloating,
    ToggleAllFloating,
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
    SmartClose,
    TogglePresentation(Presentation),
    AdjustGaps(i32, i32, i32, i32),
    ToggleGaps,
    ResetGaps,
    ReloadConfig(Option<String>),
    SetOption(String, String),
    Spawn(String, bool),
    SpawnOnEmpty(String, TagSet),
    Quit,
}

fn split_trailing_client_target(rest: &str) -> Result<(&str, Option<u64>), &'static str> {
    let trimmed = rest.trim();
    if let Some((before, suffix)) = trimmed.rsplit_once(|c: char| c.is_ascii_whitespace())
        && let Some(id_str) = suffix.trim().strip_prefix("client,")
    {
        let id = id_str
            .trim()
            .parse::<u64>()
            .map_err(|_| "invalid client id")?;
        return Ok((before.trim(), Some(id)));
    }
    Ok((trimmed, None))
}

fn parse_tags_arg(s: &str) -> Result<TagSet, &'static str> {
    if s.trim() == "0" {
        Ok(TagSet::all(MAX_TAGS))
    } else {
        TagSet::parse(s).ok_or("invalid tags")
    }
}

fn check_tag_range(tags: TagSet, tag_count: usize) -> bool {
    tags == TagSet::all(MAX_TAGS) || tags.within(tag_count)
}

impl Request {
    pub(super) fn parse(line: &str) -> Result<Self, &'static str> {
        if let Some(raw_dispatch) = line.strip_prefix("dispatch ") {
            let (body, mut target_client) = split_trailing_client_target(raw_dispatch)?;
            if let Some((verb, arguments)) = body.split_once(',') {
                let verb = verb.trim();
                match verb {
                    "spawn" | "spawn_shell" => {
                        let cmd = arguments.trim();
                        if cmd.is_empty() {
                            return Err("unknown function");
                        }
                        return Ok(Self::Dispatch(
                            Action::Spawn(cmd.to_owned(), verb == "spawn_shell"),
                            target_client,
                        ));
                    }
                    "spawn_on_empty" => {
                        let (cmd, tags_str) =
                            arguments.rsplit_once(',').ok_or("unknown function")?;
                        let cmd = cmd.trim();
                        if cmd.is_empty() {
                            return Err("unknown function");
                        }
                        let tags = parse_tags_arg(tags_str.trim())?;
                        return Ok(Self::Dispatch(
                            Action::SpawnOnEmpty(cmd.to_owned(), tags),
                            target_client,
                        ));
                    }
                    "setoption" => {
                        let (key, value) = arguments.split_once(',').ok_or("unknown function")?;
                        return Ok(Self::Dispatch(
                            Action::SetOption(key.trim().to_owned(), value.trim().to_owned()),
                            target_client,
                        ));
                    }
                    "load_config_file" => {
                        let path = arguments.trim();
                        if path.is_empty() {
                            return Err("unknown function");
                        }
                        return Ok(Self::Dispatch(
                            Action::ReloadConfig(Some(path.to_owned())),
                            target_client,
                        ));
                    }
                    "focusmon" | "tagmon" | "viewcrossmon" | "tagcrossmon" => {
                        let mut fields = vec![verb];
                        fields.extend(
                            arguments
                                .split(',')
                                .map(str::trim)
                                .filter(|field| !field.is_empty()),
                        );
                        if target_client.is_none()
                            && let [rest @ .., "client", id_str] = fields.as_slice()
                        {
                            target_client =
                                Some(id_str.parse::<u64>().map_err(|_| "invalid client id")?);
                            return Action::parse(rest)
                                .map(|action| Self::Dispatch(action, target_client));
                        }
                        return Action::parse(&fields)
                            .map(|action| Self::Dispatch(action, target_client));
                    }
                    _ => {}
                }
            }
            let tokens: Vec<_> = body
                .split(|ch: char| ch == ',' || ch.is_ascii_whitespace())
                .filter(|token| !token.is_empty())
                .collect();
            let slice = if target_client.is_none()
                && let [rest @ .., "client", id_str] = tokens.as_slice()
            {
                target_client = Some(id_str.parse::<u64>().map_err(|_| "invalid client id")?);
                rest
            } else {
                tokens.as_slice()
            };
            return Action::parse(slice).map(|action| Self::Dispatch(action, target_client));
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
            Self::Keymode => json!({ "keymode": "default" }),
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
            Self::Devices => json!({ "devices": [] }),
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

    pub(super) fn watch(&self, desktop: &Desktop) -> Option<Value> {
        if matches!(self, Self::Focused) && desktop.focused().is_none() {
            return Some(json!({ "id": null, "title": null, "appid": null }));
        }
        let value = self.read(desktop);
        value.get("error").is_none().then_some(value)
    }
}

impl Action {
    fn parse(tokens: &[&str]) -> Result<Self, &'static str> {
        Ok(match tokens {
            [
                "view" | "toggleview" | "tag" | "toggletag" | "comboview" | "tagsilent",
                tags,
            ] => {
                let tags = parse_tags_arg(tags)?;
                match tokens[0] {
                    "view" => Self::View(tags, false),
                    "toggleview" => Self::View(tags, true),
                    "comboview" => Self::ComboView(tags),
                    "tag" => Self::Retag(tags, false),
                    "toggletag" => Self::Retag(tags, true),
                    _ => Self::RetagSilent(tags),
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
            ["tagtoleft"] => Self::TagAdjacent(TagDirection::Previous),
            ["tagtoright"] => Self::TagAdjacent(TagDirection::Next),
            ["view_insert", dir] => {
                let next = match dir.to_ascii_lowercase().as_str() {
                    "next" | "right" | "1" | "+1" => true,
                    "prev" | "previous" | "left" | "0" | "-1" => false,
                    _ => return Err("invalid view_insert direction"),
                };
                Self::ViewInsert(next)
            }
            ["view_insert"] => Self::ViewInsert(true),
            ["viewcrossmon", tags, target] => {
                Self::ViewCrossMonitor(parse_tags_arg(tags)?, MonitorTarget::parse(target)?)
            }
            ["tagcrossmon", tags, target] => {
                Self::TagCrossMonitor(parse_tags_arg(tags)?, MonitorTarget::parse(target)?)
            }
            ["setlayout", name] => {
                Self::Layout(Layout::from_name(name).ok_or("unsupported layout")?)
            }
            ["switch_layout"] => Self::SwitchLayout,
            ["zoom"] => Self::Zoom,
            ["exchange_client", direction] => Self::ExchangeClient(
                cardinal_direction(direction).ok_or("invalid exchange direction")?,
            ),
            ["exchange_stack_client", direction] => {
                Self::ExchangeStackClient(!direction.eq_ignore_ascii_case("next"))
            }
            ["exchange_stack_client"] => Self::ExchangeStackClient(false),
            ["move_client", direction] => Self::MoveClient(
                cardinal_direction(direction).ok_or("invalid move_client direction")?,
            ),
            ["centerwin"] => Self::CenterWin,
            ["focusid", id] => Self::FocusId(id.parse().map_err(|_| "invalid client id")?),
            ["focuslast"] => Self::FocusLast,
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
            ["toggle_all_floating"] => Self::ToggleAllFloating,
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
            ["smartkillclient"] => Self::SmartClose,
            ["togglefullscreen"] => Self::TogglePresentation(Presentation::Fullscreen),
            ["togglemaximizescreen"] => Self::TogglePresentation(Presentation::Maximized),
            [
                verb @ ("incgaps" | "incigaps" | "incogaps" | "incihgaps" | "incivgaps"
                | "incohgaps" | "incovgaps"),
                delta,
            ] => {
                let d: i32 = delta.parse().map_err(|_| "invalid gap delta")?;
                match *verb {
                    "incgaps" => Self::AdjustGaps(d, d, d, d),
                    "incigaps" => Self::AdjustGaps(0, 0, d, d),
                    "incogaps" => Self::AdjustGaps(d, d, 0, 0),
                    "incihgaps" => Self::AdjustGaps(0, 0, d, 0),
                    "incivgaps" => Self::AdjustGaps(0, 0, 0, d),
                    "incohgaps" => Self::AdjustGaps(d, 0, 0, 0),
                    _ => Self::AdjustGaps(0, d, 0, 0),
                }
            }
            ["togglegaps"] => Self::ToggleGaps,
            ["reset_gaps"] => Self::ResetGaps,
            ["reload_config"] => Self::ReloadConfig(None),
            ["quit"] => Self::Quit,
            _ => return Err("unknown function"),
        })
    }

    pub(super) fn apply(self, desktop: &mut Desktop, target_client: Option<u64>) -> Value {
        if let Some(id) = target_client
            && !desktop.mapped_windows().any(|entry| entry.id == id)
        {
            return error("client not found");
        }
        desktop.set_target_client_override(target_client);
        let result = self.apply_inner(desktop);
        desktop.set_target_client_override(None);
        result
    }

    fn apply_inner(self, desktop: &mut Desktop) -> Value {
        let tag_count = desktop.config.layout.tag_count;
        match self {
            Self::View(tags, _)
            | Self::ComboView(tags)
            | Self::Retag(tags, _)
            | Self::RetagSilent(tags)
            | Self::ViewCrossMonitor(tags, _)
            | Self::TagCrossMonitor(tags, _)
            | Self::SpawnOnEmpty(_, tags)
                if !check_tag_range(tags, tag_count) =>
            {
                return error("tag is outside the configured range");
            }
            Self::View(tags, false) => desktop.set_view(tags),
            Self::View(tags, true) => desktop.toggle_view(tags),
            Self::ComboView(tags) => desktop.combo_view(tags),
            Self::ViewAdjacent(direction, occupied_only) => {
                desktop.view_adjacent_tags(direction, occupied_only);
            }
            Self::ViewInsert(next) => desktop.view_insert(next),
            Self::Retag(tags, toggle) => desktop.retag_focused(tags, toggle),
            Self::RetagSilent(tags) => desktop.retag_silent(tags),
            Self::TagAdjacent(direction) => desktop.tag_adjacent(direction),
            Self::ViewCrossMonitor(tags, target) => desktop.view_cross_monitor(&target, tags),
            Self::TagCrossMonitor(tags, target) => desktop.tag_cross_monitor(&target, tags),
            Self::Layout(layout) => desktop.set_layout(layout),
            Self::SwitchLayout => desktop.switch_layout(),
            Self::Zoom => desktop.zoom(),
            Self::ExchangeClient(dir) => desktop.exchange_client(dir),
            Self::ExchangeStackClient(backwards) => desktop.exchange_stack_client(backwards),
            Self::MoveClient(dir) => desktop.move_client(dir),
            Self::CenterWin => desktop.center_focused(),
            Self::FocusId(id) => desktop.focus_by_id(id),
            Self::FocusLast => desktop.focus_last(),
            Self::FocusStack(backwards) => desktop.cycle_focus(backwards),
            Self::ResizeWin(width, height) => desktop.resize_focused(width, height),
            Self::MoveWin(x, y) => desktop.move_focused(x, y),
            Self::ToggleFloating => desktop.toggle_floating(),
            Self::ToggleAllFloating => desktop.toggle_all_floating(),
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
            Self::SmartClose => desktop.smart_close_focused(),
            Self::TogglePresentation(mode) => desktop.toggle_presentation(mode),
            Self::AdjustGaps(oh, ov, ih, iv) => desktop.adjust_gaps(oh, ov, ih, iv),
            Self::ToggleGaps => desktop.toggle_gaps(),
            Self::ResetGaps => desktop.reset_gaps(),
            Self::ReloadConfig(path) => {
                if let Err(err) = desktop.reload_config(path.as_deref().map(Path::new)) {
                    return error(&err);
                }
            }
            Self::SetOption(key, value) => {
                if let Err(err) = desktop.set_option(&key, &value) {
                    return error(&err);
                }
            }
            Self::Spawn(cmd, via_shell) => desktop.spawn_command(&cmd, via_shell),
            Self::SpawnOnEmpty(cmd, tags) => desktop.spawn_on_empty(&cmd, tags),
            Self::Quit => desktop.request_quit(),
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
        "active_client": active_client, "keymode": "default",
        "keyboardlayout": desktop.keyboard_layout_abbr(),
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
