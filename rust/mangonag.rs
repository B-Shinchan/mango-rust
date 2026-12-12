#![forbid(unsafe_code)]

use std::{
    env,
    error::Error,
    io,
    process::{Child, Command, ExitCode},
    time::Instant,
};

use cairo::{Context, Format, ImageSurface};
use pango::{EllipsizeMode, FontDescription, Layout, WrapMode};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_compositor, delegate_layer, delegate_output, delegate_pointer, delegate_registry,
    delegate_seat, delegate_shm,
    output::{OutputHandler, OutputState},
    reexports::{calloop::EventLoop, calloop_wayland_source::WaylandSource},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        Capability, SeatHandler, SeatState,
        pointer::{PointerEvent, PointerEventKind, PointerHandler},
    },
    shell::{
        WaylandSurface,
        wlr_layer::{LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure},
    },
    shm::{Shm, ShmHandler, slot::SlotPool},
};
use wayland_client::{
    Connection, Proxy, QueueHandle,
    globals::registry_queue_init,
    protocol::{wl_output, wl_pointer, wl_seat, wl_shm, wl_surface},
};

#[path = "mangonag/options.rs"]
mod options;
#[path = "mangonag/style.rs"]
mod style;
use options::{Button, HELP, Options};
use style::StyledText;

const PAD: i32 = 8;
const BORDER: i32 = 3;
const BUTTON_GAP: i32 = 20;
const BUTTON_PAD: i32 = 6;
const PRIMARY_BUTTON: u32 = 0x110;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("mangonag: {err}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let args = env::args_os()
        .skip(1)
        .map(|arg| arg.into_string().map_err(|_| "arguments must be UTF-8"))
        .collect::<Result<Vec<_>, _>>()?;
    let Some(mut options) = Options::parse(args)? else {
        println!("{HELP}");
        return Ok(());
    };
    let conn = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init(&conn)?;
    let handle = queue.handle();
    let compositor = CompositorState::bind(&globals, &handle)?;
    let layer_shell = LayerShell::bind(&globals, &handle)?;
    let shm = Shm::bind(&globals, &handle)?;
    let pool = SlotPool::new(4096, &shm)?;
    let message = StyledText::new(&std::mem::take(&mut options.text));
    let mut nag = Nag {
        registry: RegistryState::new(&globals),
        outputs: OutputState::new(&globals, &handle),
        seats: SeatState::new(&globals, &handle),
        shm,
        pool,
        pointers: Vec::new(),
        children: Vec::new(),
        layer: None,
        options,
        message,
        hits: Vec::new(),
        width: 0,
        height: 0,
        scale: 1,
        redraw: false,
        closed: false,
    };
    queue.roundtrip(&mut nag)?;
    let named_output = nag.options.output.as_ref().and_then(|name| {
        nag.outputs.outputs().find(|output| {
            nag.outputs.info(output).and_then(|info| info.name).as_ref() == Some(name)
        })
    });
    nag.scale = if let Some(output) = &named_output {
        nag.outputs.info(output).map_or(1, |info| info.scale_factor)
    } else {
        nag.outputs
            .outputs()
            .filter_map(|output| nag.outputs.info(&output))
            .map(|info| info.scale_factor)
            .max()
            .unwrap_or(1)
    }
    .max(1);

    let surface = compositor.create_surface(&handle);
    let layer = layer_shell.create_layer_surface(
        &handle,
        surface,
        nag.options.layer,
        Some("mangonag"),
        named_output.as_ref(),
    );
    layer.set_anchor(nag.options.anchor);
    let probe = ImageSurface::create(Format::ARgb32, 1, 1)?;
    let context = Context::new(&probe)?;
    let font = FontDescription::from_string(&nag.options.font);
    nag.height = (nag.message_layout(&context, &font).pixel_size().1 + PAD * 2)
        .max(text_layout(&context, &font, "X").pixel_size().1 + (BUTTON_PAD + BORDER) * 2);
    layer.set_size(0, nag.height as u32);
    layer.set_exclusive_zone(nag.height);
    layer.commit();
    nag.layer = Some(layer);
    let deadline = nag
        .options
        .timeout
        .map(|timeout| {
            Instant::now()
                .checked_add(timeout)
                .ok_or("timeout is too large")
        })
        .transpose()?;

    let mut events: EventLoop<Nag> = EventLoop::try_new()?;
    WaylandSource::new(conn, queue).insert(events.handle())?;
    while !nag.closed {
        let wait = deadline.map(|time| time.saturating_duration_since(Instant::now()));
        if wait.is_some_and(|duration| duration.is_zero()) {
            break;
        }
        events.dispatch(wait, &mut nag)?;
        if !nag.closed && std::mem::take(&mut nag.redraw) {
            nag.draw()?;
        }
        nag.children
            .retain_mut(|child| matches!(child.try_wait(), Ok(None)));
    }
    Ok(())
}

