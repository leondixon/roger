use roger_core::{Rect, WebContent};
use roger_phone::wire::Surface;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use wasm_bindgen::JsCast;
use web_sys::{Document, HtmlIFrameElement};

struct Shown {
    frame: HtmlIFrameElement,
    content: Rc<WebContent>,
}

pub(crate) struct Placed {
    id: String,
    content: Rc<WebContent>,
    bounds: Rect,
    visible: Rect,
    corner_radius: f32,
}

pub(crate) fn resolve(surfaces: Vec<Surface>, before: &[Placed]) -> Result<Vec<Placed>, String> {
    surfaces
        .into_iter()
        .map(|surface| {
            let content = match surface.content {
                Some(content) => Rc::new(content),
                None => before
                    .iter()
                    .find(|placed| placed.id == surface.id)
                    .map(|placed| Rc::clone(&placed.content))
                    .ok_or_else(|| format!("surface {} came without its content", surface.id))?,
            };
            Ok(Placed {
                id: surface.id,
                content,
                bounds: surface.bounds,
                visible: surface.visible,
                corner_radius: surface.corner_radius,
            })
        })
        .collect()
}

thread_local! {
    static SHOWN: RefCell<HashMap<String, Shown>> = RefCell::new(HashMap::new());
}

pub(crate) fn canvas_origin() -> (f32, f32) {
    web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.get_element_by_id("roger-canvas"))
        .map_or((0.0, 0.0), |canvas| {
            let rect = canvas.get_bounding_client_rect();
            (rect.left() as f32, rect.top() as f32)
        })
}

pub(crate) fn on_page(rect: Rect) -> Rect {
    let (x, y) = canvas_origin();
    Rect::new(rect.x + x, rect.y + y, rect.width, rect.height)
}

fn create(document: &Document, content: &WebContent) -> Option<HtmlIFrameElement> {
    let frame: HtmlIFrameElement = document.create_element("iframe").ok()?.dyn_into().ok()?;
    frame.set_class_name("roger-surface");
    match content {
        WebContent::Html { html } => {
            let _ = frame.set_attribute("sandbox", "allow-scripts");
            frame.set_srcdoc(html);
        }
        WebContent::Url { url, .. } | WebContent::Media { url, .. } => {
            let _ = frame.set_attribute("sandbox", "allow-scripts allow-same-origin allow-popups");
            frame.set_src(url);
        }
        WebContent::Diagram { source, dark, .. } => {
            let _ = frame.set_attribute("sandbox", "");
            let (bg, fg) = if *dark { ("#17171c", "#e6e6ea") } else { ("#ffffff", "#1d1d22") };
            frame.set_srcdoc(&format!(
                "<pre style=\"margin:0;padding:12px;font:13px ui-monospace,monospace;white-space:pre-wrap;background:{bg};color:{fg}\">{}</pre>",
                escape(source)
            ));
        }
    }
    document.body()?.append_child(&frame).ok()?;
    Some(frame)
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn place(frame: &HtmlIFrameElement, surface: &Placed) {
    let bounds = on_page(surface.bounds);
    let visible = surface.visible;
    let top = (visible.y - surface.bounds.y).max(0.0);
    let left = (visible.x - surface.bounds.x).max(0.0);
    let bottom = (surface.bounds.bottom() - visible.bottom()).max(0.0);
    let right = (surface.bounds.right() - visible.right()).max(0.0);
    let style = frame.style();
    let _ = style.set_property("left", &format!("{}px", bounds.x));
    let _ = style.set_property("top", &format!("{}px", bounds.y));
    let _ = style.set_property("width", &format!("{}px", bounds.width.max(0.0)));
    let _ = style.set_property("height", &format!("{}px", bounds.height.max(0.0)));
    let _ = style.set_property("border-radius", &format!("{}px", surface.corner_radius));
    let _ = style.set_property(
        "clip-path",
        &format!("inset({top}px {right}px {bottom}px {left}px)"),
    );
    let hidden = visible.width <= 0.0 || visible.height <= 0.0;
    let _ = style.set_property("display", if hidden { "none" } else { "block" });
}

pub(crate) fn sync(surfaces: &[Placed]) {
    let Some(document) = web_sys::window().and_then(|w| w.document()) else {
        return;
    };
    SHOWN.with(|shown| {
        let mut shown = shown.borrow_mut();
        shown.retain(|id, entry| {
            let keep = surfaces
                .iter()
                .any(|s| &s.id == id && s.content == entry.content);
            if !keep {
                entry.frame.remove();
            }
            keep
        });
        for surface in surfaces {
            if !shown.contains_key(&surface.id) {
                let Some(frame) = create(&document, &surface.content) else {
                    continue;
                };
                shown.insert(
                    surface.id.clone(),
                    Shown {
                        frame,
                        content: Rc::clone(&surface.content),
                    },
                );
            }
            if let Some(entry) = shown.get(&surface.id) {
                place(&entry.frame, surface);
            }
        }
    });
}
