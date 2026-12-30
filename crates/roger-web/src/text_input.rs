use roger_core::{ImeEvent, InputEvent, KeyCode, Modifiers, Rect};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{CompositionEvent, Document, FocusOptions, HtmlTextAreaElement, KeyboardEvent};

pub(crate) type Sink = Rc<dyn Fn(InputEvent)>;

thread_local! {
    static TEXTAREA: RefCell<Option<HtmlTextAreaElement>> = const { RefCell::new(None) };
    static IN_TAP: Cell<bool> = const { Cell::new(false) };
    static KEYBOARD_OPEN: Cell<bool> = const { Cell::new(false) };
}

fn focus(area: &HtmlTextAreaElement) {
    let opens_keyboard = IN_TAP.get() && !KEYBOARD_OPEN.get();
    if opens_keyboard {
        // why: focusing a field that already has focus does not open the keyboard.
        let _ = area.blur();
    }
    let options = FocusOptions::new();
    options.set_prevent_scroll(true);
    let _ = area.focus_with_options(&options);
    if opens_keyboard {
        KEYBOARD_OPEN.set(true);
    }
}

/// why: iOS opens the keyboard only for a focus made while it handles the tap, so the tap draws its frame at once.
pub(crate) fn during_tap(draw: impl FnOnce() -> bool) {
    IN_TAP.set(true);
    let typing = draw();
    if typing && !KEYBOARD_OPEN.get() {
        TEXTAREA.with(|slot| {
            if let Some(area) = slot.borrow().as_ref() {
                focus(area);
            }
        });
    }
    IN_TAP.set(false);
}

pub fn place_text_input(rect: Rect, take_focus: bool) {
    TEXTAREA.with(|slot| {
        let slot = slot.borrow();
        let Some(area) = slot.as_ref() else {
            return;
        };
        let style = area.style();
        let _ = style.set_property("left", &format!("{}px", rect.x));
        let _ = style.set_property("top", &format!("{}px", rect.y));
        let _ = style.set_property("width", &format!("{}px", rect.width.max(1.0)));
        let _ = style.set_property("height", &format!("{}px", rect.height.max(1.0)));
        if take_focus {
            focus(area);
        }
    });
}

pub fn blur_text_input() {
    TEXTAREA.with(|slot| {
        if let Some(area) = slot.borrow().as_ref() {
            let _ = area.blur();
        }
    });
}

fn modifiers(event: &KeyboardEvent) -> Modifiers {
    Modifiers {
        shift: event.shift_key(),
        ctrl: event.ctrl_key(),
        alt: event.alt_key(),
        cmd: event.meta_key(),
    }
}

fn key_code(event: &KeyboardEvent) -> Option<KeyCode> {
    let key = event.key();
    Some(match key.as_str() {
        "Enter" => KeyCode::Enter,
        "Escape" => KeyCode::Escape,
        "Backspace" => KeyCode::Backspace,
        "Delete" => KeyCode::Delete,
        "Tab" => KeyCode::Tab,
        "ArrowLeft" => KeyCode::Left,
        "ArrowRight" => KeyCode::Right,
        "ArrowUp" => KeyCode::Up,
        "ArrowDown" => KeyCode::Down,
        "Home" => KeyCode::Home,
        "End" => KeyCode::End,
        "PageUp" => KeyCode::PageUp,
        "PageDown" => KeyCode::PageDown,
        _ => {
            let mut chars = key.chars();
            let (Some(ch), None) = (chars.next(), chars.next()) else {
                return None;
            };
            if !(event.ctrl_key() || event.meta_key()) {
                return None;
            }
            KeyCode::Char(ch.to_ascii_lowercase())
        }
    })
}

pub(crate) fn install(document: &Document, sink: Sink) -> Result<(), JsValue> {
    let area: HtmlTextAreaElement = document.create_element("textarea")?.dyn_into()?;
    area.set_id("roger-input");
    area.set_attribute("autocapitalize", "off")?;
    area.set_attribute("autocomplete", "off")?;
    area.set_attribute("autocorrect", "off")?;
    area.set_attribute("spellcheck", "false")?;
    area.set_attribute("aria-label", "Text input")?;
    document
        .body()
        .ok_or("no body")?
        .append_child(&area)?;

    let on_key = {
        let sink = Rc::clone(&sink);
        Closure::<dyn FnMut(KeyboardEvent)>::new(move |event: KeyboardEvent| {
            if event.is_composing() {
                return;
            }
            if let Some(key) = key_code(&event) {
                event.prevent_default();
                sink(InputEvent::KeyDown {
                    key,
                    modifiers: modifiers(&event),
                });
            }
        })
    };
    area.add_event_listener_with_callback("keydown", on_key.as_ref().unchecked_ref())?;
    on_key.forget();

    let on_input = {
        let sink = Rc::clone(&sink);
        let area = area.clone();
        Closure::<dyn FnMut(web_sys::InputEvent)>::new(move |event: web_sys::InputEvent| {
            if event.is_composing() {
                return;
            }
            let text = area.value();
            area.set_value("");
            if !text.is_empty() {
                sink(InputEvent::TextInput(text));
            }
        })
    };
    area.add_event_listener_with_callback("input", on_input.as_ref().unchecked_ref())?;
    on_input.forget();

    let on_update = {
        let sink = Rc::clone(&sink);
        Closure::<dyn FnMut(CompositionEvent)>::new(move |event: CompositionEvent| {
            let text = event.data().unwrap_or_default();
            let end = text.chars().count();
            sink(InputEvent::Ime(ImeEvent::Preedit {
                text,
                cursor: Some((end, end)),
            }));
        })
    };
    area.add_event_listener_with_callback("compositionupdate", on_update.as_ref().unchecked_ref())?;
    on_update.forget();

    let on_end = {
        let area = area.clone();
        Closure::<dyn FnMut(CompositionEvent)>::new(move |event: CompositionEvent| {
            area.set_value("");
            sink(InputEvent::Ime(ImeEvent::Commit(
                event.data().unwrap_or_default(),
            )));
        })
    };
    area.add_event_listener_with_callback("compositionend", on_end.as_ref().unchecked_ref())?;
    on_end.forget();

    let on_blur = Closure::<dyn FnMut(web_sys::Event)>::new(|_: web_sys::Event| {
        KEYBOARD_OPEN.set(false);
    });
    area.add_event_listener_with_callback("blur", on_blur.as_ref().unchecked_ref())?;
    on_blur.forget();

    TEXTAREA.with(|slot| *slot.borrow_mut() = Some(area));
    Ok(())
}
