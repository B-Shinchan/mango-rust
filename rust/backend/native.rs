//! Native Linux DRM/KMS, `libseat`, `udev`, and `libinput` backend.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    error::Error,
    ffi::OsString,
    io::{self, Write},
    os::{fd::AsFd, unix::net::UnixStream},
    path::Path,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use smithay::{
    backend::{
        allocator::{
            Fourcc,
            gbm::{GbmAllocator, GbmBufferFlags, GbmDevice},
        },
        drm::{
            DrmDevice, DrmDeviceFd, DrmError, DrmEvent, DrmNode, NodeType,
            compositor::{FrameError, FrameFlags, PrimaryPlaneElement},
            exporter::gbm::GbmFramebufferExporter,
            output::{DrmOutput, DrmOutputManager, DrmOutputRenderElements},
        },
        input::{InputBackend, InputEvent},
        libinput::{LibinputInputBackend, LibinputSessionInterface},
        renderer::{
            Color32F, ImportDma,
            element::{
                Kind,
                memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
                surface::{WaylandSurfaceRenderElement, render_elements_from_surface_tree},
            },
            gles::GlesRenderer,
            multigpu::{GpuManager, MultiRenderer, gbm::GbmGlesBackend},
        },
        session::{Event as SessionEvent, Session, libseat::LibSeatSession},
        udev::{UdevBackend, UdevEvent, primary_gpu},
    },
    desktop::space::SpaceRenderElements,
    input::pointer::{CursorImageStatus, CursorImageSurfaceData},
    output::{Mode, Output, PhysicalProperties, Subpixel},
    reexports::{
        calloop::{
            EventLoop, Interest, LoopHandle, Mode as PollMode, PostAction, RegistrationToken,
            generic::Generic,
            signals::{Signal, Signals},
            timer::{TimeoutAction, Timer},
        },
        drm::control::{Device as ControlDevice, Mode as DrmMode, ModeTypeFlags, connector, crtc},
        input::Libinput,
        rustix::fs::OFlags,
        wayland_server::{Display, backend::GlobalId},
    },
    render_elements,
    utils::{DeviceFd, IsAlive, Logical, Point, Rectangle, Transform},
    wayland::{
        compositor::with_states, dmabuf::DmabufFeedbackBuilder, socket::ListeningSocketSource,
    },
};
use tracing::{debug, error, info, warn};

use super::{OutputSerial, edid::Identity};
use crate::{
    backend, config::MangoConfig, desktop::Desktop, ipc, layer_shell::LayerPass,
    protocols::ClientState,
};

const SUPPORTED_COLOR_FORMATS: [Fourcc; 2] = [Fourcc::Argb8888, Fourcc::Xrgb8888];
const CURSOR_SIZE: i32 = 64;
const CURSOR_ARROW_HEIGHT: i32 = 16;
const DRM_RESUME_RETRY_DELAY: Duration = Duration::from_millis(100);
const DRM_RESUME_RETRIES: u8 = 10;

type BackendApi = GbmGlesBackend<GlesRenderer, DrmDeviceFd>;
type NativeRenderer<'a> = MultiRenderer<'a, 'a, BackendApi, BackendApi>;
type NativeOutputManager = DrmOutputManager<
    GbmAllocator<DrmDeviceFd>,
    GbmFramebufferExporter<DrmDeviceFd>,
    Option<u64>,
    DrmDeviceFd,
>;
type NativeDrmOutput = DrmOutput<
    GbmAllocator<DrmDeviceFd>,
    GbmFramebufferExporter<DrmDeviceFd>,
    Option<u64>,
    DrmDeviceFd,
>;

render_elements! {
    pub NativeRenderElements<='a, NativeRenderer<'a>>;
    Space = crate::desktop::scene::SceneElement<NativeRenderer<'a>>,
    CursorSurface = WaylandSurfaceRenderElement<NativeRenderer<'a>>,
    CursorMemory = MemoryRenderBufferRenderElement<NativeRenderer<'a>>,
}

// Keep retrying a failed commit even if no new client or input event arrives.
// A persistent failure must not spin the event loop at the display refresh rate.
fn frame_retry_delay(period: Duration, failures: u8) -> Duration {
    period
        .max(Duration::from_millis(1))
        .saturating_mul(1 << failures.min(10))
        .min(Duration::from_secs(1))
}

struct OutputSurface {
    frame_failures: u8,
    output: Output,
    global_id: GlobalId,
    drm_output: NativeDrmOutput,
    connector: connector::Handle,
    last_lock_frame: Option<u64>,
    pending_frame: bool,
    needs_redraw: bool,
    frame_duration: Duration,
    retry_token: Option<RegistrationToken>,
}

// A hotplug event can precede usable EDID or seat access. Retry failed
// connector scans and libinput resume independently. A new event starts a fresh, bounded retry sequence.
#[derive(Default)]
struct DeviceRetry {
    due: Option<Instant>,
    attempts: u8,
}
impl DeviceRetry {
    fn incomplete(&mut self, now: Instant) {
        if self.attempts < 5 {
            self.due = Some(now + Duration::from_millis(100 << self.attempts));
            self.attempts += 1;
        } else {
            self.due = None;
        }
    }
    fn take_due(&mut self, now: Instant) -> bool {
        if self.due.is_some_and(|deadline| now >= deadline) {
            self.due = None;
            return true;
        }
        false
    }
}

struct GpuBackend {
    connector_retry: DeviceRetry,
    drm_output_manager: NativeOutputManager,
    drm_token: RegistrationToken,
    render_node: DrmNode,
    surfaces: HashMap<crtc::Handle, OutputSurface>,
    connectors: HashMap<connector::Handle, crtc::Handle>,
    resume_retry: Option<(Instant, u8)>,
}

struct NativeState {
    desktop: Desktop,
    backends: HashMap<DrmNode, GpuBackend>,
    gpu_manager: Rc<RefCell<GpuManager<BackendApi>>>,
    devices: Vec<smithay::reexports::input::Device>,
    libinput: Libinput,
    input_retry: DeviceRetry,
    session: LibSeatSession,
    primary_node: DrmNode,
    dmabuf_initialized: bool,
    cursor_buffer: MemoryRenderBuffer,
    paused: bool,
    running: bool,
    clock: Instant,
    clients: Vec<UnixStream>,
    wayland: bool,
    drm_events: Vec<(DrmNode, DrmEvent)>,
    udev_events: Vec<UdevEvent>,
    session_events: Vec<SessionEvent>,
    input_events: Vec<InputEvent<LibinputInputBackend>>,
    scheduled_redraws: Vec<(DrmNode, crtc::Handle)>,
    ipc_events: ipc::Events,
}

impl ipc::HasIpcEvents for NativeState {
    fn ipc_events_mut(&mut self) -> &mut ipc::Events {
        &mut self.ipc_events
    }
}

/// Formats a Wayland/DRM connector name such as `DP-1` or `HDMI-A-1`.
pub(crate) fn connector_name(interface: connector::Interface, interface_id: u32) -> String {
    format!("{}-{interface_id}", interface.as_str())
}

/// Minimal display mode metadata used for pure preferred-mode selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ModeCandidate {
    pub(crate) width: u16,
    pub(crate) height: u16,
    pub(crate) vrefresh: u32,
    pub(crate) preferred: bool,
}

/// Selects the preferred display mode index, falling back to highest resolution and refresh rate.
pub(crate) fn select_preferred_mode_index(modes: &[ModeCandidate]) -> Option<usize> {
    if let Some(index) = modes.iter().position(|mode| mode.preferred) {
        return Some(index);
    }
    modes
        .iter()
        .enumerate()
        .max_by_key(|(_, mode)| {
            (
                u64::from(mode.width) * u64::from(mode.height),
                mode.vrefresh,
            )
        })
        .map(|(index, _)| index)
}

/// Selects the preferred DRM display mode, falling back to highest resolution and refresh rate.
pub(crate) fn select_preferred_drm_mode(modes: &[DrmMode]) -> Option<DrmMode> {
    let candidates: Vec<_> = modes
        .iter()
        .map(|mode| {
            let (width, height) = mode.size();
            ModeCandidate {
                width,
                height,
                vrefresh: mode.vrefresh(),
                preferred: mode.mode_type().contains(ModeTypeFlags::PREFERRED),
            }
        })
        .collect();
    select_preferred_mode_index(&candidates).map(|index| modes[index])
}

