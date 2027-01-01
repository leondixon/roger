use crate::gesture::TouchGestures;
use crate::input::tapped_point;
use crate::source::{FrameSource, Redraw};
use crate::text_input::Raise;
use crate::{surfaces, text_input};
use roger_core::{InputEvent, Modifiers, Point, PointerButton, Size};
use roger_gpu::{wgpu, GpuDevice, UiRenderer};
use roger_text::FontEngine;
use std::cell::RefCell;
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{HtmlCanvasElement, PointerEvent, WheelEvent};

const WHEEL_LINE_PX: f32 = 40.0;

struct Host {
    canvas: HtmlCanvasElement,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    gpu: GpuDevice,
    renderer: UiRenderer,
    fonts: FontEngine,
    source: Box<dyn FrameSource>,
    gestures: TouchGestures,
    css_size: Size,
    layout_size: Size,
    scale: f32,
    dirty: bool,
    raf_pending: bool,
    frames: u32,
    tapped: Option<Point>,
}

type Shared = Rc<RefCell<Host>>;

thread_local! {
    static HOST: RefCell<Option<std::rc::Weak<RefCell<Host>>>> = const { RefCell::new(None) };
}

// why: deferred, because the caller may run while the host is borrowed.
pub(crate) fn request_frame(redraw: Redraw) {
    wasm_bindgen_futures::spawn_local(async move {
        let host = HOST.with(|slot| slot.borrow().as_ref().and_then(std::rc::Weak::upgrade));
        if let Some(host) = host {
            if redraw == Redraw::Needed {
                host.borrow_mut().dirty = true;
            }
            schedule(&host);
        }
    });
}

fn now_ms() -> f64 {
    web_sys::window()
        .and_then(|w| w.performance())
        .map_or(0.0, |p| p.now())
}

fn to_js(err: impl std::fmt::Display) -> JsValue {
    JsValue::from_str(&err.to_string())
}

fn schedule(host: &Shared) {
    {
        let mut h = host.borrow_mut();
        if h.raf_pending {
            return;
        }
        h.raf_pending = true;
    }
    let shared = Rc::clone(host);
    let callback = Closure::once_into_js(move || on_animation_frame(&shared));
    if let Some(window) = web_sys::window() {
        let _ = window.request_animation_frame(callback.unchecked_ref());
    }
}

fn send(host: &Shared, events: Vec<InputEvent>) {
    if events.is_empty() {
        return;
    }
    let mut h = host.borrow_mut();
    if h.source.input(events) == Redraw::Needed {
        h.dirty = true;
    }
}

fn deliver(host: &Shared, events: Vec<InputEvent>) {
    send(host, events);
    schedule(host);
}

fn focus_tapped(host: &Shared, point: Point) {
    let field = host.borrow_mut().source.tap_field(point);
    // why: focus() can end a composition, which calls back into `deliver`, so nothing may be borrowed here.
    if let Some(field) = field {
        text_input::place_text_input(surfaces::on_page(field), Raise::InTap);
    }
}

fn on_animation_frame(host: &Shared) {
    let tick = {
        let mut h = host.borrow_mut();
        h.raf_pending = false;
        h.gestures.tick(now_ms())
    };
    send(host, tick);
    let keep_going = {
        let mut h = host.borrow_mut();
        h.source.flush();
        if h.dirty {
            h.dirty = !h.render();
        }
        h.show_state();
        h.gestures.is_animating() || h.dirty
    };
    if keep_going {
        schedule(host);
    }
}

impl Host {
    fn measure(&self) -> (Size, f32) {
        let rect = self.canvas.get_bounding_client_rect();
        let scale = web_sys::window().map_or(1.0, |w| w.device_pixel_ratio()) as f32;
        (
            Size::new((rect.width() as f32).max(1.0), (rect.height() as f32).max(1.0)),
            scale.max(1.0),
        )
    }

    // why: the canvas runs under the home indicator, cleared in the tab bar's colour, while the app lays out above it.
    fn safe_bottom(&self) -> f32 {
        web_sys::window()
            .and_then(|w| w.get_computed_style(&self.canvas).ok().flatten())
            .and_then(|style| style.get_property_value("margin-bottom").ok())
            .and_then(|value| value.trim_end_matches("px").parse::<f32>().ok())
            .unwrap_or(0.0)
            .max(0.0)
    }

