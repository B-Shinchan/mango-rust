mod commands;

use std::{
    collections::HashMap,
    env, fs,
    io::{self, Read, Write},
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use smithay::reexports::calloop::{
    Interest, LoopHandle, Mode, PostAction, RegistrationToken, generic::Generic,
};

use crate::desktop::Desktop;
use commands::{Query, Request};

const MAX_CONNECTIONS: usize = 64;
const MAX_REQUEST_BYTES: usize = 4095;
/// Maximum buffered IPC reply size, including the newline.
pub const MAX_REPLY_BYTES: usize = 256 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Default)]
pub(crate) struct Events {
    accepted: Vec<UnixStream>,
    readable: Vec<u64>,
    writable: Vec<u64>,
}

/// Loop state exposing queued IPC socket events to `calloop` callbacks.
pub(crate) trait HasIpcEvents {
    fn ipc_events_mut(&mut self) -> &mut Events;
}

pub(crate) struct Server {
    path: PathBuf,
    next_id: u64,
    connections: HashMap<u64, Connection>,
}

enum Phase {
    Request(Vec<u8>),
    Reply,
    Watch(Query, Option<Value>),
}

struct Connection {
    stream: UnixStream,
    read_token: Option<RegistrationToken>,
    write_token: Option<RegistrationToken>,
    phase: Phase,
    opened: Instant,
    pending: Vec<u8>,
    sent: usize,
}

