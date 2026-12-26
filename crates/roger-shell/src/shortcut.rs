//! Keyboard shortcuts in Electron's accelerator format, and system-wide registration.

use anyhow::{bail, Result};
use roger_core::Modifiers;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Accelerator {
    pub modifiers: Modifiers,
    pub key: AcceleratorKey,
}

/// A key by the position it has on an ANSI keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AcceleratorKey {
    /// The macOS virtual key code.
    pub code: u32,
    /// The character that a menu item uses for the key.
    pub character: char,
}

impl Accelerator {
    /// Parses text such as `CommandOrControl+Shift+Space`. Names ignore case.
    pub fn parse(text: &str) -> Result<Self> {
        let mut modifiers = Modifiers::default();
        let mut key = None;
        for token in text.split('+').map(str::trim) {
            match token.to_ascii_lowercase().as_str() {
                "" => bail!("shortcut {text:?} has an empty part"),
                "command" | "cmd" | "commandorcontrol" | "cmdorctrl" | "super" | "meta" => {
                    modifiers.cmd = true;
                }
                "control" | "ctrl" => modifiers.ctrl = true,
                "alt" | "option" | "altgr" => modifiers.alt = true,
                "shift" => modifiers.shift = true,
                name => {
                    let Some(found) = key_named(name) else {
                        bail!("shortcut {text:?} has an unknown key {token:?}");
                    };
                    if key.replace(found).is_some() {
                        bail!("shortcut {text:?} has more than one key");
                    }
                }
            }
        }
        match key {
            Some(key) => Ok(Self { modifiers, key }),
            None => bail!("shortcut {text:?} has no key besides modifiers"),
        }
    }
}

fn key_named(name: &str) -> Option<AcceleratorKey> {
    const FUNCTION_KEY_CODES: [u32; 20] = [
        122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111, 105, 107, 113, 106, 64, 79, 80, 90,
    ];
    let key = |code, character| Some(AcceleratorKey { code, character });
    if let Some(number) = name.strip_prefix('f').and_then(|n| n.parse::<usize>().ok()) {
        let code = *FUNCTION_KEY_CODES.get(number.checked_sub(1)?)?;
        return key(code, char::from_u32(0xF703 + number as u32)?);
    }
    match name {
        "space" => key(49, ' '),
        "tab" => key(48, '\t'),
        "return" | "enter" => key(36, '\r'),
        "escape" | "esc" => key(53, '\u{1b}'),
        "backspace" => key(51, '\u{8}'),
        "delete" => key(117, '\u{7f}'),
        "up" => key(126, '\u{F700}'),
        "down" => key(125, '\u{F701}'),
        "left" => key(123, '\u{F702}'),
        "right" => key(124, '\u{F703}'),
        "home" => key(115, '\u{F729}'),
        "end" => key(119, '\u{F72B}'),
        "pageup" => key(116, '\u{F72C}'),
        "pagedown" => key(121, '\u{F72D}'),
        "plus" => key(24, '+'),
        _ => {
            let mut characters = name.chars();
            let (Some(character), None) = (characters.next(), characters.next()) else {
                return None;
            };
            key(ansi_key_code(character)?, character)
        }
    }
}

fn ansi_key_code(character: char) -> Option<u32> {
    const CODES: [(char, u32); 47] = [
        ('a', 0),
        ('s', 1),
        ('d', 2),
        ('f', 3),
        ('h', 4),
        ('g', 5),
        ('z', 6),
        ('x', 7),
        ('c', 8),
        ('v', 9),
        ('b', 11),
        ('q', 12),
        ('w', 13),
        ('e', 14),
        ('r', 15),
        ('y', 16),
        ('t', 17),
        ('1', 18),
        ('2', 19),
        ('3', 20),
        ('4', 21),
        ('6', 22),
        ('5', 23),
        ('=', 24),
        ('9', 25),
        ('7', 26),
        ('-', 27),
        ('8', 28),
        ('0', 29),
        (']', 30),
        ('o', 31),
        ('u', 32),
        ('[', 33),
        ('i', 34),
        ('p', 35),
        ('l', 37),
        ('j', 38),
        ('\'', 39),
        ('k', 40),
        (';', 41),
        ('\\', 42),
        (',', 43),
        ('/', 44),
        ('n', 45),
        ('m', 46),
        ('.', 47),
        ('`', 50),
    ];
    CODES
        .iter()
        .find_map(|(known, code)| (*known == character).then_some(*code))
}

#[cfg(target_os = "macos")]
pub use carbon::GlobalShortcut;

#[cfg(target_os = "macos")]
mod carbon {
    use super::Accelerator;
    use crate::ShellError;
    use anyhow::{bail, Result};
    use objc2::MainThreadMarker;
    use std::ffi::c_void;
    use std::ptr;

    type OSStatus = i32;
    type EventHandler = extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> OSStatus;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct EventHotKeyId {
        signature: u32,
        id: u32,
    }

    #[repr(C)]
    struct EventTypeSpec {
        class: u32,
        kind: u32,
    }

    // why: AppKit has no API for system-wide hot keys. Its event monitors need the accessibility
    // permission and cannot keep the key press from the app in front.
    #[link(name = "Carbon", kind = "framework")]
    extern "C" {
        fn GetApplicationEventTarget() -> *mut c_void;
        fn RegisterEventHotKey(
            key_code: u32,
            modifiers: u32,
            id: EventHotKeyId,
            target: *mut c_void,
            options: u32,
            out: *mut *mut c_void,
        ) -> OSStatus;
        fn UnregisterEventHotKey(hot_key: *mut c_void) -> OSStatus;
        fn InstallEventHandler(
            target: *mut c_void,
            handler: EventHandler,
            type_count: usize,
            types: *const EventTypeSpec,
            user_data: *mut c_void,
            out: *mut *mut c_void,
        ) -> OSStatus;
        fn RemoveEventHandler(handler: *mut c_void) -> OSStatus;
    }