/// Picks an unused CRTC from `possible_crtcs`, preserving `current_crtc` when available.
pub(crate) fn pick_crtc(
    possible_crtcs: &[crtc::Handle],
    current_crtc: Option<crtc::Handle>,
    used: &HashSet<crtc::Handle>,
) -> Option<crtc::Handle> {
    if let Some(current) = current_crtc
        && possible_crtcs.contains(&current)
        && !used.contains(&current)
    {
        return Some(current);
    }
    possible_crtcs
        .iter()
        .copied()
        .find(|crtc| !used.contains(crtc))
}

/// Places a newly hotplugged output directly to the right of all currently mapped outputs.
pub(crate) fn next_output_origin(existing: &[Rectangle<i32, Logical>]) -> Point<i32, Logical> {
    let x = existing
        .iter()
        .map(|geo| geo.loc.x + geo.size.w)
        .max()
        .unwrap_or(0);
    Point::from((x, 0))
}

fn render_cursor_pixels(pixels: &mut [u8]) {
    pixels.fill(0);
    for y in 0..CURSOR_ARROW_HEIGHT {
        let max_x = if y < 11 {
            y + 1
        } else {
            (CURSOR_ARROW_HEIGHT - y + 5).max(1)
        }
        .min(CURSOR_ARROW_HEIGHT);
        for x in 0..max_x {
            let offset = ((y * CURSOR_SIZE + x) * 4) as usize;
            let border = x == 0 || y == 0 || x + 1 == max_x || y == CURSOR_ARROW_HEIGHT - 1;
            let color = if border {
                [20, 20, 20, 255]
            } else {
                [255, 255, 255, 255]
            };
            pixels[offset..offset + 4].copy_from_slice(&color);
        }
    }
}

fn default_cursor_buffer() -> MemoryRenderBuffer {
    let mut buffer = MemoryRenderBuffer::new(
        Fourcc::Argb8888,
        (CURSOR_SIZE, CURSOR_SIZE),
        1,
        Transform::Normal,
        None,
    );
    let mut render = buffer.render();
    let _ = render.draw(|pixels| {
        render_cursor_pixels(pixels);
        Result::<_, ()>::Ok(vec![Rectangle::from_size(
            (CURSOR_SIZE, CURSOR_SIZE).into(),
        )])
    });
    drop(render);
    buffer
}

fn resolve_render_node(node: DrmNode) -> DrmNode {
    node.node_with_type(NodeType::Render)
        .and_then(Result::ok)
        .unwrap_or(node)
}

fn mode_frame_duration(mode: Mode) -> Duration {
    let refresh_mhz = u64::try_from(mode.refresh).unwrap_or(60_000).max(1_000);
    Duration::from_nanos(1_000_000_000_000 / refresh_mhz)
}

fn connector_is_disconnected(listed: bool, state: Option<connector::State>) -> bool {
    !listed || state == Some(connector::State::Disconnected)
}

// Return false on a termination signal so the caller exits before opening devices.
fn wait_for_initial_seat(
    seat: &str,
    timeout: Duration,
    mut dispatch: impl FnMut(Duration) -> Result<(bool, bool), Box<dyn Error>>,
) -> Result<bool, Box<dyn Error>> {
    let deadline = Instant::now() + timeout;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(io::Error::new(io::ErrorKind::TimedOut,
                format!("libseat did not activate {seat} within {timeout:?}. Check that the login owns the active VT before starting Mango")
            ).into());
        }
        let (running, active) = dispatch(remaining)?;
        if !running || active {
            return Ok(running);
        }
    }
}

fn startup_gpu_error(seat: &str, failures: &[String]) -> io::Error {
    if failures.is_empty() {
        return io::Error::new(
            io::ErrorKind::NotFound,
            format!("no DRM devices enumerated on {seat}"),
        );
    }
    io::Error::other(format!(
        "DRM initialization failed on {seat}: {}",
        failures.join("; ")
    ))
}

fn device_is_primary_kms(dev: u64) -> Result<DrmNode, Box<dyn Error>> {
    let node = DrmNode::from_dev_id(dev)?;
    if node.ty() != NodeType::Primary {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("ignoring non-primary DRM device node {node}"),
        )
        .into());
    }
    Ok(node)
}

impl NativeState {
    fn handle_udev_event(&mut self, event: UdevEvent, handle: &LoopHandle<'_, NativeState>) {
        match event {
            UdevEvent::Added { device_id, path } => {
                if let Err(err) = self.device_added(device_id, &path, handle) {
                    warn!("skipping DRM device {}: {err}", path.display());
                }
            }
            UdevEvent::Changed { device_id } => {
                if let Ok(node) = device_is_primary_kms(device_id)
                    && let Err(err) = self.scan_connectors(node, handle)
                {
                    warn!("failed updating connectors on {node}: {err}");
                }
            }
            UdevEvent::Removed { device_id } => {
                if let Ok(node) = DrmNode::from_dev_id(device_id) {
                    self.device_removed(node, handle);
                }
            }
        }
    }

    fn device_added(
        &mut self,
        device_id: u64,
        path: &Path,
        handle: &LoopHandle<'_, NativeState>,
    ) -> Result<(), Box<dyn Error>> {
        let node = device_is_primary_kms(device_id)?;
        if self.backends.contains_key(&node) {
            return Ok(());
        }

        info!("opening DRM KMS device {} ({node})", path.display());
        let fd = self
            .session
            .open(path, OFlags::RDWR | OFlags::CLOEXEC | OFlags::NOCTTY)
            .map_err(|err| {
                io::Error::other(format!("libseat open {} failed: {err}", path.display()))
            })?;
        let drm_fd = DrmDeviceFd::new(DeviceFd::from(fd));

        let (drm, notifier) = DrmDevice::new(drm_fd.clone(), true)
            .map_err(|err| io::Error::other(format!("DRM/KMS device creation failed: {err}")))?;
        let gbm = GbmDevice::new(drm_fd)
            .map_err(|err| io::Error::other(format!("GBM device creation failed: {err}")))?;
        let render_node = resolve_render_node(node);

        self.gpu_manager
            .borrow_mut()
            .as_mut()
            .add_node(render_node, gbm.clone())
            .map_err(|err| {
                io::Error::other(format!("EGL/GBM renderer registration failed: {err}"))
            })?;

        let formats = {
            let mut gpu = self.gpu_manager.borrow_mut();
            let renderer = gpu.single_renderer(&render_node).map_err(|err| {
                io::Error::other(format!("EGL renderer initialization failed: {err}"))
            })?;
            renderer.dmabuf_formats()
        };

        if !self.dmabuf_initialized && (node == self.primary_node || self.backends.is_empty()) {
            let dmabuf_formats: Vec<_> = formats.iter().copied().collect();
            let feedback =
                DmabufFeedbackBuilder::new(render_node.dev_id(), dmabuf_formats).build()?;
            let gpu_for_dmabuf = self.gpu_manager.clone();
            let validator_node = render_node;
            self.desktop.init_dmabuf(
                &feedback,
                Box::new(move |dmabuf| {
                    let Ok(mut gpu) = gpu_for_dmabuf.try_borrow_mut() else {
                        return true;
                    };
                    gpu.single_renderer(&validator_node)
                        .and_then(|mut renderer| renderer.import_dmabuf(dmabuf, None).map(|_| ()))
                        .is_ok()
                }),
            );
            self.dmabuf_initialized = true;
            self.primary_node = render_node;
        }

        let allocator = GbmAllocator::new(
            gbm.clone(),
            GbmBufferFlags::RENDERING | GbmBufferFlags::SCANOUT,
        );
        let exporter = GbmFramebufferExporter::new(gbm.clone(), Some(render_node));
        let drm_output_manager = DrmOutputManager::new(
            drm,
            allocator,
            exporter,
            Some(gbm),
            SUPPORTED_COLOR_FORMATS,
            formats,
        );

        let event_node = node;
        let drm_token = handle.insert_source(notifier, move |event, _, state| {
            state.drm_events.push((event_node, event));
        })?;

        self.backends.insert(
            node,
            GpuBackend {
                drm_output_manager,
                drm_token,
                render_node,
                surfaces: HashMap::new(),
                connectors: HashMap::new(),
                resume_retry: None,
                connector_retry: DeviceRetry::default(),
            },
        );

        self.scan_connectors(node, handle)
    }