struct Hit {
    button: usize,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

impl Hit {
    fn contains(&self, (x, y): (f64, f64)) -> bool {
        (f64::from(self.x)..f64::from(self.x + self.width)).contains(&x)
            && (f64::from(self.y)..f64::from(self.y + self.height)).contains(&y)
    }
}

struct Nag {
    registry: RegistryState,
    outputs: OutputState,
    seats: SeatState,
    shm: Shm,
    pool: SlotPool,
    pointers: Vec<(wl_seat::WlSeat, wl_pointer::WlPointer)>,
    children: Vec<Child>,
    layer: Option<LayerSurface>,
    options: Options,
    message: StyledText,
    hits: Vec<Hit>,
    width: i32,
    height: i32,
    scale: i32,
    redraw: bool,
    closed: bool,
}

impl Nag {
    fn message_layout(&self, context: &Context, font: &FontDescription) -> Layout {
        let layout = text_layout(context, font, &self.message.text);
        layout.set_attributes(Some(&self.message.attributes));
        layout
    }

    fn draw(&mut self) -> Result<(), Box<dyn Error>> {
        let Some(layer) = &self.layer else {
            return Ok(());
        };
        if self.width <= 0 {
            return Ok(());
        }
        let width = self.width;
        let font = FontDescription::from_string(&self.options.font);
        let probe = ImageSurface::create(Format::ARgb32, 1, 1)?;
        let measure = Context::new(&probe)?;
        let buttons: Vec<_> = self
            .options
            .buttons
            .iter()
            .map(|button| {
                let layout = text_layout(&measure, &font, &button.text);
                let (width, height) = layout.pixel_size();
                (layout, width + BUTTON_PAD * 2, height + BUTTON_PAD * 2)
            })
            .collect();
        let buttons_width = buttons.iter().fold(0i32, |width, (_, w, _)| {
            width.saturating_add(*w).saturating_add(BUTTON_GAP)
        });
        let message = self.message_layout(&measure, &font);
        let text_width = (width - PAD * 2).saturating_sub(buttons_width).max(1);
        message.set_width(text_width.saturating_mul(pango::SCALE));
        message.set_wrap(WrapMode::WordChar);
        message.set_ellipsize(EllipsizeMode::End);
        message.set_height(-4);
        let content_height = message
            .pixel_size()
            .1
            .max(buttons.iter().map(|(_, _, h)| *h).max().unwrap_or(0));
        let height = content_height + PAD * 2 + BORDER;
        let pixel_width = width
            .checked_mul(self.scale)
            .ok_or("notification width overflow")?;
        let pixel_height = height
            .checked_mul(self.scale)
            .ok_or("notification height overflow")?;
        let mut canvas = ImageSurface::create(Format::ARgb32, pixel_width, pixel_height)?;
        let [background, foreground, button_bg, border_color, edge_color] = self.options.palette;
        self.hits.clear();
        {
            let context = Context::new(&canvas)?;
            context.scale(f64::from(self.scale), f64::from(self.scale));
            set_color(&context, background);
            context.paint()?;
            let edge = if self
                .options
                .anchor
                .contains(smithay_client_toolkit::shell::wlr_layer::Anchor::TOP)
            {
                height - BORDER
            } else {
                0
            };
            fill(&context, edge_color, 0, edge, width, BORDER)?;
            let top = if edge == 0 { PAD + BORDER } else { PAD };
            set_color(&context, foreground);
            context.move_to(f64::from(PAD), f64::from(top));
            pangocairo::functions::show_layout(&context, &message);
            let mut right = width - PAD;
            for (index, (label, w, h)) in buttons.iter().enumerate().rev() {
                let x = right.saturating_sub(*w);
                let y = top + (content_height - h) / 2;
                fill(&context, border_color, x, y, *w, *h)?;
                fill(
                    &context,
                    button_bg,
                    x + BORDER,
                    y + BORDER,
                    w - BORDER * 2,
                    h - BORDER * 2,
                )?;
                set_color(&context, foreground);
                context.move_to(f64::from(x + BUTTON_PAD), f64::from(y + BUTTON_PAD));
                pangocairo::functions::show_layout(&context, label);
                self.hits.push(Hit {
                    button: index,
                    x,
                    y,
                    width: *w,
                    height: *h,
                });
                right = x.saturating_sub(BUTTON_GAP);
            }
        }
        let stride = canvas.stride();
        let (buffer, bytes) =
            self.pool
                .create_buffer(pixel_width, pixel_height, stride, wl_shm::Format::Argb8888)?;
        copy_panel_pixels(bytes, &canvas.data()?)?;
        if self.height != height {
            self.height = height;
            layer.set_size(0, height as u32);
            layer.set_exclusive_zone(height);
        }
        if layer.wl_surface().version() >= 3 {
            layer.wl_surface().set_buffer_scale(self.scale);
        }
        layer.wl_surface().damage(0, 0, width, height);
        buffer.attach_to(layer.wl_surface())?;
        layer.commit();
        Ok(())
    }
}

fn copy_panel_pixels(slot: &mut [u8], pixels: &[u8]) -> io::Result<()> {
    // SlotPool rounds the storage size up. The buffer uses only stride × height bytes.
    let destination = slot.get_mut(..pixels.len()).ok_or_else(|| {
        io::Error::other("shared-memory slot is too small for the rendered panel")
    })?;
    destination.copy_from_slice(pixels);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::copy_panel_pixels;

    #[test]
    fn copies_panel_pixels_into_an_aligned_wayland_slot() {
        let pixels = vec![42; 954 * 53 * 4];
        let mut slot = vec![0; pixels.len().next_multiple_of(64)];

        copy_panel_pixels(&mut slot, &pixels).unwrap();
        assert_eq!(&slot[..pixels.len()], pixels.as_slice());
        assert_eq!(&slot[pixels.len()..], &[0; 56]);
        assert!(copy_panel_pixels(&mut slot[..pixels.len() - 1], &pixels).is_err());
    }
}

fn text_layout(context: &Context, font: &FontDescription, text: &str) -> Layout {
    let layout = pangocairo::functions::create_layout(context);
    layout.set_font_description(Some(font));
    layout.set_text(text);
    layout
}

fn set_color(context: &Context, color: u32) {
    let [_, red, green, blue] = color.to_be_bytes();
    context.set_source_rgb(
        f64::from(red) / 255.0,
        f64::from(green) / 255.0,
        f64::from(blue) / 255.0,
    );
}

fn fill(
    context: &Context,
    color: u32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
) -> Result<(), cairo::Error> {
    set_color(context, color);
    context.rectangle(
        f64::from(x),
        f64::from(y),
        f64::from(width),
        f64::from(height),
    );
    context.fill()
}

fn run_button(button: &Button) -> io::Result<Option<Child>> {
    let Some(action) = button
        .command
        .as_deref()
        .filter(|action| !action.is_empty())
    else {
        return Ok(None);
    };
    if button.terminal {
        if let Some(terminal) = env::var_os("TERMINAL").filter(|terminal| !terminal.is_empty()) {
            return Command::new(terminal)
                .args(["-e", "sh", "-c", action])
                .spawn()
                .map(Some);
        }
        for terminal in ["foot", "alacritty", "kitty", "wezterm", "st", "xterm"] {
            let mut command = Command::new(terminal);
            if terminal == "wezterm" {
                command.args(["start", "--"]);
            } else {
                command.arg("-e");
            }
            match command.args(["sh", "-c", action]).spawn() {
                Ok(child) => return Ok(Some(child)),
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                Err(err) => return Err(err),
            }
        }
    }
    Command::new("sh").args(["-c", action]).spawn().map(Some)
}

impl CompositorHandler for Nag {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        scale: i32,
    ) {
        self.scale = scale.max(1);
        self.redraw = true;
    }
    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}
    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for Nag {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl LayerShellHandler for Nag {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface) {
        self.closed = true;
    }
    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _: u32,
    ) {
        self.width = i32::try_from(configure.new_size.0).unwrap_or_default();
        self.redraw = true;
    }
}