    fn resize(&mut self) {
        let (size, scale) = self.measure();
        let layout = Size::new(size.width, (size.height - self.safe_bottom()).max(1.0));
        let max_dim = self.gpu.device.limits().max_texture_dimension_2d as f32;
        let scale = scale.min(max_dim / size.width.max(size.height)).max(0.5);
        let width = (size.width * scale).round().max(1.0) as u32;
        let height = (size.height * scale).round().max(1.0) as u32;
        let changed = width != self.config.width || height != self.config.height;
        self.css_size = size;
        self.scale = scale;
        if changed || layout != self.layout_size {
            self.layout_size = layout;
            self.canvas.set_width(width);
            self.canvas.set_height(height);
            self.config.width = width;
            self.config.height = height;
            self.surface.configure(&self.gpu.device, &self.config);
            self.source.resize(layout);
            self.dirty = true;
        }
    }

    fn render(&mut self) -> bool {
        let time_sec = now_ms() / 1000.0;
        let output = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(tex)
            | wgpu::CurrentSurfaceTexture::Suboptimal(tex) => tex,
            wgpu::CurrentSurfaceTexture::Lost | wgpu::CurrentSurfaceTexture::Outdated => {
                self.surface.configure(&self.gpu.device, &self.config);
                return false;
            }
            _ => return false,
        };
        let view = output
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let background = self.source.background();
        let Self {
            source,
            renderer,
            gpu,
            config,
            fonts,
            scale,
            css_size,
            ..
        } = self;
        source.paint(*css_size, time_sec, &mut |paint_list| {
            renderer.render_to_view(
                &gpu.device,
                &gpu.queue,
                &view,
                config.format,
                config.width,
                config.height,
                *scale,
                background,
                paint_list,
                fonts,
            );
        });
        self.gpu.queue.present(output);
        self.source.drawn();
        self.frames += 1;
        true
    }

    fn show_state(&self) {
        let _ = self
            .canvas
            .set_attribute("data-frames", &self.frames.to_string());
        let _ = self.canvas.set_attribute("data-status", &self.source.status());
        for (name, value) in self.source.attributes() {
            let _ = self.canvas.set_attribute(name, &value);
        }
        if let Some(seq) = self.source.seq() {
            let _ = self.canvas.set_attribute("data-seq", &seq.to_string());
        }
    }
}

fn point_of(canvas: &HtmlCanvasElement, event: &PointerEvent) -> Point {
    let rect = canvas.get_bounding_client_rect();
    Point::new(
        event.client_x() as f32 - rect.left() as f32,
        event.client_y() as f32 - rect.top() as f32,
    )
}

fn pointer_modifiers(event: &PointerEvent) -> Modifiers {
    Modifiers {
        shift: event.shift_key(),
        ctrl: event.ctrl_key(),
        alt: event.alt_key(),
        cmd: event.meta_key(),
    }
}

pub(crate) fn listen<E: wasm_bindgen::convert::FromWasmAbi + 'static>(
    target: &web_sys::EventTarget,
    name: &str,
    handler: impl FnMut(E) + 'static,
) -> Result<(), JsValue> {
    let closure = Closure::<dyn FnMut(E)>::new(handler);
    target.add_event_listener_with_callback(name, closure.as_ref().unchecked_ref())?;
    closure.forget();
    Ok(())
}