impl Server {
    pub(crate) fn bind<S: HasIpcEvents + 'static>(
        handle: &LoopHandle<'_, S>,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let runtime = env::var_os("XDG_RUNTIME_DIR")
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "XDG_RUNTIME_DIR is not set"))?;
        let path = Path::new(&runtime).join(format!("mango-{}.sock", std::process::id()));
        let listener = UnixListener::bind(&path)?;
        let server = Self {
            path,
            next_id: 0,
            connections: HashMap::new(),
        };
        fs::set_permissions(&server.path, fs::Permissions::from_mode(0o600))?;
        listener.set_nonblocking(true)?;
        handle.insert_source(
            Generic::new(listener, Interest::READ, Mode::Level),
            |_, listener, state| {
                let events = state.ipc_events_mut();
                for _ in 0..MAX_CONNECTIONS {
                    match listener.accept() {
                        Ok((stream, _)) => events.accepted.push(stream),
                        Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                        Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                        Err(error) => {
                            eprintln!("mango-rust: IPC accept: {error}");
                            break;
                        }
                    }
                }
                Ok(PostAction::Continue)
            },
        )?;
        Ok(server)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    fn add_client<S: HasIpcEvents + 'static>(
        &mut self,
        stream: UnixStream,
        handle: &LoopHandle<'_, S>,
    ) -> io::Result<()> {
        if self.connections.len() >= MAX_CONNECTIONS {
            return Ok(());
        }
        stream.set_nonblocking(true)?;
        let id = self.next_id;
        self.next_id += 1;
        let read_token = handle
            .insert_source(
                Generic::new(stream.try_clone()?, Interest::READ, Mode::Level),
                move |_, _, state| {
                    state.ipc_events_mut().readable.push(id);
                    Ok(PostAction::Continue)
                },
            )
            .map_err(|error| io::Error::other(error.to_string()))?;
        self.connections.insert(
            id,
            Connection {
                stream,
                read_token: Some(read_token),
                write_token: None,
                phase: Phase::Request(Vec::new()),
                opened: Instant::now(),
                pending: Vec::new(),
                sent: 0,
            },
        );
        Ok(())
    }

    pub(crate) fn process<S: HasIpcEvents + 'static>(
        &mut self,
        events: &mut Events,
        desktop: &mut Desktop,
        handle: &LoopHandle<'_, S>,
    ) -> bool {
        if !events.accepted.is_empty() {
            self.connections.retain(|_, conn| {
                let keep = matches!(conn.phase, Phase::Watch(..))
                    || conn.opened.elapsed() < REQUEST_TIMEOUT;
                if !keep {
                    conn.remove_sources(handle);
                }
                keep
            });
        }
        for stream in events.accepted.drain(..) {
            if let Err(error) = self.add_client(stream, handle) {
                eprintln!("mango-rust: IPC client: {error}");
            }
        }

        let mut changed = false;
        for id in events.readable.drain(..) {
            let Some(conn) = self.connections.get_mut(&id) else {
                continue;
            };
            let request = match conn.read_request() {
                Ok(Some(line)) => Request::parse(&line),
                Ok(None) => continue,
                Err(error) if error.kind() == io::ErrorKind::InvalidData => Err("invalid request"),
                Err(_) => {
                    self.disconnect(id, handle);
                    continue;
                }
            };
            let mut dispatched = false;
            let value = match request {
                Ok(Request::Get(query)) => Some(query.read(desktop)),
                Ok(Request::Watch(query)) => {
                    let value = query.watch(desktop);
                    conn.phase = Phase::Watch(query, value.clone());
                    value
                }
                Ok(Request::Dispatch(action, target_client)) => {
                    dispatched = true;
                    Some(action.apply(desktop, target_client))
                }
                Err(error) => Some(json!({ "error": error })),
            };
            if !matches!(conn.phase, Phase::Watch(..)) {
                conn.phase = Phase::Reply;
                if let Some(token) = conn.read_token.take() {
                    handle.remove(token);
                }
            }
            if let Some(value) = value {
                if conn.queue(&value).is_err() {
                    self.disconnect(id, handle);
                } else {
                    self.flush(id, handle);
                }
            }
            if dispatched {
                changed = true;
                self.publish(desktop, handle);
            }
        }
        for id in events.writable.drain(..) {
            self.flush(id, handle);
        }
        changed
    }

    // Device watches are event streams. Repeated input from one device
    // must survive the normal snapshot deduplication in publish().
    pub(crate) fn publish_device_events<S: HasIpcEvents + 'static>(
        &mut self,
        events: impl Iterator<Item = Value>,
        handle: &LoopHandle<'_, S>,
    ) {
        let watchers: Vec<_> = self
            .connections
            .iter()
            .filter_map(|(&id, conn)| {
                matches!(conn.phase, Phase::Watch(Query::Devices, _)).then_some(id)
            })
            .collect();
        if watchers.is_empty() {
            return;
        }
        for event in events {
            for &id in &watchers {
                if let Some(conn) = self.connections.get_mut(&id) {
                    if conn.queue(&event).is_err() {
                        self.disconnect(id, handle);
                    } else {
                        self.flush(id, handle);
                    }
                }
            }
        }
    }

    pub(crate) fn publish<S: HasIpcEvents + 'static>(
        &mut self,
        desktop: &Desktop,
        handle: &LoopHandle<'_, S>,
    ) {
        let mut pending = Vec::new();
        let mut failed = Vec::new();
        for (&id, conn) in &mut self.connections {
            let Phase::Watch(query, last) = &mut conn.phase else {
                continue;
            };
            if matches!(query, Query::Devices) {
                continue;
            }
            let value = query.watch(desktop);
            if value == *last {
                continue;
            }
            *last = value.clone();
            if let Some(value) = value {
                if conn.queue(&value).is_ok() {
                    pending.push(id);
                } else {
                    failed.push(id);
                }
            }
        }
        for id in failed {
            self.disconnect(id, handle);
        }
        for id in pending {
            self.flush(id, handle);
        }
    }

    fn flush<S: HasIpcEvents + 'static>(&mut self, id: u64, handle: &LoopHandle<'_, S>) {
        let Some(conn) = self.connections.get_mut(&id) else {
            return;
        };
        if conn.flush(id, handle).unwrap_or(true) {
            self.disconnect(id, handle);
        }
    }

    fn disconnect<S>(&mut self, id: u64, handle: &LoopHandle<'_, S>) {
        if let Some(conn) = self.connections.remove(&id) {
            conn.remove_sources(handle);
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

impl Connection {
    fn read_request(&mut self) -> io::Result<Option<String>> {
        let mut chunk = [0; 1024];
        loop {
            let count = match self.stream.read(&mut chunk) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(count) => count,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(None),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            };
            let Phase::Request(request) = &mut self.phase else {
                // Watch clients only read replies. Drain any data they send without parsing it.
                return Ok(None);
            };
            let bytes = &chunk[..count];
            let end = bytes.iter().position(|&byte| byte == b'\n');
            let content = &bytes[..end.unwrap_or(count)];
            if request.len() + content.len() >= MAX_REQUEST_BYTES {
                return Err(io::ErrorKind::InvalidData.into());
            }
            request.extend_from_slice(content);
            if end.is_some() {
                let line = String::from_utf8(std::mem::take(request))
                    .map_err(|_| io::ErrorKind::InvalidData)?;
                return Ok(Some(line));
            }
        }
    }

    fn queue(&mut self, value: &Value) -> io::Result<()> {
        let message = serde_json::to_vec(value)?;
        // Keep memory bounded when a subscriber stops reading.
        self.pending.drain(..self.sent);
        self.sent = 0;
        if self.pending.len() + message.len() >= MAX_REPLY_BYTES {
            return Err(io::ErrorKind::InvalidData.into());
        }
        self.pending.extend(message);
        self.pending.push(b'\n');
        Ok(())
    }

    fn flush<S: HasIpcEvents + 'static>(
        &mut self,
        id: u64,
        handle: &LoopHandle<'_, S>,
    ) -> io::Result<bool> {
        while self.sent < self.pending.len() {
            match self.stream.write(&self.pending[self.sent..]) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(count) => self.sent += count,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    if self.write_token.is_none() {
                        self.write_token = Some(
                            handle
                                .insert_source(
                                    Generic::new(
                                        self.stream.try_clone()?,
                                        Interest::WRITE,
                                        Mode::Level,
                                    ),
                                    move |_, _, state| {
                                        state.ipc_events_mut().writable.push(id);
                                        Ok(PostAction::Continue)
                                    },
                                )
                                .map_err(|error| io::Error::other(error.to_string()))?,
                        );
                    }
                    return Ok(false);
                }
                Err(error) => return Err(error),
            }
        }
        if let Some(token) = self.write_token.take() {
            handle.remove(token);
        }
        self.pending.clear();
        self.sent = 0;
        Ok(matches!(self.phase, Phase::Reply))
    }

    fn remove_sources<S>(&self, handle: &LoopHandle<'_, S>) {
        for token in [self.read_token, self.write_token].into_iter().flatten() {
            handle.remove(token);
        }
    }
}