impl SeatHandler for Nag {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
    fn new_capability(
        &mut self,
        _: &Connection,
        handle: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer
            && let Ok(pointer) = self.seats.get_pointer(handle, &seat)
        {
            self.pointers.push((seat, pointer));
        }
    }
    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer {
            self.remove_pointer(&seat);
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, seat: wl_seat::WlSeat) {
        self.remove_pointer(&seat);
    }
}

impl Nag {
    fn remove_pointer(&mut self, seat: &wl_seat::WlSeat) {
        if let Some(index) = self.pointers.iter().position(|(owner, _)| owner == seat) {
            let (_, pointer) = self.pointers.swap_remove(index);
            if pointer.version() >= 3 {
                pointer.release();
            }
        }
    }
}

impl PointerHandler for Nag {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        let Some(layer) = &self.layer else {
            return;
        };
        for event in events {
            if &event.surface == layer.wl_surface()
                && matches!(
                    event.kind,
                    PointerEventKind::Press {
                        button: PRIMARY_BUTTON,
                        ..
                    }
                )
                && let Some(hit) = self.hits.iter().find(|hit| hit.contains(event.position))
            {
                let button = &self.options.buttons[hit.button];
                match run_button(button) {
                    Ok(Some(child)) => self.children.push(child),
                    Ok(None) => {}
                    Err(err) => eprintln!("mangonag: could not run button action: {err}"),
                }
                if button.dismiss {
                    self.closed = true;
                    break;
                }
            }
        }
    }
}

impl ShmHandler for Nag {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for Nag {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState];
}

delegate_compositor!(Nag);
delegate_output!(Nag);
delegate_layer!(Nag);
delegate_shm!(Nag);
delegate_seat!(Nag);
delegate_pointer!(Nag);
delegate_registry!(Nag);