    fn device_removed(&mut self, node: DrmNode, handle: &LoopHandle<'_, NativeState>) {
        let Some(mut backend) = self.backends.remove(&node) else {
            return;
        };
        handle.remove(backend.drm_token);
        let mut unmapped = false;
        for (_, mut surface) in backend.surfaces.drain() {
            if let Some(token) = surface.retry_token.take() {
                handle.remove(token);
            }
            self.desktop.space.unmap_output(&surface.output);
            self.desktop
                .display
                .remove_global::<Desktop>(surface.global_id);
            self.desktop.remove_output(&surface.output);
            unmapped = true;
        }
        self.gpu_manager
            .borrow_mut()
            .as_mut()
            .remove_node(&backend.render_node);
        if unmapped {
            self.desktop.relayout();
        }
    }

    fn scan_connectors(
        &mut self,
        node: DrmNode,
        handle: &LoopHandle<'_, NativeState>,
    ) -> Result<(), Box<dyn Error>> {
        if let Some(backend) = self.backends.get_mut(&node) {
            backend.connector_retry = DeviceRetry::default();
        }
        self.probe_connectors(node, handle)
    }

    fn probe_connectors(
        &mut self,
        node: DrmNode,
        handle: &LoopHandle<'_, NativeState>,
    ) -> Result<(), Box<dyn Error>> {
        let mut incomplete = false;
        let result = self.probe_outputs(node, handle, &mut incomplete);
        if (result.is_err() || incomplete)
            && let Some(backend) = self.backends.get_mut(&node)
        {
            backend.connector_retry.incomplete(Instant::now());
            if backend.connector_retry.due.is_none() {
                warn!(
                    "DRM connector retries exhausted for {node}; waiting for hotplug or session activation"
                );
            }
        }
        result
    }

    fn probe_outputs(
        &mut self,
        node: DrmNode,
        handle: &LoopHandle<'_, NativeState>,
        incomplete: &mut bool,
    ) -> Result<(), Box<dyn Error>> {
        if self.paused {
            return Ok(());
        }

        let (res_handles, connector_infos, render_node) = {
            let Some(backend) = self.backends.get(&node) else {
                return Ok(());
            };
            let device = backend.drm_output_manager.device();
            if !device.is_active() {
                return Ok(());
            }
            let res_handles = device.resource_handles()?;
            let mut infos = Vec::with_capacity(res_handles.connectors().len());
            for &conn_handle in res_handles.connectors() {
                match device.get_connector(conn_handle, true) {
                    Ok(info) => {
                        *incomplete |= info.state() == connector::State::Unknown;
                        infos.push((conn_handle, info));
                    }
                    Err(err) => {
                        *incomplete = true;
                        warn!("failed probing DRM connector {conn_handle:?}: {err}");
                    }
                }
            }
            (res_handles, infos, backend.render_node)
        };

        let connector_states: HashMap<_, _> = connector_infos
            .iter()
            .map(|(connector, info)| (*connector, info.state()))
            .collect();

        let mut layout_changed = false;
        let disconnected: Vec<(connector::Handle, crtc::Handle)> = self
            .backends
            .get(&node)
            .map(|backend| {
                backend
                    .connectors
                    .iter()
                    .filter(|(connector, _)| {
                        // A failed probe or unknown state can be temporary during resume.
                        connector_is_disconnected(
                            res_handles.connectors().contains(connector),
                            connector_states.get(connector).copied(),
                        )
                    })
                    .map(|(&conn, &crtc)| (conn, crtc))
                    .collect()
            })
            .unwrap_or_default();

        for (conn_handle, crtc_handle) in disconnected {
            if let Some(backend) = self.backends.get_mut(&node) {
                backend.connectors.remove(&conn_handle);
                if let Some(mut surface) = backend.surfaces.remove(&crtc_handle) {
                    if let Some(token) = surface.retry_token.take() {
                        handle.remove(token);
                    }
                    info!("DRM output disconnected: {}", surface.output.name());
                    self.desktop.space.unmap_output(&surface.output);
                    self.desktop
                        .display
                        .remove_global::<Desktop>(surface.global_id);
                    self.desktop.remove_output(&surface.output);
                    layout_changed = true;
                }
            }
        }

        for (conn_handle, info) in connector_infos {
            if info.state() != connector::State::Connected {
                continue;
            }
            if self
                .backends
                .get(&node)
                .is_some_and(|b| b.connectors.contains_key(&conn_handle))
            {
                continue;
            }

            let Some(drm_mode) = select_preferred_drm_mode(info.modes()) else {
                *incomplete = true;
                warn!("connector {:?} has no usable display modes", conn_handle);
                continue;
            };

            let (possible_crtcs, current_crtc, used_crtcs, identity) = {
                let Some(backend) = self.backends.get(&node) else {
                    continue;
                };
                let device = backend.drm_output_manager.device();
                let mut crtcs = Vec::new();
                for &enc_handle in info.encoders() {
                    if let Ok(enc_info) = device.get_encoder(enc_handle) {
                        for crtc in res_handles.filter_crtcs(enc_info.possible_crtcs()) {
                            if !crtcs.contains(&crtc) {
                                crtcs.push(crtc);
                            }
                        }
                    }
                }
                let current_crtc = info
                    .current_encoder()
                    .and_then(|enc| device.get_encoder(enc).ok())
                    .and_then(|enc_info| enc_info.crtc());
                let used: HashSet<_> = backend.surfaces.keys().copied().collect();
                (
                    crtcs,
                    current_crtc,
                    used,
                    Identity::for_connector(device, conn_handle),
                )
            };

            let Some(crtc_handle) = pick_crtc(&possible_crtcs, current_crtc, &used_crtcs) else {
                warn!(
                    "no free CRTC available for connector {}",
                    connector_name(info.interface(), info.interface_id())
                );
                continue;
            };

            let name = connector_name(info.interface(), info.interface_id());
            let (phys_w, phys_h) = info.size().unwrap_or((0, 0));
            let Identity {
                make,
                model,
                serial,
            } = identity.unwrap_or_else(|| Identity {
                make: "DRM".into(),
                model: name.clone(),
                serial: None,
            });
            let output = Output::new(
                name.clone(),
                PhysicalProperties {
                    size: (phys_w as i32, phys_h as i32).into(),
                    subpixel: Subpixel::Unknown,
                    make,
                    model,
                },
            );
            if let Some(serial) = serial {
                output
                    .user_data()
                    .insert_if_missing(|| OutputSerial(serial));
            }
            let wl_mode = Mode::from(drm_mode);
            let origin = next_output_origin(
                &self
                    .desktop
                    .space
                    .outputs()
                    .filter_map(|existing| self.desktop.space.output_geometry(existing))
                    .collect::<Vec<_>>(),
            );
            output.change_current_state(Some(wl_mode), Some(Transform::Normal), None, Some(origin));
            output.set_preferred(wl_mode);

            let init_result = (|| -> Result<_, Box<dyn Error>> {
                let mut gpu = self.gpu_manager.borrow_mut();
                let mut renderer = if self.primary_node == render_node {
                    gpu.single_renderer(&render_node)?
                } else {
                    gpu.renderer(&self.primary_node, &render_node, Fourcc::Argb8888)?
                };
                let empty_elements: DrmOutputRenderElements<
                    NativeRenderer<'_>,
                    NativeRenderElements<'_>,
                > = DrmOutputRenderElements::new();
                let backend = self.backends.get_mut(&node).expect("backend exists");
                Ok(backend.drm_output_manager.initialize_output(
                    crtc_handle,
                    drm_mode,
                    &[conn_handle],
                    &output,
                    None,
                    &mut renderer,
                    &empty_elements,
                )?)
            })();

            match init_result {
                Ok(drm_output) => {
                    let global_id = output.create_global::<Desktop>(&self.desktop.display);
                    self.desktop.space.map_output(&output, origin);
                    info!(
                        "initialized DRM output {} ({}x{}@{}mHz at {},{})",
                        name, wl_mode.size.w, wl_mode.size.h, wl_mode.refresh, origin.x, origin.y
                    );
                    self.desktop.apply_tag_rules_for_output(&output);
                    if let Some(backend) = self.backends.get_mut(&node) {
                        backend.connectors.insert(conn_handle, crtc_handle);
                        backend.surfaces.insert(
                            crtc_handle,
                            OutputSurface {
                                output,
                                global_id,
                                drm_output,
                                connector: conn_handle,
                                last_lock_frame: None,
                                pending_frame: false,
                                needs_redraw: true,
                                frame_duration: mode_frame_duration(wl_mode),
                                frame_failures: 0,
                                retry_token: None,
                            },
                        );
                    }
                    layout_changed = true;
                }
                Err(err) => {
                    *incomplete = true;
                    warn!("failed initializing DRM output {name}: {err}");
                }
            }
        }

        if layout_changed {
            self.desktop.relayout();
        }
        Ok(())
    }