    const SIGNATURE: u32 = u32::from_be_bytes(*b"Rogr");
    const EVENT_CLASS_KEYBOARD: u32 = u32::from_be_bytes(*b"keyb");
    const EVENT_HOT_KEY_PRESSED: u32 = 5;
    const CMD: u32 = 1 << 8;
    const SHIFT: u32 = 1 << 9;
    const OPTION: u32 = 1 << 11;
    const CONTROL: u32 = 1 << 12;

    type Callback = Box<dyn Fn()>;

    /// A shortcut that works in every app until this value is dropped.
    pub struct GlobalShortcut {
        hot_key: *mut c_void,
        handler: *mut c_void,
        callback: *mut Callback,
    }

    impl GlobalShortcut {
        /// `on_press` runs on the main thread. Hold at most one of these at a time, because each
        /// handler hears every shortcut the app registered.
        pub fn register(accelerator: &Accelerator, on_press: impl Fn() + 'static) -> Result<Self> {
            MainThreadMarker::new().ok_or(ShellError::NotOnMainThread)?;
            let m = accelerator.modifiers;
            let modifiers = [
                (m.cmd, CMD),
                (m.shift, SHIFT),
                (m.alt, OPTION),
                (m.ctrl, CONTROL),
            ]
            .into_iter()
            .filter_map(|(is_set, bit)| is_set.then_some(bit))
            .sum();
            let mut this = Self {
                hot_key: ptr::null_mut(),
                handler: ptr::null_mut(),
                callback: Box::into_raw(Box::new(Box::new(on_press) as Callback)),
            };
            let pressed = EventTypeSpec {
                class: EVENT_CLASS_KEYBOARD,
                kind: EVENT_HOT_KEY_PRESSED,
            };
            // SAFETY: we are on the main thread, `callback` stays alive until `drop` has removed
            // the handler, and the out pointers are valid for the calls.
            unsafe {
                let target = GetApplicationEventTarget();
                let status = InstallEventHandler(
                    target,
                    handle_press,
                    1,
                    &pressed,
                    this.callback.cast(),
                    &mut this.handler,
                );
                if status != 0 {
                    bail!("macOS did not listen for shortcuts (error {status})");
                }
                let id = EventHotKeyId {
                    signature: SIGNATURE,
                    id: 1,
                };
                let status = RegisterEventHotKey(
                    accelerator.key.code,
                    modifiers,
                    id,
                    target,
                    0,
                    &mut this.hot_key,
                );
                if status != 0 {
                    bail!("macOS did not register the shortcut (error {status})");
                }
            }
            Ok(this)
        }
    }

    impl Drop for GlobalShortcut {
        fn drop(&mut self) {
            // SAFETY: each pointer is either null or was returned by the matching call above, and
            // the callback is freed only after its handler is gone.
            unsafe {
                if !self.hot_key.is_null() {
                    UnregisterEventHotKey(self.hot_key);
                }
                if !self.handler.is_null() {
                    RemoveEventHandler(self.handler);
                }
                drop(Box::from_raw(self.callback));
            }
        }
    }

    extern "C" fn handle_press(
        _call: *mut c_void,
        _event: *mut c_void,
        user_data: *mut c_void,
    ) -> OSStatus {
        // SAFETY: `user_data` is the callback that `register` installed, and it outlives the handler.
        let callback = unsafe { &*user_data.cast::<Callback>() };
        callback();
        0
    }
}

#[cfg(not(target_os = "macos"))]
pub struct GlobalShortcut;

#[cfg(not(target_os = "macos"))]
impl GlobalShortcut {
    pub fn register(_accelerator: &Accelerator, _on_press: impl Fn() + 'static) -> Result<Self> {
        Err(crate::ShellError::Unsupported("global shortcuts").into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_electron_accelerators() {
        let default = Accelerator::parse("CommandOrControl+Shift+Space").unwrap();
        assert_eq!(
            default.modifiers,
            Modifiers {
                cmd: true,
                shift: true,
                ..Default::default()
            }
        );
        assert_eq!((default.key.code, default.key.character), (49, ' '));

        let same = Accelerator::parse(" cmd + SHIFT + space ").unwrap();
        assert_eq!(same, default);

        let all = Accelerator::parse("Ctrl+Alt+F12").unwrap();
        assert!(all.modifiers.ctrl && all.modifiers.alt && !all.modifiers.cmd);
        assert_eq!(all.key.code, 111);
        assert_eq!(all.key.character, '\u{F70F}');
        assert_eq!(Accelerator::parse("Cmd+\\").unwrap().key.code, 42);
        assert_eq!(Accelerator::parse("Cmd+Plus").unwrap().key.character, '+');
    }

    #[test]
    fn rejects_what_electron_rejects() {
        for bad in [
            "",
            "Cmd+",
            "Cmd+Shift",
            "Cmd+A+B",
            "Cmd+Banana",
            "Cmd+F21",
            "Cmd+F0",
            "Cmd+é",
        ] {
            assert!(Accelerator::parse(bad).is_err(), "{bad:?}");
        }
    }
}