fn install_pointer(host: &Shared, canvas: &HtmlCanvasElement) -> Result<(), JsValue> {
    let target: &web_sys::EventTarget = canvas.as_ref();

    let h = Rc::clone(host);
    let c = canvas.clone();
    listen(target, "pointerdown", move |event: PointerEvent| {
        let point = point_of(&c, &event);
        if event.pointer_type() == "touch" {
            let _ = c.set_pointer_capture(event.pointer_id());
            h.borrow_mut().gestures.down(event.pointer_id(), point, now_ms());
            schedule(&h);
        } else {
            let button = if event.button() == 2 {
                PointerButton::Secondary
            } else {
                PointerButton::Primary
            };
            deliver(
                &h,
                vec![
                    InputEvent::PointerMove(point),
                    InputEvent::PointerDown {
                        point,
                        button,
                        modifiers: pointer_modifiers(&event),
                    },
                ],
            );
            if button == PointerButton::Primary {
                focus_tapped(&h, point);
            }
        }
    })?;

    let h = Rc::clone(host);
    let c = canvas.clone();
    listen(target, "pointermove", move |event: PointerEvent| {
        let point = point_of(&c, &event);
        if event.pointer_type() == "touch" {
            let events = h
                .borrow_mut()
                .gestures
                .moved(event.pointer_id(), point, now_ms());
            deliver(&h, events);
        } else {
            deliver(&h, vec![InputEvent::PointerMove(point)]);
        }
    })?;

    let h = Rc::clone(host);
    let c = canvas.clone();
    listen(target, "pointerup", move |event: PointerEvent| {
        let point = point_of(&c, &event);
        if event.pointer_type() == "touch" {
            let events = h.borrow_mut().gestures.up(event.pointer_id(), now_ms());
            h.borrow_mut().tapped = tapped_point(&events);
            deliver(&h, events);
            schedule(&h);
        } else {
            let button = if event.button() == 2 {
                PointerButton::Secondary
            } else {
                PointerButton::Primary
            };
            deliver(&h, vec![InputEvent::PointerUp { point, button }]);
        }
    })?;

    let h = Rc::clone(host);
    let touch_end = Closure::<dyn FnMut(web_sys::Event)>::new(move |event: web_sys::Event| {
        // why: the mouse events that follow a touch would take focus from the text field.
        if event.cancelable() {
            event.prevent_default();
        }
        let tapped = h.borrow_mut().tapped.take();
        // why: iOS opens the keyboard only for a focus made while it handles the end of the touch.
        if let Some(point) = tapped {
            focus_tapped(&h, point);
        }
    });
    let options = web_sys::AddEventListenerOptions::new();
    options.set_passive(false);
    canvas.add_event_listener_with_callback_and_add_event_listener_options(
        "touchend",
        touch_end.as_ref().unchecked_ref(),
        &options,
    )?;
    touch_end.forget();

    let h = Rc::clone(host);
    listen(target, "pointercancel", move |_: PointerEvent| {
        let events = h.borrow_mut().gestures.cancel();
        deliver(&h, events);
    })?;

    let h = Rc::clone(host);
    listen(target, "pointerleave", move |event: PointerEvent| {
        if event.pointer_type() != "touch" {
            deliver(&h, vec![InputEvent::PointerLeave]);
        }
    })?;

    // why: the browser would otherwise move focus off the text field, which closes the keyboard.
    listen(target, "mousedown", |event: web_sys::Event| {
        event.prevent_default();
    })?;

    listen(target, "contextmenu", |event: web_sys::Event| {
        event.prevent_default();
    })?;

    let h = Rc::clone(host);
    let wheel = Closure::<dyn FnMut(WheelEvent)>::new(move |event: WheelEvent| {
        event.prevent_default();
        let unit = match event.delta_mode() {
            WheelEvent::DOM_DELTA_LINE => WHEEL_LINE_PX,
            WheelEvent::DOM_DELTA_PAGE => h.borrow().css_size.height,
            _ => 1.0,
        };
        deliver(
            &h,
            vec![InputEvent::Scroll {
                delta_x: event.delta_x() as f32 * unit,
                delta_y: event.delta_y() as f32 * unit,
                precise: event.delta_mode() == WheelEvent::DOM_DELTA_PIXEL,
                modifiers: Modifiers {
                    shift: event.shift_key(),
                    ctrl: event.ctrl_key(),
                    alt: event.alt_key(),
                    cmd: event.meta_key(),
                },
            }],
        );
    });
    let options = web_sys::AddEventListenerOptions::new();
    options.set_passive(false);
    canvas.add_event_listener_with_callback_and_add_event_listener_options(
        "wheel",
        wheel.as_ref().unchecked_ref(),
        &options,
    )?;
    wheel.forget();
    Ok(())
}