    fn send_frame_callbacks(&self, output: &Output) {
        let elapsed = self.clock.elapsed();
        if self.desktop.session_lock.active() {
            if let Some(surface) = self.desktop.session_lock.surface(output) {
                smithay::desktop::utils::send_frames_surface_tree(
                    surface,
                    output,
                    elapsed,
                    Some(Duration::ZERO),
                    |_, _| Some(output.clone()),
                );
            }
            return;
        }
        for window in self.desktop.space.elements() {
            window.send_frame(output, elapsed, Some(Duration::ZERO), |_, _| {
                Some(output.clone())
            });
        }
        self.desktop.layers.send_frames(output, elapsed);
    }

    fn handle_drm_event(
        &mut self,
        node: DrmNode,
        event: DrmEvent,
        handle: &LoopHandle<'_, NativeState>,
    ) {
        match event {
            DrmEvent::VBlank(crtc_handle) => {
                if self.paused {
                    return;
                }
                let (output, needs_redraw) = {
                    let Some(backend) = self.backends.get_mut(&node) else {
                        return;
                    };
                    let Some(surface) = backend.surfaces.get_mut(&crtc_handle) else {
                        return;
                    };
                    if !surface.pending_frame {
                        return;
                    }
                    surface.pending_frame = false;
                    match surface.drm_output.frame_submitted() {
                        Ok(Some(generation)) if !self.paused => self
                            .desktop
                            .session_lock
                            .presented(&surface.output, generation),
                        Err(err) => {
                            warn!("frame_submitted failed on {:?}: {err}", surface.connector);
                            Self::schedule_retry(surface, node, crtc_handle, handle);
                            return;
                        }
                        _ => {}
                    }
                    (surface.output.clone(), surface.needs_redraw)
                };
                self.send_frame_callbacks(&output);
                if needs_redraw
                    && !self.paused
                    && let Err(err) = self.render_surface(node, crtc_handle, handle)
                {
                    warn!("vblank redraw failed on {crtc_handle:?}: {err}");
                }
            }
            DrmEvent::Error(err) => {
                error!("DRM device error on {node}: {err}");
            }
        }
    }

    fn handle_session_event(&mut self, event: SessionEvent, handle: &LoopHandle<'_, NativeState>) {
        match event {
            SessionEvent::PauseSession => {
                info!("pausing DRM/libinput session");
                // Discard events collected under the previous DRM master.
                self.drm_events.clear();
                self.scheduled_redraws.clear();
                self.input_retry = DeviceRetry::default();
                self.libinput.suspend();
                let time = self.clock.elapsed().as_millis() as u32;
                pause_native_session(
                    &mut self.desktop,
                    &mut self.paused,
                    &mut self.input_events,
                    time,
                );
                for backend in self.backends.values_mut() {
                    backend.resume_retry = None;
                    backend.connector_retry = DeviceRetry::default();
                    backend.drm_output_manager.pause();
                    for surface in backend.surfaces.values_mut() {
                        if let Some(token) = surface.retry_token.take() {
                            handle.remove(token);
                        }
                        surface.frame_failures = 0;
                        surface.pending_frame = false;
                    }
                }
            }
            SessionEvent::ActivateSession => {
                info!("activating DRM/libinput session");
                self.paused = false;
                self.input_events.clear();
                let nodes: Vec<_> = self.backends.keys().copied().collect();
                for node in nodes {
                    self.resume_drm_device(node, DRM_RESUME_RETRIES, handle);
                }
                self.input_retry = DeviceRetry::default();
                self.resume_input();
            }
        }
    }

    fn resume_input(&mut self) {
        if self.libinput.resume().is_ok() {
            self.input_retry = DeviceRetry::default();
            return;
        }
        self.input_retry.incomplete(Instant::now());
        if self.input_retry.due.is_some() {
            warn!("libinput resume failed after VT activation, retrying");
        } else {
            error!("libinput still unavailable after five retries on the active VT");
        }
    }

    fn resume_drm_device(
        &mut self,
        node: DrmNode,
        retries: u8,
        handle: &LoopHandle<'_, NativeState>,
    ) -> bool {
        let Some(backend) = self.backends.get_mut(&node) else {
            return false;
        };
        backend.resume_retry = None;
        if let Err(err) = backend.drm_output_manager.activate(true) {
            // Smithay marks the device active before resetting its connectors.
            backend.drm_output_manager.pause();
            if retries > 0
                && matches!(&err, DrmError::Access(access) if access.source.kind() == io::ErrorKind::PermissionDenied)
            {
                debug!("DRM access on {node} is not ready after session activation: {err}");
                backend.resume_retry = Some((Instant::now() + DRM_RESUME_RETRY_DELAY, retries - 1));
            } else {
                error!("failed activating DRM output manager on {node}: {err}");
            }
            return false;
        }
        for surface in backend.surfaces.values_mut() {
            surface.drm_output.reset_buffers();
            surface.pending_frame = false;
            surface.needs_redraw = true;
        }
        if let Err(err) = self.scan_connectors(node, handle) {
            warn!("failed rescanning connectors on {node} after resume: {err}");
        }
        debug!("resumed DRM device {node}");
        true
    }

    fn retry_drm_devices(&mut self, now: Instant, handle: &LoopHandle<'_, NativeState>) -> bool {
        if self.paused {
            return false;
        }
        let ready: Vec<_> = self
            .backends
            .iter()
            .filter_map(|(&node, backend)| {
                let (deadline, retries) = backend.resume_retry?;
                (now >= deadline).then_some((node, retries))
            })
            .collect();
        let probes: Vec<_> = self
            .backends
            .iter_mut()
            .filter_map(|(&node, backend)| {
                (backend.resume_retry.is_none() && backend.connector_retry.take_due(now))
                    .then_some(node)
            })
            .collect();
        let mut redraw = false;
        for node in probes {
            if let Err(err) = self.probe_connectors(node, handle) {
                warn!("DRM connector rescan on {node} failed: {err}");
            }
            redraw = true;
        }
        for (node, retries) in ready {
            redraw |= self.resume_drm_device(node, retries, handle);
        }
        redraw
    }

    fn schedule_retry(
        surface: &mut OutputSurface,
        node: DrmNode,
        crtc_handle: crtc::Handle,
        handle: &LoopHandle<'_, NativeState>,
    ) {
        if surface.retry_token.is_some() {
            return;
        }
        let delay = frame_retry_delay(surface.frame_duration, surface.frame_failures);
        surface.frame_failures = surface.frame_failures.saturating_add(1);
        surface.needs_redraw = true;
        surface.drm_output.reset_buffers();
        let timer = Timer::from_duration(delay);
        match handle.insert_source(timer, move |_, _, state| {
            state.scheduled_redraws.push((node, crtc_handle));
            TimeoutAction::Drop
        }) {
            Ok(token) => surface.retry_token = Some(token),
            Err(err) => warn!("failed scheduling frame retry timer: {err}"),
        }
    }

