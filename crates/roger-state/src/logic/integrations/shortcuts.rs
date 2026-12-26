use super::text::non_empty;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const SHORTCUTS_STORAGE_KEY: &str = "roger.shortcuts.v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ShortcutCommand {
    NewChat,
    Search,
    TogglePanel,
    ToggleLinearPane,
    ToggleTheme,
    TogglePerformance,
    StopGeneration,
    Settings,
}

impl ShortcutCommand {
    /// In the order the shortcut editor lists them.
    pub const ALL: [Self; 8] = [
        Self::NewChat,
        Self::Search,
        Self::TogglePanel,
        Self::ToggleLinearPane,
        Self::ToggleTheme,
        Self::TogglePerformance,
        Self::StopGeneration,
        Self::Settings,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::NewChat => "New request",
            Self::Search => "Search & commands",
            Self::TogglePanel => "Toggle threads",
            Self::ToggleLinearPane => "Toggle Linear issues",
            Self::ToggleTheme => "Toggle theme",
            Self::TogglePerformance => "Toggle performance readout",
            Self::StopGeneration => "Stop Roger’s reply",
            Self::Settings => "Open Settings",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::NewChat => "Jump to the launcher to ask Roger for something.",
            Self::Search => "Search threads and run commands.",
            Self::TogglePanel => "Show or hide the threads panel.",
            Self::ToggleLinearPane => "Show or hide the Linear panel.",
            Self::ToggleTheme => "Switch between light and dark appearance.",
            Self::TogglePerformance => "Show or hide frame rate, CPU and memory.",
            Self::StopGeneration => "Interrupt what Roger is answering now.",
            Self::Settings => "Open the Settings dialog.",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum ShortcutAction {
    Command { command: ShortcutCommand },
}

impl ShortcutAction {
    pub fn label(self) -> &'static str {
        let Self::Command { command } = self;
        command.label()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShortcutBinding {
    pub id: String,
    /// Canonical accelerator, e.g. `CommandOrControl+Shift+T`.
    pub keys: String,
    pub action: ShortcutAction,
    pub enabled: bool,
}

/// The saved form of the user's own shortcuts. Reading one drops what is no longer valid.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Value")]
pub struct Shortcuts {
    version: u32,
    pub bindings: Vec<ShortcutBinding>,
}

impl Shortcuts {
    pub fn new(bindings: Vec<ShortcutBinding>) -> Self {
        Self {
            version: 1,
            bindings,
        }
    }
}

impl Default for Shortcuts {
    fn default() -> Self {
        Self::new(Vec::new())
    }
}

impl From<Value> for Shortcuts {
    fn from(saved: Value) -> Self {
        // why: the first releases saved the bare list.
        let bindings = saved.get("bindings").unwrap_or(&saved);
        Self::new(sanitize_shortcuts(bindings))
    }
}

pub struct BuiltinShortcut {
    pub id: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub keys: &'static str,
    pub command: ShortcutCommand,
}

pub const BUILTIN_SHORTCUTS: [BuiltinShortcut; 6] = [
    BuiltinShortcut {
        id: "builtin-new-chat",
        label: "New request",
        description: "Jump to the launcher",
        keys: "CommandOrControl+N",
        command: ShortcutCommand::NewChat,
    },
    BuiltinShortcut {
        id: "builtin-search",
        label: "Search & commands",
        description: "Search threads and run commands",
        keys: "CommandOrControl+K",
        command: ShortcutCommand::Search,
    },
    BuiltinShortcut {
        id: "builtin-panel",
        label: "Toggle threads",
        description: "Show or hide the threads panel",
        keys: "CommandOrControl+\\",
        command: ShortcutCommand::TogglePanel,
    },
    BuiltinShortcut {
        id: "builtin-linear",
        label: "Toggle Linear issues",
        description: "Show or hide the Linear panel",
        keys: "CommandOrControl+Shift+\\",
        command: ShortcutCommand::ToggleLinearPane,
    },
    BuiltinShortcut {
        id: "builtin-stop",
        label: "Stop Roger’s reply",
        description: "Threads keep going",
        keys: "CommandOrControl+.",
        command: ShortcutCommand::StopGeneration,
    },
    BuiltinShortcut {
        id: "builtin-settings",
        label: "Settings",
        description: "Open Settings",
        keys: "CommandOrControl+,",
        command: ShortcutCommand::Settings,
    },
];

/// A key press, with `code` and `key` named as in the web's `KeyboardEvent`. `code` may be empty.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeyPress<'a> {
    pub code: &'a str,
    pub key: &'a str,
    pub meta: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

const NAMED_KEYS: [(&str, &str); 19] = [
    ("Space", "Space"),
    ("ArrowUp", "Up"),
    ("ArrowDown", "Down"),
    ("ArrowLeft", "Left"),
    ("ArrowRight", "Right"),
    ("Enter", "Return"),
    ("Backspace", "Backspace"),
    ("Delete", "Delete"),
    ("Comma", ","),
    ("Period", "."),
    ("Slash", "/"),
    ("Semicolon", ";"),
    ("Quote", "'"),
    ("BracketLeft", "["),
    ("BracketRight", "]"),
    ("Backslash", "\\"),
    ("Minus", "-"),
    ("Equal", "="),
    ("Backquote", "`"),
];

fn is_function_key(key: &str) -> bool {
    key.strip_prefix(['F', 'f'])
        .is_some_and(|n| matches!(n.len(), 1 | 2) && n.bytes().all(|b| b.is_ascii_digit()))
}

fn single_byte(text: &str) -> Option<u8> {
    match text.as_bytes() {
        [byte] => Some(*byte),
        _ => None,
    }
}

pub fn accelerator_key(press: &KeyPress) -> Option<String> {
    let KeyPress { code, key, .. } = *press;
    let letter = code.strip_prefix("Key").and_then(single_byte);
    if let Some(letter) = letter.filter(u8::is_ascii_uppercase) {
        return Some(char::from(letter).to_string());
    }
    let digit = code.strip_prefix("Digit").and_then(single_byte);
    if let Some(digit) = digit.filter(u8::is_ascii_digit) {
        return Some(char::from(digit).to_string());
    }
    if code.starts_with('F') && is_function_key(code) {
        return Some(code.to_string());
    }
    if let Some((_, name)) = NAMED_KEYS.iter().find(|(known, _)| *known == code) {
        return Some(name.to_string());
    }

    if single_byte(key).is_some_and(|b| b.is_ascii_alphanumeric()) || is_function_key(key) {
        return Some(key.to_ascii_uppercase());
    }
    if key == " " {
        return Some("Space".to_string());
    }
    NAMED_KEYS
        .iter()
        .find(|(_, name)| name.eq_ignore_ascii_case(key))
        .map(|(_, name)| name.to_string())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedAccelerator {
    pub command_or_control: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub key: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Modifier {
    CommandOrControl,
    Control,
    Alt,
    Shift,
}

fn modifier(part: &str) -> Option<Modifier> {
    match part.to_ascii_lowercase().as_str() {
        "commandorcontrol" | "cmdorctrl" | "mod" | "command" | "cmd" => {
            Some(Modifier::CommandOrControl)
        }
        "control" | "ctrl" => Some(Modifier::Control),
        "alt" | "option" => Some(Modifier::Alt),
        "shift" => Some(Modifier::Shift),
        _ => None,
    }
}

fn accelerator_parts(accelerator: &str) -> impl Iterator<Item = &str> {
    accelerator
        .split('+')
        .map(str::trim)
        .filter(|part| !part.is_empty())
}

pub fn parse_accelerator(accelerator: &str) -> Option<ParsedAccelerator> {
    let mut parsed = ParsedAccelerator {
        command_or_control: false,
        ctrl: false,
        alt: false,
        shift: false,
        key: String::new(),
    };
    for part in accelerator_parts(accelerator) {
        match modifier(part) {
            Some(Modifier::CommandOrControl) => parsed.command_or_control = true,
            Some(Modifier::Control) => parsed.ctrl = true,
            Some(Modifier::Alt) => parsed.alt = true,
            Some(Modifier::Shift) => parsed.shift = true,
            None if part.chars().count() == 1 => parsed.key = part.to_uppercase(),
            None => parsed.key = part.to_string(),
        }
    }
    (!parsed.key.is_empty()).then_some(parsed)
}

fn join_accelerator(
    command_or_control: bool,
    ctrl: bool,
    alt: bool,
    shift: bool,
    key: &str,
) -> String {
    let mut out = String::new();
    for (held, name) in [
        (command_or_control, "CommandOrControl+"),
        (ctrl, "Control+"),
        (alt, "Alt+"),
        (shift, "Shift+"),
    ] {
        if held {
            out.push_str(name);
        }
    }
    out + key
}

pub fn normalize_accelerator(accelerator: &str) -> String {
    match parse_accelerator(accelerator) {
        Some(p) => join_accelerator(p.command_or_control, p.ctrl, p.alt, p.shift, &p.key),
        None => accelerator.trim().to_string(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordedKeys {
    /// Only modifiers are held so far.
    Pending,
    Accelerator(String),
    Rejected(&'static str),
}

pub fn record_accelerator(press: &KeyPress, is_mac: bool) -> RecordedKeys {
    if ["Meta", "Control", "Shift", "Alt", "OS"].contains(&press.key) {
        return RecordedKeys::Pending;
    }
    let Some(key) = accelerator_key(press) else {
        return RecordedKeys::Rejected("That key can’t be used. Try a letter, number, or symbol.");
    };
    let (command_or_control, ctrl) = if is_mac {
        (press.meta, press.ctrl)
    } else {
        (press.ctrl, false)
    };
    if !(command_or_control || ctrl || press.alt) {
        return RecordedKeys::Rejected(if is_mac {
            "Include ⌘, ⌃, or ⌥ so the shortcut doesn’t clash with typing."
        } else {
            "Include Ctrl or Alt so the shortcut doesn’t clash with typing."
        });
    }
    RecordedKeys::Accelerator(join_accelerator(
        command_or_control,
        ctrl,
        press.alt,
        press.shift,
        &key,
    ))
}

pub fn matches_accelerator(press: &KeyPress, accelerator: &str, is_mac: bool) -> bool {
    let Some(parsed) = parse_accelerator(accelerator) else {
        return false;
    };
    let (meta, ctrl) = if is_mac {
        (parsed.command_or_control, parsed.ctrl)
    } else {
        (false, parsed.command_or_control || parsed.ctrl)
    };
    press.meta == meta
        && press.ctrl == ctrl
        && press.alt == parsed.alt
        && press.shift == parsed.shift
        && accelerator_key(press).is_some_and(|key| key.eq_ignore_ascii_case(&parsed.key))
}

pub fn format_accelerator(accelerator: &str, is_mac: bool) -> String {
    let parts: Vec<&str> = accelerator_parts(accelerator)
        .map(|part| {
            let lower = part.to_ascii_lowercase();
            match (modifier(part), is_mac) {
                (Some(Modifier::CommandOrControl), true) => "⌘",
                (Some(Modifier::Control), true) => "⌃",
                (Some(Modifier::Alt), true) => "⌥",
                (Some(Modifier::Shift), true) => "⇧",
                (Some(Modifier::CommandOrControl | Modifier::Control), false) => "Ctrl",
                (Some(Modifier::Alt), false) => "Alt",
                (Some(Modifier::Shift), false) => "Shift",
                (None, true) => match lower.as_str() {
                    "space" => "Space",
                    "return" => "↵",
                    "backspace" => "⌫",
                    "delete" => "⌦",
                    "up" => "↑",
                    "down" => "↓",
                    "left" => "←",
                    "right" => "→",
                    _ => part,
                },
                (None, false) => match lower.as_str() {
                    "super" => "Win",
                    "space" => "Space",
                    "return" => "Enter",
                    _ => part,
                },
            }
        })
        .collect();
    parts.join(if is_mac { "" } else { "+" })
}

/// Shortcuts saved for actions that no longer exist are dropped.
pub fn sanitize_shortcuts(saved: &Value) -> Vec<ShortcutBinding> {
    let mut bindings: Vec<ShortcutBinding> = Vec::new();
    for item in saved.as_array().into_iter().flatten() {
        let text = |key: &str| item.get(key).and_then(Value::as_str).unwrap_or_default();
        let id = non_empty(text("id").trim())
            .map(str::to_string)
            .unwrap_or_else(|| format!("shortcut-{}", bindings.len() + 1));
        let action = item
            .get("action")
            .and_then(|action| ShortcutAction::deserialize(action).ok());
        let Some(action) = action else { continue };
        if parse_accelerator(text("keys")).is_none() || bindings.iter().any(|b| b.id == id) {
            continue;
        }
        bindings.push(ShortcutBinding {
            id,
            keys: normalize_accelerator(text("keys")),
            action,
            enabled: item.get("enabled").and_then(Value::as_bool).unwrap_or(true),
        });
    }
    bindings
}

/// Reads the text saved under `SHORTCUTS_STORAGE_KEY`; unreadable text means no shortcuts.
pub fn parse_shortcuts(stored: Option<&str>) -> Shortcuts {
    stored
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or_default()
}

pub enum ShortcutConflict<'a> {
    Custom(&'a ShortcutBinding),
    Builtin(&'static BuiltinShortcut),
}

pub fn find_shortcut_conflict<'a>(
    keys: &str,
    bindings: &'a [ShortcutBinding],
    exclude_id: Option<&str>,
) -> Option<ShortcutConflict<'a>> {
    let wanted = normalize_accelerator(keys).to_lowercase();
    let same = |keys: &str| normalize_accelerator(keys).to_lowercase() == wanted;
    bindings
        .iter()
        .find(|b| b.enabled && exclude_id != Some(&b.id) && same(&b.keys))
        .map(ShortcutConflict::Custom)
        .or_else(|| {
            BUILTIN_SHORTCUTS
                .iter()
                .find(|b| same(b.keys))
                .map(ShortcutConflict::Builtin)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn theme() -> ShortcutBinding {
        ShortcutBinding {
            id: "theme-toggle".to_string(),
            keys: "CommandOrControl+Shift+L".to_string(),
            action: ShortcutAction::Command {
                command: ShortcutCommand::ToggleTheme,
            },
            enabled: true,
        }
    }

    #[test]
    fn the_command_key_is_per_platform() {
        let bare = KeyPress {
            code: "Digit1",
            key: "1",
            ..KeyPress::default()
        };
        let command = KeyPress { meta: true, ..bare };
        let control = KeyPress { ctrl: true, ..bare };
        for (press, is_mac, matches) in [
            (command, true, true),
            (control, true, false),
            (control, false, true),
            (command, false, false),
            (bare, true, false),
        ] {
            assert_eq!(
                matches_accelerator(&press, "CommandOrControl+1", is_mac),
                matches
            );
        }
    }

    #[test]
    fn recording_needs_a_modifier_and_canonicalizes() {
        let meta = KeyPress {
            code: "MetaLeft",
            key: "Meta",
            meta: true,
            ..KeyPress::default()
        };
        assert_eq!(record_accelerator(&meta, true), RecordedKeys::Pending);
        let bare = KeyPress {
            code: "KeyA",
            key: "a",
            ..KeyPress::default()
        };
        assert_eq!(
            record_accelerator(&bare, true),
            RecordedKeys::Rejected("Include ⌘, ⌃, or ⌥ so the shortcut doesn’t clash with typing.")
        );
        let unusable = KeyPress {
            code: "IntlRo",
            key: "ろ",
            meta: true,
            ..KeyPress::default()
        };
        assert!(matches!(
            record_accelerator(&unusable, true),
            RecordedKeys::Rejected(_)
        ));
        let valid = KeyPress {
            code: "Digit5",
            key: "5",
            meta: true,
            shift: true,
            ..KeyPress::default()
        };
        assert_eq!(
            record_accelerator(&valid, true),
            RecordedKeys::Accelerator("CommandOrControl+Shift+5".to_string())
        );
    }

    #[test]
    fn keys_are_read_without_a_code() {
        let key = |key| {
            accelerator_key(&KeyPress {
                key,
                ..KeyPress::default()
            })
        };
        assert_eq!(key("k").as_deref(), Some("K"));
        assert_eq!(key("f5").as_deref(), Some("F5"));
        assert_eq!(key(" ").as_deref(), Some("Space"));
        assert_eq!(key("\\").as_deref(), Some("\\"));
        assert_eq!(key("é"), None);
        assert_eq!(key(""), None);
    }

    #[test]
    fn accelerators_render_per_platform() {
        assert_eq!(format_accelerator("CommandOrControl+1", true), "⌘1");
        assert_eq!(format_accelerator("CommandOrControl+Shift+T", true), "⌘⇧T");
        assert_eq!(format_accelerator("CommandOrControl+1", false), "Ctrl+1");
        assert_eq!(
            format_accelerator("CommandOrControl+Shift+T", false),
            "Ctrl+Shift+T"
        );
        assert_eq!(format_accelerator("Alt+Return", true), "⌥↵");
    }

    #[test]
    fn conflicts_cover_custom_and_builtin() {
        let conflict = |keys, bindings: &[ShortcutBinding], exclude| {
            find_shortcut_conflict(keys, bindings, exclude).map(|found| match found {
                ShortcutConflict::Custom(binding) => binding.id.clone(),
                ShortcutConflict::Builtin(builtin) => builtin.id.to_string(),
            })
        };
        let bindings = [theme()];
        let keys = "CommandOrControl+Shift+L";
        assert_eq!(
            conflict(keys, &bindings, None).as_deref(),
            Some("theme-toggle")
        );
        assert_eq!(conflict(keys, &bindings, Some("theme-toggle")), None);
        let disabled = ShortcutBinding {
            enabled: false,
            ..theme()
        };
        assert_eq!(conflict(keys, &[disabled], None), None);
        assert_eq!(
            conflict("CommandOrControl+K", &bindings, None).as_deref(),
            Some("builtin-search")
        );
    }

    #[test]
    fn saved_shortcuts_round_trip_in_the_old_app_format() {
        assert_eq!(parse_shortcuts(None), Shortcuts::default());
        assert_eq!(parse_shortcuts(Some("{nope")), Shortcuts::default());
        let saved = Shortcuts::new(vec![theme()]);
        let raw = serde_json::to_string(&saved).unwrap();
        assert_eq!(
            raw,
            r#"{"version":1,"bindings":[{"id":"theme-toggle","keys":"CommandOrControl+Shift+L","action":{"type":"command","command":"toggle-theme"},"enabled":true}]}"#
        );
        assert_eq!(parse_shortcuts(Some(&raw)), saved);
        let bare_list = serde_json::to_string(&saved.bindings).unwrap();
        assert_eq!(parse_shortcuts(Some(&bare_list)), saved);
    }

    #[test]
    fn shortcuts_for_actions_that_are_gone_are_dropped() {
        let saved = json!([
            {"id": "model-neon", "keys": "CommandOrControl+1", "scope": "chat", "action": {"type": "select-model", "model": "neon"}, "enabled": true},
            {"id": "sidebar", "keys": "CommandOrControl+Shift+B", "scope": "global", "action": {"type": "command", "command": "toggle-sidebar"}, "enabled": true},
            {"id": "bogus", "keys": "CommandOrControl+9", "scope": "global", "action": {"type": "bogus"}, "enabled": true},
            {"id": "theme-toggle", "keys": "Mod+Shift+L", "scope": "global", "action": {"type": "command", "command": "toggle-theme"}, "enabled": true}
        ]);
        assert_eq!(sanitize_shortcuts(&saved), [theme()]);
    }
}