fn install_viewport(host: &Shared) -> Result<(), JsValue> {
    let window = web_sys::window().ok_or("no window")?;
    let document = window.document().ok_or("no document")?;
    let root = document
        .document_element()
        .ok_or("no root")?
        .dyn_into::<web_sys::HtmlElement>()?;

    let apply = {
        let host = Rc::clone(host);
        let window = window.clone();
        Rc::new(move || {
            if let Some(vv) = window.visual_viewport() {
                let _ = root
                    .style()
                    .set_property("--visual-viewport-height", &format!("{}px", vv.height()));
            }
            window.scroll_to_with_x_and_y(0.0, 0.0);
            host.borrow_mut().resize();
            schedule(&host);
        })
    };

    let on_change = Rc::clone(&apply);
    listen(window.as_ref(), "resize", move |_: web_sys::Event| on_change())?;
    let on_change = Rc::clone(&apply);
    listen(window.as_ref(), "orientationchange", move |_: web_sys::Event| on_change())?;
    if let Some(vv) = window.visual_viewport() {
        let on_change = Rc::clone(&apply);
        listen(vv.as_ref(), "resize", move |_: web_sys::Event| on_change())?;
        let on_change = Rc::clone(&apply);
        listen(vv.as_ref(), "scroll", move |_: web_sys::Event| on_change())?;
    }
    apply();
    Ok(())
}

fn webgpu_usable(window: &web_sys::Window) -> bool {
    // why: wgpu reads GPUAdapter.info, which older engines (Chromium < 127) lack; they get WebGL2 instead of a crash.
    js_sys::Reflect::get(window, &"GPUAdapter".into())
        .ok()
        .filter(|adapter| !adapter.is_undefined())
        .and_then(|adapter| js_sys::Reflect::get(&adapter, &"prototype".into()).ok())
        .is_some_and(|prototype| js_sys::Reflect::has(&prototype, &"info".into()).unwrap_or(false))
}

pub async fn run(source: Box<dyn FrameSource>) -> Result<(), JsValue> {
    let window = web_sys::window().ok_or("no window")?;
    let document = window.document().ok_or("no document")?;
    let canvas: HtmlCanvasElement = document
        .get_element_by_id("roger-canvas")
        .ok_or("missing #roger-canvas")?
        .dyn_into()?;

    let fonts = roger_phone::fonts();

    let instance = GpuDevice::create_web_instance(webgpu_usable(&window));
    let surface = instance
        .create_surface(wgpu::SurfaceTarget::Canvas(canvas.clone()))
        .map_err(to_js)?;
    let gpu = GpuDevice::new_for_surface_async(instance, &surface)
        .await
        .map_err(to_js)?;
    let backend = format!("{:?}", gpu.adapter.get_info().backend);

    let caps = surface.get_capabilities(&gpu.adapter);
    let format = caps
        .formats
        .iter()
        .copied()
        .find(|f| {
            matches!(
                f,
                wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm
            )
        })
        .or_else(|| caps.formats.iter().copied().find(|f| !f.is_srgb()))
        .or_else(|| caps.formats.first().copied())
        .ok_or("surface reports no formats")?;
    let alpha_mode = caps
        .alpha_modes
        .iter()
        .copied()
        .find(|m| *m == wgpu::CompositeAlphaMode::Opaque)
        .or_else(|| caps.alpha_modes.first().copied())
        .ok_or("surface reports no alpha modes")?;
    let mut config = surface
        .get_default_config(&gpu.adapter, 1, 1)
        .ok_or("surface is not compatible with the adapter")?;
    config.format = format;
    config.alpha_mode = alpha_mode;
    config.present_mode = wgpu::PresentMode::Fifo;
    let renderer = UiRenderer::new(&gpu.device, &gpu.queue);

    let host: Shared = Rc::new(RefCell::new(Host {
        canvas: canvas.clone(),
        surface,
        config,
        gpu,
        renderer,
        fonts,
        source,
        gestures: TouchGestures::default(),
        css_size: Size::new(1.0, 1.0),
        layout_size: Size::new(1.0, 1.0),
        scale: 1.0,
        dirty: true,
        raf_pending: false,
        frames: 0,
        tapped: None,
    }));

    HOST.with(|slot| *slot.borrow_mut() = Some(Rc::downgrade(&host)));
    canvas.set_attribute("data-backend", &backend)?;
    install_pointer(&host, &canvas)?;
    {
        let sink_host = Rc::clone(&host);
        text_input::install(
            &document,
            Rc::new(move |event| deliver(&sink_host, vec![event])),
        )?;
    }
    install_viewport(&host)?;
    schedule(&host);
    Ok(())
}