    fn collect_output_elements<'a>(
        desktop: &Desktop,
        output: &Output,
        cursor_buffer: &MemoryRenderBuffer,
        renderer: &mut NativeRenderer<'a>,
    ) -> Vec<NativeRenderElements<'a>> {
        let mut elements = Vec::new();
        let output_scale = output.current_scale().fractional_scale();
        if let Some(output_geo) = desktop.space.output_geometry(output) {
            let pointer_pos = desktop.pointer_location();
            let in_output = pointer_pos.x >= f64::from(output_geo.loc.x)
                && pointer_pos.x < f64::from(output_geo.loc.x + output_geo.size.w)
                && pointer_pos.y >= f64::from(output_geo.loc.y)
                && pointer_pos.y < f64::from(output_geo.loc.y + output_geo.size.h);

            if in_output {
                let local_pos = pointer_pos - output_geo.loc.to_f64();
                match &desktop.cursor_status {
                    CursorImageStatus::Hidden => {}
                    CursorImageStatus::Named(_) => {
                        let physical = local_pos.to_physical_precise_round(output_scale);
                        if let Ok(cursor_elem) = MemoryRenderBufferRenderElement::from_buffer(
                            renderer,
                            physical,
                            cursor_buffer,
                            None,
                            None,
                            None,
                            Kind::Cursor,
                        ) {
                            elements.push(NativeRenderElements::CursorMemory(cursor_elem));
                        }
                    }
                    CursorImageStatus::Surface(surface) if surface.alive() => {
                        let hotspot = with_states(surface, |states| {
                            states
                                .data_map
                                .get::<CursorImageSurfaceData>()
                                .map(|attrs| attrs.lock().unwrap().hotspot)
                                .unwrap_or_default()
                        });
                        let origin =
                            (local_pos - hotspot.to_f64()).to_physical_precise_round(output_scale);
                        let tree: Vec<WaylandSurfaceRenderElement<NativeRenderer<'a>>> =
                            render_elements_from_surface_tree(
                                renderer,
                                surface,
                                origin,
                                output_scale,
                                1.0,
                                Kind::Cursor,
                            );
                        elements.extend(tree.into_iter().map(NativeRenderElements::CursorSurface));
                    }
                    CursorImageStatus::Surface(_) => {}
                }
            }
        }

        if let Some(bounds) = desktop.space.output_geometry(output) {
            let origin = bounds.loc;
            let wrap_layer =
                |element| NativeRenderElements::Space(SpaceRenderElements::Surface(element));
            if desktop.session_lock.active() {
                if let Some(surface) = desktop.session_lock.surface(output) {
                    let tree: Vec<WaylandSurfaceRenderElement<NativeRenderer<'a>>> =
                        render_elements_from_surface_tree(
                            renderer,
                            surface,
                            (0, 0),
                            output_scale,
                            1.0,
                            Kind::Unspecified,
                        );
                    elements.extend(tree.into_iter().map(wrap_layer));
                }
                return elements;
            }
            let fullscreen = desktop.fullscreen_window(output);
            let front = if fullscreen.is_some() {
                LayerPass::Overlay
            } else {
                LayerPass::Above
            };
            elements.extend(
                desktop
                    .layers
                    .render_elements(renderer, output, origin, front)
                    .into_iter()
                    .map(wrap_layer),
            );
            if let Some(window) = fullscreen {
                elements.extend(
                    desktop
                        .fullscreen_elements(renderer, output, window, origin)
                        .into_iter()
                        .map(wrap_layer),
                );
            } else {
                elements.extend(
                    desktop
                        .scene(renderer, output)
                        .into_iter()
                        .map(NativeRenderElements::Space),
                );
                elements.extend(
                    desktop
                        .layers
                        .render_elements(renderer, output, origin, LayerPass::Below)
                        .into_iter()
                        .map(wrap_layer),
                );
            }
        }
        elements
    }

    fn render_surface(
        &mut self,
        node: DrmNode,
        crtc_handle: crtc::Handle,
        handle: &LoopHandle<'_, NativeState>,
    ) -> Result<(), Box<dyn Error>> {
        if self.paused {
            return Ok(());
        }
        self.desktop.space.refresh();
        self.desktop.popups.cleanup();

        let (render_node, output) = {
            let Some(backend) = self.backends.get_mut(&node) else {
                return Ok(());
            };
            if !backend.drm_output_manager.device().is_active() {
                return Ok(());
            }
            let Some(surface) = backend.surfaces.get_mut(&crtc_handle) else {
                return Ok(());
            };
            if surface.pending_frame
                || (surface.retry_token.is_some()
                    && surface.last_lock_frame == self.desktop.session_lock.frame())
            {
                surface.needs_redraw = true;
                return Ok(());
            }
            (backend.render_node, surface.output.clone())
        };

        let mut gpu = self.gpu_manager.borrow_mut();
        let mut renderer = if self.primary_node == render_node {
            gpu.single_renderer(&render_node)?
        } else {
            gpu.renderer(&self.primary_node, &render_node, Fourcc::Argb8888)?
        };
        let elements = Self::collect_output_elements(
            &self.desktop,
            &output,
            &self.cursor_buffer,
            &mut renderer,
        );

        let backend = self.backends.get_mut(&node).expect("backend exists");
        let surface = backend
            .surfaces
            .get_mut(&crtc_handle)
            .expect("surface exists");

        let clear_color = if self.desktop.session_lock.active()
            || self.desktop.fullscreen_window(&output).is_some()
        {
            [0.0, 0.0, 0.0, 1.0]
        } else {
            self.desktop.config.layout.root_color.to_premultiplied()
        };
        if surface.last_lock_frame != self.desktop.session_lock.frame() {
            surface.drm_output.reset_buffers();
            surface.last_lock_frame = self.desktop.session_lock.frame();
        }
        let frame_res = surface.drm_output.render_frame(
            &mut renderer,
            &elements,
            Color32F::from(clear_color),
            FrameFlags::DEFAULT,
        );
        let mut send_frames_now = false;
        match frame_res {
            Ok(rendered) => {
                if !rendered.is_empty {
                    if rendered.needs_sync()
                        && let PrimaryPlaneElement::Swapchain(elem) = rendered.primary_element
                    {
                        let _ = elem.sync.wait();
                    }
                    match surface
                        .drm_output
                        .queue_frame(self.desktop.session_lock.frame())
                    {
                        Ok(()) => {
                            surface.frame_failures = 0;
                            surface.pending_frame = true;
                            surface.needs_redraw = false;
                        }
                        Err(FrameError::EmptyFrame) => {
                            surface.needs_redraw = false;
                            Self::schedule_retry(surface, node, crtc_handle, handle);
                        }
                        Err(FrameError::DrmError(DrmError::DeviceInactive)) => {
                            surface.pending_frame = false;
                        }
                        Err(err) => {
                            Self::schedule_retry(surface, node, crtc_handle, handle);
                            warn!("queue_frame failed on {node} {:?}: {err}", crtc_handle);
                        }
                    }
                } else {
                    surface.needs_redraw = false;
                    surface.frame_failures = 0;
                    send_frames_now = !surface.pending_frame;
                }
            }
            Err(err) => {
                Self::schedule_retry(surface, node, crtc_handle, handle);
                warn!("render_frame failed on {node} {:?}: {err}", crtc_handle);
            }
        }

        if send_frames_now {
            self.send_frame_callbacks(&output);
        }
        Ok(())
    }

    fn render_all(&mut self, handle: &LoopHandle<'_, NativeState>) {
        let targets: Vec<(DrmNode, crtc::Handle)> = self
            .backends
            .iter()
            .flat_map(|(&node, backend)| backend.surfaces.keys().map(move |&crtc| (node, crtc)))
            .collect();
        for (node, crtc_handle) in targets {
            if let Err(err) = self.render_surface(node, crtc_handle, handle) {
                warn!("render_surface failed on {node} {crtc_handle:?}: {err}");
            }
        }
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
    let mut event_loop: EventLoop<NativeState> = EventLoop::try_new()?;
    let handle = event_loop.handle();
    let mut display = Display::<Desktop>::new()?;
    let desktop = Desktop::new_with_config(display.handle(), config)?;

    let (session, session_notifier) = LibSeatSession::new().map_err(|err| {
        io::Error::other(format!(
            "failed to open libseat session ({err}); pass --nested inside a running Wayland/X11 session"
        ))
    })?;
    let seat_name = session.seat();
    info!("opened libseat session on seat '{seat_name}'");

    let primary_path = primary_gpu(&seat_name)?
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no primary GPU found for seat"))?;
    let primary_node = resolve_render_node(DrmNode::from_path(&primary_path)?);
    let gpu_manager = Rc::new(RefCell::new(GpuManager::new(BackendApi::default())?));

    let libinput = Libinput::new_with_udev(LibinputSessionInterface::from(session.clone()));
    handle.insert_source(session_notifier, |event, _, state| {
        state.session_events.push(event);
    })?;

    let signals = Signals::new(&[Signal::SIGINT, Signal::SIGTERM])?;
    handle.insert_source(signals, |_, _, state| {
        state.running = false;
    })?;

    let mut state = NativeState {
        devices: Vec::new(),
        desktop,
        backends: HashMap::new(),
        gpu_manager,
        libinput,
        input_retry: DeviceRetry::default(),
        session,
        primary_node,
        dmabuf_initialized: false,
        cursor_buffer: default_cursor_buffer(),
        paused: false,
        running: true,
        clock: Instant::now(),
        clients: Vec::new(),
        wayland: false,
        drm_events: Vec::new(),
        udev_events: Vec::new(),
        session_events: Vec::new(),
        input_events: Vec::new(),
        scheduled_redraws: Vec::new(),
        ipc_events: ipc::Events::default(),
    };

    // Seat activation can follow several event-loop wakeups during login.
    // Register only the notifier and termination signals until devices may open.
    if !state.session.is_active() {
        info!("waiting for libseat activation on {seat_name}");
        let active = wait_for_initial_seat(&seat_name, Duration::from_secs(5), |remaining| {
            event_loop.dispatch(Some(remaining), &mut state)?;
            // No devices exist to pause or resume yet. The notifier records the
            // final state even if enable and disable arrived in the same batch.
            state.session_events.clear();
            Ok((state.running, state.session.is_active()))
        })?;
        if !active {
            return Ok(());
        }
    }

    let udev = UdevBackend::new(&seat_name)?;
    let initial_devices: Vec<_> = udev
        .device_list()
        .map(|(dev, path)| (dev, path.to_path_buf()))
        .collect();

    state
        .libinput
        .udev_assign_seat(&seat_name)
        .map_err(|()| io::Error::other(format!("failed assigning libinput seat '{seat_name}'")))?;
    let input_backend = LibinputInputBackend::new(state.libinput.clone());

    let socket = ListeningSocketSource::new_auto()?;
    let socket_name = socket.socket_name().to_owned();
    handle.insert_source(socket, |stream, _, state| state.clients.push(stream))?;

    let display_fd = display.as_fd().try_clone_to_owned()?;
    handle.insert_source(
        Generic::new(display_fd, Interest::READ, PollMode::Level),
        |_, _, state| {
            state.wayland = true;
            Ok(PostAction::Continue)
        },
    )?;

    let mut ipc = ipc::Server::bind(&handle)?;
    // Track hotplug even while paused. Discarding queued key events on VT
    // handoff must not discard the corresponding device removal.
    let mut applied_pointer = state.desktop.config.pointer;
    handle.insert_source(input_backend, move |event, _, state| {
        let devices = &mut state.devices;
        match &event {
            InputEvent::DeviceAdded { device } if !devices.contains(device) => {
                let mut added = device.clone();
                super::devices::configure(&mut added, state.desktop.config.pointer);
                devices.push(added);
                state.desktop.input_devices = super::devices::snapshot(devices);
            }
            InputEvent::DeviceRemoved { device } => {
                devices.retain(|known| known != device);
                state.desktop.input_devices = super::devices::snapshot(devices);
            }
            _ => {}
        }
        if !state.paused {
            state.input_events.push(event);
        }
    })?;
    let mut failures = Vec::new();
    for (device_id, path) in initial_devices {
        if let Err(err) = state.device_added(device_id, &path, &handle) {
            let failure = format!("{}: {err}", path.display());
            warn!("DRM initialization on {failure}");
            failures.push(failure);
        }
    }
    if state.backends.is_empty() {
        return Err(startup_gpu_error(&seat_name, &failures).into());
    }
    if state.backends.values().all(|gpu| gpu.surfaces.is_empty()) {
        warn!("DRM initialized on {seat_name} without a usable output; waiting for hotplug");
    }
    handle.insert_source(udev, |event, _, state| {
        state.udev_events.push(event);
    })?;

    let mut x11 = crate::x11::Runtime::start(&state.desktop, &handle);
    state.desktop.set_session_env(
        crate::backend::BackendKind::Native,
        socket_name.clone(),
        ipc.path().to_path_buf(),
        x11.display().map(OsString::from),
    );
    state.desktop.run_startup_commands();
    backend::notify_readiness_fd(readiness_fd);
    backend::spawn_client(
        command,
        &socket_name,
        ipc.path(),
        x11.display(),
        &state.desktop.spawn_environment(),
    )?;
    println!("WAYLAND_DISPLAY={}", socket_name.to_string_lossy());
    println!("MANGO_INSTANCE_SIGNATURE={}", ipc.path().display());
    if let Some(display) = x11.display() {
        println!("DISPLAY={}", display.to_string_lossy());
    }
    io::stdout().flush()?;

    state.render_all(&handle);

    while state.running && !state.desktop.should_quit() {
        let idle_timeout = state.desktop.poll_idle(Instant::now());
        display.flush_clients()?;
        let repeat_timeout = (!state.paused)
            .then(|| state.desktop.next_shortcut_repeat_timeout(Instant::now()))
            .flatten();
        let dispatch_timeout = Some(repeat_timeout.map_or(Duration::from_millis(16), |d| {
            d.min(Duration::from_millis(16))
        }));
        event_loop.dispatch(
            dispatch_timeout.into_iter().chain(idle_timeout).min(),
            &mut state,
        )?;

        let mut redraw_all = x11.dispatch(&mut state.desktop);
        let session_events = std::mem::take(&mut state.session_events);
        for event in session_events {
            let activated = matches!(event, SessionEvent::ActivateSession);
            state.handle_session_event(event, &handle);
            if activated {
                redraw_all = true;
            }
        }
        if !state.paused && state.input_retry.take_due(Instant::now()) {
            state.resume_input();
        }
        redraw_all |= state.retry_drm_devices(Instant::now(), &handle);

        let udev_events = std::mem::take(&mut state.udev_events);
        if !udev_events.is_empty() {
            for event in udev_events {
                state.handle_udev_event(event, &handle);
            }
            redraw_all = true;
        }

        for client in state.clients.drain(..) {
            let client_state = Arc::new(ClientState::for_connection(&client));
            let _ = display.handle().insert_client(client, client_state);
        }

        if std::mem::take(&mut state.wayland) {
            display.dispatch_clients(&mut state.desktop)?;
            redraw_all = true;
        }

        if !state.paused && !state.desktop.session_lock.active() && !state.input_events.is_empty() {
            ipc.publish_device_events(
                state
                    .input_events
                    .iter()
                    .filter_map(super::devices::event_info),
                &handle,
            );
        }
        let (input_redraw, pending_vts) = process_native_input_and_repeats(
            &mut state.desktop,
            state.paused,
            &mut state.input_events,
            Instant::now(),
        );
        redraw_all |= input_redraw;
        for vt in pending_vts {
            if let Err(err) = state.session.change_vt(vt) {
                warn!("failed switching to VT {vt}: {err}");
            }
        }

        let mut ipc_events = std::mem::take(&mut state.ipc_events);
        if ipc.process(&mut ipc_events, &mut state.desktop, &handle) {
            redraw_all = true;
        }
        if !state.paused && applied_pointer != state.desktop.config.pointer {
            applied_pointer = state.desktop.config.pointer;
            for device in &mut state.devices {
                super::devices::configure(device, applied_pointer);
            }
        }
        ipc.publish(&state.desktop, &handle);

        let drm_events = std::mem::take(&mut state.drm_events);
        for (node, event) in drm_events {
            state.handle_drm_event(node, event, &handle);
        }

        let retries = std::mem::take(&mut state.scheduled_redraws);
        for (node, crtc_handle) in retries {
            if let Some(surface) = state
                .backends
                .get_mut(&node)
                .and_then(|b| b.surfaces.get_mut(&crtc_handle))
            {
                surface.retry_token = None;
            }
            if !redraw_all && let Err(err) = state.render_surface(node, crtc_handle, &handle) {
                warn!("retry render failed on {node} {crtc_handle:?}: {err}");
            }
        }

        if redraw_all {
            state.desktop.sync_taskbars();
            state.render_all(&handle);
        }
    }

    info!("shutting down native DRM/libinput session cleanly");
    state.libinput.suspend();
    state.backends.clear();

    Ok(())
}

fn pause_native_session<I: InputBackend>(
    desktop: &mut Desktop,
    paused: &mut bool,
    input_events: &mut Vec<InputEvent<I>>,
    time: u32,
) {
    *paused = true;
    input_events.clear();
    desktop.release_host_input(time);
}

fn process_native_input_and_repeats<I: InputBackend>(
    desktop: &mut Desktop,
    paused: bool,
    input_events: &mut Vec<InputEvent<I>>,
    now: Instant,
) -> (bool, Vec<i32>)
where
    I::Device: std::fmt::Debug,
{
    let queued = std::mem::take(input_events);
    if paused {
        return (false, Vec::new());
    }
    let mut redraw = false;
    let mut pending_vts = Vec::new();
    if !queued.is_empty() {
        for event in queued {
            match &event {
                InputEvent::DeviceAdded { device } => {
                    debug!("libinput device added: {:?}", device);
                }
                InputEvent::DeviceRemoved { device } => {
                    debug!("libinput device removed: {:?}", device);
                }
                _ => {}
            }
            desktop.input(event);
            if let Some(vt) = desktop.take_pending_vt() {
                pending_vts.push(vt);
            }
        }
        redraw = true;
    }
    if desktop.process_shortcut_repeats(now) {
        redraw = true;
        if let Some(vt) = desktop.take_pending_vt() {
            pending_vts.push(vt);
        }
    }
    (redraw, pending_vts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_retry_preserves_deadline_and_stops_after_five_attempts() {
        let mut retry = DeviceRetry::default();
        let mut now = Instant::now();
        assert!(!retry.take_due(now));
        for millis in [100, 200, 400, 800, 1600] {
            retry.incomplete(now);
            now += Duration::from_millis(millis);
            assert!(!retry.take_due(now - Duration::from_millis(1)));
            assert!(retry.take_due(now));
            assert!(!retry.take_due(now));
        }
        retry.incomplete(now);
        assert!(!retry.take_due(now + Duration::from_secs(60)));
    }

    #[test]
    fn frame_failure_backoff_is_bounded_even_after_counter_saturation() {
        let period = Duration::from_millis(16);
        assert_eq!(frame_retry_delay(period, 0), period);
        assert_eq!(frame_retry_delay(period, 2), period * 4);
        assert_eq!(frame_retry_delay(period, u8::MAX), Duration::from_secs(1));
        assert_eq!(
            frame_retry_delay(Duration::ZERO, 0),
            Duration::from_millis(1)
        );
    }

    #[test]
    fn seat_startup_ignores_unrelated_wakeups_and_honors_shutdown() {
        let mut wakeups = 0;
        assert!(
            wait_for_initial_seat("seat0", Duration::from_secs(5), |remaining| {
                assert!(remaining <= Duration::from_secs(5));
                wakeups += 1;
                Ok((true, wakeups == 3))
            })
            .unwrap()
        );
        assert_eq!(wakeups, 3);
        assert!(
            !wait_for_initial_seat("seat0", Duration::from_secs(5), |_| Ok((false, true))).unwrap()
        );
    }

    #[test]
    fn seat_timeout_and_dispatch_errors_prevent_device_open() {
        let error = wait_for_initial_seat("seat1", Duration::ZERO, |_| unreachable!()).unwrap_err();
        assert!(error.to_string().contains("seat1"));
        assert_eq!(
            error.downcast_ref::<io::Error>().unwrap().kind(),
            io::ErrorKind::TimedOut
        );
        let error = wait_for_initial_seat("seat0", Duration::from_secs(5), |_| {
            Err(io::Error::other("seat lost").into())
        })
        .unwrap_err();
        assert_eq!(error.to_string(), "seat lost");
    }

    #[test]
    fn gpu_startup_reports_each_failed_stage_separately_from_empty_seat() {
        assert_eq!(
            startup_gpu_error("seat1", &[]).kind(),
            io::ErrorKind::NotFound
        );
        let failures = [
            "card0: libseat open denied".into(),
            "card1: EGL renderer initialization failed".into(),
        ];
        let err = startup_gpu_error("seat0", &failures);
        assert_ne!(err.kind(), io::ErrorKind::NotFound);
        for detail in failures {
            assert!(err.to_string().contains(&detail));
        }
    }

    fn crtc(raw: u32) -> crtc::Handle {
        crtc::Handle::from(std::num::NonZeroU32::new(raw).unwrap())
    }

    #[test]
    fn connector_name_formats_drm_outputs() {
        assert_eq!(connector_name(connector::Interface::DisplayPort, 1), "DP-1");
        assert_eq!(connector_name(connector::Interface::HDMIA, 2), "HDMI-A-2");
        assert_eq!(
            connector_name(connector::Interface::EmbeddedDisplayPort, 1),
            "eDP-1"
        );
    }

    #[test]
    fn transient_connector_probe_failure_preserves_the_mapped_output() {
        use connector::State;

        assert!(!connector_is_disconnected(true, None));
        assert!(!connector_is_disconnected(true, Some(State::Unknown)));
        assert!(!connector_is_disconnected(true, Some(State::Connected)));
        assert!(connector_is_disconnected(true, Some(State::Disconnected)));
        assert!(connector_is_disconnected(false, None));
    }

    #[test]
    fn prefers_preferred_flag_or_highest_resolution_and_refresh() {
        let modes = [
            ModeCandidate {
                width: 1280,
                height: 720,
                vrefresh: 60,
                preferred: false,
            },
            ModeCandidate {
                width: 1920,
                height: 1080,
                vrefresh: 144,
                preferred: false,
            },
            ModeCandidate {
                width: 2560,
                height: 1440,
                vrefresh: 60,
                preferred: true,
            },
            ModeCandidate {
                width: 2560,
                height: 1440,
                vrefresh: 165,
                preferred: false,
            },
        ];
        assert_eq!(select_preferred_mode_index(&modes), Some(2));

        let no_preferred = [
            ModeCandidate {
                width: 1920,
                height: 1080,
                vrefresh: 60,
                preferred: false,
            },
            ModeCandidate {
                width: 2560,
                height: 1440,
                vrefresh: 60,
                preferred: false,
            },
            ModeCandidate {
                width: 2560,
                height: 1440,
                vrefresh: 165,
                preferred: false,
            },
        ];
        assert_eq!(select_preferred_mode_index(&no_preferred), Some(2));
        assert_eq!(select_preferred_mode_index(&[]), None);
    }

    #[test]
    fn crtc_picker_preserves_unused_current_and_avoids_collisions() {
        let c1 = crtc(10);
        let c2 = crtc(20);
        let used = HashSet::from([c1]);

        assert_eq!(pick_crtc(&[c1, c2], Some(c2), &used), Some(c2));
        assert_eq!(pick_crtc(&[c1, c2], Some(c1), &used), Some(c2));
        assert_eq!(pick_crtc(&[c1], Some(c1), &used), None);
    }

    #[test]
    fn multi_output_origin_tiles_horizontally() {
        assert_eq!(next_output_origin(&[]), Point::from((0, 0)));
        assert_eq!(
            next_output_origin(&[
                Rectangle::new((0, 0).into(), (1920, 1080).into()),
                Rectangle::new((1920, 0).into(), (2560, 1440).into()),
            ]),
            Point::from((4480, 0))
        );
    }

    #[test]
    fn frame_duration_matches_refresh_rate_and_guards_zero() {
        let hz_60 = Mode {
            size: (1920, 1080).into(),
            refresh: 60_000,
        };
        assert_eq!(mode_frame_duration(hz_60), Duration::from_nanos(16_666_666));

        let invalid = Mode {
            size: (800, 600).into(),
            refresh: 0,
        };
        assert_eq!(mode_frame_duration(invalid), Duration::from_secs(1));
    }

    #[test]
    fn default_cursor_pixels_fill_64x64_plane_with_arrow_origin() {
        let mut pixels = vec![0u8; (CURSOR_SIZE * CURSOR_SIZE * 4) as usize];
        render_cursor_pixels(&mut pixels);

        assert_eq!(&pixels[0..4], &[20, 20, 20, 255]);
        let inner = ((4 * CURSOR_SIZE + 2) * 4) as usize;
        assert_eq!(&pixels[inner..inner + 4], &[255, 255, 255, 255]);
        let padding = ((CURSOR_SIZE - 1) * CURSOR_SIZE * 4) as usize;
        assert_eq!(&pixels[padding..padding + 4], &[0, 0, 0, 0]);
    }

    #[test]
    fn queued_input_cannot_restart_shortcut_repeat_after_drm_session_pause() {
        use std::{fs, path::PathBuf};

        use smithay::{
            backend::input::{
                Device, DeviceCapability, Event as InputEventTrait, KeyState, KeyboardKeyEvent,
                Keycode, UnusedEvent,
            },
            output::{Output, PhysicalProperties, Subpixel},
            reexports::wayland_server::Display,
        };

        use crate::tags::TagSet;

        #[derive(Clone, Debug, PartialEq, Eq, Hash)]
        struct TestDevice;

        impl Device for TestDevice {
            fn id(&self) -> String {
                "test-kbd".to_owned()
            }

            fn name(&self) -> String {
                "Test Keyboard".to_owned()
            }

            fn has_capability(&self, capability: DeviceCapability) -> bool {
                capability == DeviceCapability::Keyboard
            }

            fn usb_id(&self) -> Option<(u32, u32)> {
                None
            }

            fn syspath(&self) -> Option<PathBuf> {
                None
            }
        }

        #[derive(Debug)]
        struct TestKeyEvent {
            code: Keycode,
            state: KeyState,
            time_usec: u64,
        }

        struct TestInputBackend;

        impl InputBackend for TestInputBackend {
            type Device = TestDevice;
            type KeyboardKeyEvent = TestKeyEvent;
            type PointerAxisEvent = UnusedEvent;
            type PointerButtonEvent = UnusedEvent;
            type PointerMotionEvent = UnusedEvent;
            type PointerMotionAbsoluteEvent = UnusedEvent;
            type GestureSwipeBeginEvent = UnusedEvent;
            type GestureSwipeUpdateEvent = UnusedEvent;
            type GestureSwipeEndEvent = UnusedEvent;
            type GesturePinchBeginEvent = UnusedEvent;
            type GesturePinchUpdateEvent = UnusedEvent;
            type GesturePinchEndEvent = UnusedEvent;
            type GestureHoldBeginEvent = UnusedEvent;
            type GestureHoldEndEvent = UnusedEvent;
            type TouchDownEvent = UnusedEvent;
            type TouchUpEvent = UnusedEvent;
            type TouchMotionEvent = UnusedEvent;
            type TouchCancelEvent = UnusedEvent;
            type TouchFrameEvent = UnusedEvent;
            type TabletToolAxisEvent = UnusedEvent;
            type TabletToolProximityEvent = UnusedEvent;
            type TabletToolTipEvent = UnusedEvent;
            type TabletToolButtonEvent = UnusedEvent;
            type SwitchToggleEvent = UnusedEvent;
            type SpecialEvent = UnusedEvent;
        }

        impl InputEventTrait<TestInputBackend> for TestKeyEvent {
            fn time(&self) -> u64 {
                self.time_usec
            }

            fn device(&self) -> TestDevice {
                TestDevice
            }
        }

        impl KeyboardKeyEvent<TestInputBackend> for TestKeyEvent {
            fn key_code(&self) -> Keycode {
                self.code
            }

            fn state(&self) -> KeyState {
                self.state
            }

            fn count(&self) -> u32 {
                1
            }
        }

        const KC_LALT: Keycode = Keycode::new(64);
        const KC_J: Keycode = Keycode::new(44);
        const KC_K: Keycode = Keycode::new(45);

        let dir = tempfile::tempdir().unwrap();
        let cfg_path = dir.path().join("native-pause.conf");
        fs::write(
            &cfg_path,
            "repeat_rate=40\nrepeat_delay=150\nbind=ALT,j,switch_layout\nbind=ALT,k,view,2\n",
        )
        .unwrap();
        let cfg = crate::config::MangoConfig::load_for_check(Some(&cfg_path)).unwrap();
        let display = Display::<Desktop>::new().unwrap();
        let mut desktop = Desktop::new_with_config(display.handle(), cfg).unwrap();
        let output = Output::new(
            "DP-1".into(),
            PhysicalProperties {
                size: (0, 0).into(),
                subpixel: Subpixel::Unknown,
                make: "Mango".into(),
                model: "Test".into(),
            },
        );
        output.create_global::<Desktop>(&desktop.display);
        desktop.space.map_output(&output, (0, 0));
        desktop.apply_tag_rules_for_output(&output);
        let initial_layout = desktop.layout_for("DP-1", 0);

        let t0 = Instant::now();
        let mut paused = false;
        let mut queued: Vec<InputEvent<TestInputBackend>> = vec![
            InputEvent::Keyboard {
                event: TestKeyEvent {
                    code: KC_LALT,
                    state: KeyState::Pressed,
                    time_usec: 10_000,
                },
            },
            InputEvent::Keyboard {
                event: TestKeyEvent {
                    code: KC_J,
                    state: KeyState::Pressed,
                    time_usec: 20_000,
                },
            },
        ];

        // While active, Alt+j fires once and arms shortcut repeat.
        let (redraw, _) = process_native_input_and_repeats(&mut desktop, paused, &mut queued, t0);
        assert!(redraw);
        let layout_after_press = desktop.layout_for("DP-1", 0);
        assert_ne!(layout_after_press, initial_layout);
        assert!(desktop.next_shortcut_repeat_timeout(t0).is_some());

        // DRM session pause arrives while queued key events are still waiting in the batch.
        queued.push(InputEvent::Keyboard {
            event: TestKeyEvent {
                code: KC_K,
                state: KeyState::Pressed,
                time_usec: 30_000,
            },
        });
        pause_native_session(&mut desktop, &mut paused, &mut queued, 35);
        assert!(paused);
        assert!(queued.is_empty());
        assert_eq!(desktop.next_shortcut_repeat_timeout(t0), None);
        assert_eq!(desktop.view_for("DP-1"), TagSet::single(0));

        // Even if late libinput events were queued while paused, draining must drop them and
        // never restart repeat or fire the binding.
        queued.push(InputEvent::Keyboard {
            event: TestKeyEvent {
                code: KC_LALT,
                state: KeyState::Pressed,
                time_usec: 40_000,
            },
        });
        queued.push(InputEvent::Keyboard {
            event: TestKeyEvent {
                code: KC_K,
                state: KeyState::Pressed,
                time_usec: 50_000,
            },
        });
        let (paused_redraw, _) = process_native_input_and_repeats(
            &mut desktop,
            paused,
            &mut queued,
            t0 + Duration::from_millis(200),
        );
        assert!(!paused_redraw);
        assert!(queued.is_empty());
        assert_eq!(desktop.layout_for("DP-1", 0), layout_after_press);
        assert_eq!(desktop.view_for("DP-1"), TagSet::single(0));
        assert_eq!(
            desktop.next_shortcut_repeat_timeout(t0 + Duration::from_millis(200)),
            None
        );

        // Resuming the session without new physical presses must stay idle (no stale replay).
        paused = false;
        let (resume_redraw, _) = process_native_input_and_repeats(
            &mut desktop,
            paused,
            &mut queued,
            t0 + Duration::from_millis(300),
        );
        assert!(!resume_redraw);
        assert_eq!(desktop.layout_for("DP-1", 0), layout_after_press);
        assert_eq!(desktop.view_for("DP-1"), TagSet::single(0));
        assert_eq!(
            desktop.next_shortcut_repeat_timeout(t0 + Duration::from_millis(300)),
            None
        );

        // Fresh input after resume works normally again.
        queued.push(InputEvent::Keyboard {
            event: TestKeyEvent {
                code: KC_LALT,
                state: KeyState::Pressed,
                time_usec: 310_000,
            },
        });
        queued.push(InputEvent::Keyboard {
            event: TestKeyEvent {
                code: KC_K,
                state: KeyState::Pressed,
                time_usec: 320_000,
            },
        });
        let (fresh_redraw, _) = process_native_input_and_repeats(
            &mut desktop,
            paused,
            &mut queued,
            t0 + Duration::from_millis(320),
        );
        assert!(fresh_redraw);
        assert_eq!(desktop.view_for("DP-1"), TagSet::single(1));
    }
}
