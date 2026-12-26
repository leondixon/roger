use crate::shortcut::Accelerator;
use anyhow::Result;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuCommand {
    CheckForUpdates,
    Setup,
    Settings,
    Quit,
    NewRequest,
    NewWindow,
    Close,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    PasteAndMatchStyle,
    Delete,
    SelectAll,
    Search,
    ToggleThreads,
    StopReply,
    Reload,
    ActualSize,
    ZoomIn,
    ZoomOut,
    ToggleFullscreen,
    KeyboardShortcuts,
    OpenLink,
    CopyLink,
    Correct(u8),
    LearnSpelling,
}

impl MenuCommand {
    fn responder_action(self) -> Option<&'static std::ffi::CStr> {
        match self {
            Self::Undo => Some(c"undo:"),
            Self::Redo => Some(c"redo:"),
            Self::Cut => Some(c"cut:"),
            Self::Copy => Some(c"copy:"),
            Self::Paste => Some(c"paste:"),
            Self::PasteAndMatchStyle => Some(c"pasteAsPlainText:"),
            Self::Delete => Some(c"delete:"),
            Self::SelectAll => Some(c"selectAll:"),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemItem {
    About,
    Services,
    Hide,
    HideOthers,
    ShowAll,
    Minimize,
    Zoom,
    BringAllToFront,
}

impl SystemItem {
    fn action(self) -> Option<&'static std::ffi::CStr> {
        match self {
            Self::About => Some(c"orderFrontStandardAboutPanel:"),
            Self::Services => None,
            Self::Hide => Some(c"hide:"),
            Self::HideOthers => Some(c"hideOtherApplications:"),
            Self::ShowAll => Some(c"unhideAllApplications:"),
            Self::Minimize => Some(c"performMiniaturize:"),
            Self::Zoom => Some(c"performZoom:"),
            Self::BringAllToFront => Some(c"arrangeInFront:"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuItem {
    Separator,
    Command {
        label: String,
        command: MenuCommand,
        accelerator: Option<Accelerator>,
        enabled: bool,
    },
    System {
        label: String,
        item: SystemItem,
        accelerator: Option<Accelerator>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Menu {
    pub title: String,
    pub items: Vec<MenuItem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AppMenuOptions {
    pub can_update: bool,
    pub is_dev: bool,
}

pub fn application_menu(
    options: AppMenuOptions,
    is_supported: impl Fn(MenuCommand) -> bool,
) -> Result<Vec<Menu>> {
    let accelerator = |keys: &str| -> Result<Option<Accelerator>> {
        if keys.is_empty() {
            return Ok(None);
        }
        Accelerator::parse(keys).map(Some)
    };
    let command = |label: &str, keys: &str, command| -> Result<MenuItem> {
        Ok(MenuItem::Command {
            label: label.to_string(),
            command,
            accelerator: accelerator(keys)?,
            enabled: is_supported(command),
        })
    };
    let system = |label: &str, keys: &str, item| -> Result<MenuItem> {
        Ok(MenuItem::System {
            label: label.to_string(),
            item,
            accelerator: accelerator(keys)?,
        })
    };
    let menu = |title: &str, items| Menu {
        title: title.to_string(),
        items,
    };
    use MenuCommand as C;
    use MenuItem::Separator;

    let mut app = vec![system("About Roger", "", SystemItem::About)?];
    if options.can_update {
        app.push(command("Check for Updates…", "", C::CheckForUpdates)?);
    }
    app.extend([
        command("Setup…", "", C::Setup)?,
        Separator,
        command("Settings…", "Cmd+,", C::Settings)?,
        Separator,
        system("Services", "", SystemItem::Services)?,
        Separator,
        system("Hide Roger", "Cmd+H", SystemItem::Hide)?,
        system("Hide Others", "Alt+Cmd+H", SystemItem::HideOthers)?,
        system("Show All", "", SystemItem::ShowAll)?,
        Separator,
        command("Quit Roger", "Cmd+Q", C::Quit)?,
    ]);

    let mut view = vec![
        command("Toggle Threads", "Cmd+\\", C::ToggleThreads)?,
        command("Stop Roger’s Reply", "Cmd+.", C::StopReply)?,
        Separator,
    ];
    if options.is_dev {
        view.extend([command("Reload", "Cmd+R", C::Reload)?, Separator]);
    }
    view.extend([
        command("Actual Size", "Cmd+0", C::ActualSize)?,
        command("Zoom In", "Cmd+Plus", C::ZoomIn)?,
        command("Zoom Out", "Cmd+-", C::ZoomOut)?,
        Separator,
        command("Toggle Full Screen", "Ctrl+Cmd+F", C::ToggleFullscreen)?,
    ]);

    Ok(vec![
        menu("Roger", app),
        menu(
            "File",
            vec![
                command("New Request", "Cmd+N", C::NewRequest)?,
                command("New Window", "Cmd+Shift+N", C::NewWindow)?,
                Separator,
                command("Close Window", "Cmd+W", C::Close)?,
            ],
        ),
        menu(
            "Edit",
            vec![
                command("Undo", "Cmd+Z", C::Undo)?,
                command("Redo", "Shift+Cmd+Z", C::Redo)?,
                Separator,
                command("Cut", "Cmd+X", C::Cut)?,
                command("Copy", "Cmd+C", C::Copy)?,
                command("Paste", "Cmd+V", C::Paste)?,
                command(
                    "Paste and Match Style",
                    "Shift+Alt+Cmd+V",
                    C::PasteAndMatchStyle,
                )?,
                command("Delete", "", C::Delete)?,
                command("Select All", "Cmd+A", C::SelectAll)?,
                Separator,
                command("Search…", "Cmd+K", C::Search)?,
            ],
        ),
        menu("View", view),
        menu(
            "Window",
            vec![
                system("Minimize", "Cmd+M", SystemItem::Minimize)?,
                system("Zoom", "", SystemItem::Zoom)?,
                Separator,
                system("Bring All to Front", "", SystemItem::BringAllToFront)?,
            ],
        ),
        menu(
            "Help",
            vec![command("Keyboard Shortcuts", "", C::KeyboardShortcuts)?],
        ),
    ])
}

pub const KEYBOARD_SHORTCUTS: &str = "⌘N — New Request
⌘Shift+N — New Window
⌘K — Search & Commands
⌘, — Settings
⌘\\ — Toggle Threads
⇧⌘\\ — Toggle Linear Issues
⌘. — Stop Roger’s Reply";

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ContextTarget {
    pub is_editable: bool,
    /// why: `Some` only over a misspelled word, and empty when the system has nothing to offer.
    pub guesses: Option<Vec<String>>,
    pub can_undo: bool,
    pub can_redo: bool,
    pub has_selection: bool,
    pub can_paste: bool,
    pub can_select_all: bool,
    pub link: Option<String>,
}

pub fn context_menu(target: &ContextTarget) -> Vec<MenuItem> {
    let item = |label: &str, command, enabled| MenuItem::Command {
        label: label.to_string(),
        command,
        accelerator: None,
        enabled,
    };
    use MenuCommand as C;
    if target.is_editable {
        let mut items = Vec::new();
        if let Some(guesses) = &target.guesses {
            let offered = guesses.iter().zip(0..);
            items.extend(offered.map(|(guess, index)| item(guess, C::Correct(index), true)));
            if guesses.is_empty() {
                items.push(item("No Guesses Found", C::Correct(0), false));
            }
            items.push(MenuItem::Separator);
            items.push(item("Learn Spelling", C::LearnSpelling, true));
            items.push(MenuItem::Separator);
        }
        items.extend([
            item("Undo", C::Undo, target.can_undo),
            item("Redo", C::Redo, target.can_redo),
            MenuItem::Separator,
            item("Cut", C::Cut, target.has_selection),
            item("Copy", C::Copy, target.has_selection),
            item("Paste", C::Paste, target.can_paste),
            item("Delete", C::Delete, target.has_selection),
            MenuItem::Separator,
            item("Select All", C::SelectAll, target.can_select_all),
        ]);
        return items;
    }
    let mut items = Vec::new();
    if target.has_selection {
        items.push(item("Copy", C::Copy, true));
    }
    let has_link = target
        .link
        .as_deref()
        .is_some_and(crate::url_policy::is_allowed_external_url);
    if has_link {
        if !items.is_empty() {
            items.push(MenuItem::Separator);
        }
        items.push(item("Open Link in Browser", C::OpenLink, true));
        items.push(item("Copy Link Address", C::CopyLink, true));
    }
    items
}

#[cfg(target_os = "macos")]
pub use macos::{show_context_menu, AppMenu};

#[cfg(target_os = "macos")]
mod macos {
    use super::*;
    use crate::macos::nsview_from_winit;
    use crate::ShellError;
    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Bool, Sel};
    use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::{NSApplication, NSEventModifierFlags, NSMenu, NSMenuItem};
    use objc2_foundation::{NSObject, NSPoint, NSRunLoop, NSString};
    use roger_core::Point;
    use std::cell::Cell;

    type OnCommand = Box<dyn Fn(MenuCommand)>;

    struct TargetIvars {
        commands: Vec<(MenuCommand, Cell<bool>)>,
        on_command: OnCommand,
    }

    define_class!(
        // SAFETY: NSObject has no subclassing requirements and the class does not implement Drop.
        #[unsafe(super(NSObject))]
        #[thread_kind = MainThreadOnly]
        #[name = "RogerMenuTarget"]
        #[ivars = TargetIvars]
        struct MenuTarget;

        impl MenuTarget {
            #[unsafe(method(performCommand:))]
            fn perform_command(&self, sender: &NSMenuItem) {
                let Some((command, _)) = self.command(sender) else {
                    return;
                };
                let app = NSApplication::sharedApplication(self.mtm());
                if let Some(action) = native_editing_action(command, &app) {
                    // SAFETY: editing actions take the sender as their only argument.
                    unsafe { app.sendAction_to_from(action, None, Some(sender.as_ref())) };
                    return;
                }
                (self.ivars().on_command)(command);
            }

            #[unsafe(method(validateMenuItem:))]
            fn validate(&self, item: &NSMenuItem) -> Bool {
                Bool::new(self.is_enabled(item))
            }
        }
    );

    impl MenuTarget {
        fn command(&self, item: &NSMenuItem) -> Option<(MenuCommand, bool)> {
            let tag = usize::try_from(item.tag()).ok()?;
            let (command, enabled) = self.ivars().commands.get(tag)?;
            Some((*command, enabled.get()))
        }

        fn is_enabled(&self, item: &NSMenuItem) -> bool {
            let Some((command, enabled)) = self.command(item) else {
                return false;
            };
            let app = NSApplication::sharedApplication(self.mtm());
            match native_editing_action(command, &app) {
                // SAFETY: the lookup only asks who would handle the action.
                Some(action) => unsafe {
                    app.targetForAction_to_from(action, None, Some(item.as_ref()))
                }
                .is_some(),
                None => enabled,
            }
        }
    }

    /// why: AppKit edits pages and dialogs; the app only the canvas, which is the content view.
    fn native_editing_action(command: MenuCommand, app: &NSApplication) -> Option<Sel> {
        let action = command.responder_action()?;
        let window = app.keyWindow()?;
        let is_on_canvas = window
            .firstResponder()
            .zip(window.contentView())
            .is_none_or(|(responder, canvas)| std::ptr::addr_eq(&*responder, &*canvas));
        (!is_on_canvas).then(|| Sel::register(action))
    }

    /// why: AppKit does not retain menu targets, so keep this while the menu is installed.
    pub struct AppMenu {
        target: Retained<MenuTarget>,
    }

    impl AppMenu {
        /// why: `on_command` runs on the main thread, outside winit's handlers.
        pub fn install(menus: &[Menu], on_command: impl Fn(MenuCommand) + 'static) -> Result<Self> {
            let mtm = MainThreadMarker::new().ok_or(ShellError::NotOnMainThread)?;
            let app = NSApplication::sharedApplication(mtm);
            let items: Vec<&MenuItem> = menus.iter().flat_map(|menu| &menu.items).collect();
            let target = menu_target(&items, Box::new(on_command), mtm);
            let bar = NSMenu::new(mtm);
            let mut next_tag = 0;
            for menu in menus {
                let title = NSString::from_str(&menu.title);
                let submenu = NSMenu::initWithTitle(mtm.alloc(), &title);
                submenu.setAutoenablesItems(true);
                for item in &menu.items {
                    let native = native_item(item, &target, &mut next_tag, mtm)?;
                    submenu.addItem(&native);
                }
                let holder = NSMenuItem::new(mtm);
                holder.setSubmenu(Some(&submenu));
                bar.addItem(&holder);
                match menu.title.as_str() {
                    "Window" => app.setWindowsMenu(Some(&submenu)),
                    "Help" => app.setHelpMenu(Some(&submenu)),
                    _ => {}
                }
            }
            app.setMainMenu(Some(&bar));
            Ok(Self { target })
        }

        /// why: macOS asks on menu open or shortcut use; disabled shortcuts arrive as key presses.
        pub fn set_enabled(&self, is_enabled: impl Fn(MenuCommand) -> Option<bool>) {
            for (command, enabled) in &self.target.ivars().commands {
                enabled.set(is_enabled(*command).unwrap_or(enabled.get()));
            }
        }
    }

    /// why: the menu opens after this event; `on_close` runs once it is gone, after commands.
    pub fn show_context_menu(
        window: &winit::window::Window,
        position: Point,
        items: &[MenuItem],
        on_command: impl Fn(MenuCommand) + 'static,
        on_close: impl Fn() + 'static,
    ) -> Result<()> {
        let mtm = MainThreadMarker::new().ok_or(ShellError::NotOnMainThread)?;
        let view = nsview_from_winit(window)?;
        let target = menu_target(&items.iter().collect::<Vec<_>>(), Box::new(on_command), mtm);
        let menu = NSMenu::new(mtm);
        menu.setAutoenablesItems(false);
        let mut next_tag = 0;
        for item in items {
            let native = native_item(item, &target, &mut next_tag, mtm)?;
            menu.addItem(&native);
        }
        let y = if view.isFlipped() {
            f64::from(position.y)
        } else {
            view.bounds().size.height - f64::from(position.y)
        };
        let at = NSPoint::new(position.x.into(), y);
        // why: an open menu runs its own event loop, and winit panics when an event arrives while
        // it is still handling the click that opened the menu.
        let open = RcBlock::new(move || {
            let _target = &target;
            menu.popUpMenuPositioningItem_atLocation_inView(None, at, Some(&view));
            on_close();
        });
        // SAFETY: the block runs on the main run loop, which is the thread that created it.
        unsafe { NSRunLoop::mainRunLoop().performBlock(&open) };
        Ok(())
    }

    fn menu_target(
        items: &[&MenuItem],
        on_command: OnCommand,
        mtm: MainThreadMarker,
    ) -> Retained<MenuTarget> {
        let commands = items
            .iter()
            .filter_map(|item| match item {
                MenuItem::Command {
                    command, enabled, ..
                } => Some((*command, Cell::new(*enabled))),
                _ => None,
            })
            .collect();
        let this = MenuTarget::alloc(mtm).set_ivars(TargetIvars {
            commands,
            on_command,
        });
        // SAFETY: init is NSObject's designated initializer.
        unsafe { msg_send![super(this), init] }
    }

    fn native_item(
        item: &MenuItem,
        target: &MenuTarget,
        next_tag: &mut isize,
        mtm: MainThreadMarker,
    ) -> Result<Retained<NSMenuItem>> {
        let (label, action, accelerator) = match item {
            MenuItem::Separator => return Ok(NSMenuItem::separatorItem(mtm)),
            MenuItem::Command {
                label, accelerator, ..
            } => (label, Some(sel!(performCommand:)), accelerator),
            MenuItem::System {
                label,
                item,
                accelerator,
            } => (label, item.action().map(Sel::register), accelerator),
        };
        let key = accelerator.map_or(String::new(), |a| a.key.character.to_string());
        // SAFETY: the selectors take the sender as their only argument.
        let native = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                mtm.alloc(),
                &NSString::from_str(label),
                action,
                &NSString::from_str(&key),
            )
        };
        if let Some(accelerator) = accelerator {
            native.setKeyEquivalentModifierMask(modifier_mask(accelerator));
        }
        match item {
            MenuItem::Command { enabled, .. } => {
                let target: &AnyObject = target.as_ref();
                // SAFETY: the caller keeps the target alive for as long as the menu.
                unsafe { native.setTarget(Some(target)) };
                native.setTag(*next_tag);
                native.setEnabled(*enabled);
                *next_tag += 1;
            }
            MenuItem::System {
                item: SystemItem::Services,
                ..
            } => {
                let services = NSMenu::new(mtm);
                native.setSubmenu(Some(&services));
                NSApplication::sharedApplication(mtm).setServicesMenu(Some(&services));
            }
            _ => {}
        }
        Ok(native)
    }

    fn modifier_mask(accelerator: &Accelerator) -> NSEventModifierFlags {
        let m = accelerator.modifiers;
        [
            (m.cmd, NSEventModifierFlags::Command),
            (m.shift, NSEventModifierFlags::Shift),
            (m.alt, NSEventModifierFlags::Option),
            (m.ctrl, NSEventModifierFlags::Control),
        ]
        .into_iter()
        .filter_map(|(is_set, flag)| is_set.then_some(flag))
        .fold(NSEventModifierFlags::empty(), |all, flag| all | flag)
    }
}

#[cfg(not(target_os = "macos"))]
pub struct AppMenu;

#[cfg(not(target_os = "macos"))]
impl AppMenu {
    pub fn install(_menus: &[Menu], _on_command: impl Fn(MenuCommand) + 'static) -> Result<Self> {
        Err(crate::ShellError::Unsupported("the application menu").into())
    }

    pub fn set_enabled(&self, _is_enabled: impl Fn(MenuCommand) -> Option<bool>) {}
}

#[cfg(not(target_os = "macos"))]
pub fn show_context_menu(
    _window: &winit::window::Window,
    _position: roger_core::Point,
    _items: &[MenuItem],
    _on_command: impl Fn(MenuCommand) + 'static,
    _on_close: impl Fn() + 'static,
) -> Result<()> {
    Err(crate::ShellError::Unsupported("context menus").into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(items: &[MenuItem]) -> Vec<String> {
        items
            .iter()
            .map(|item| match item {
                MenuItem::Separator => "-".to_string(),
                MenuItem::Command { label, enabled, .. } if !enabled => format!("({label})"),
                MenuItem::Command { label, .. } | MenuItem::System { label, .. } => label.clone(),
            })
            .collect()
    }

    #[test]
    fn the_menu_bar_has_electrons_items_in_order() {
        let options = AppMenuOptions {
            can_update: true,
            is_dev: false,
        };
        let menus = application_menu(options, |c| c != MenuCommand::Search).unwrap();
        let titles: Vec<_> = menus.iter().map(|m| m.title.as_str()).collect();
        assert_eq!(titles, ["Roger", "File", "Edit", "View", "Window", "Help"]);
        assert_eq!(
            labels(&menus[0].items)[..5],
            [
                "About Roger",
                "Check for Updates…",
                "Setup…",
                "-",
                "Settings…"
            ]
        );
        assert_eq!(labels(&menus[2].items).last().unwrap(), "(Search…)");
        assert_eq!(
            labels(&menus[3].items),
            [
                "Toggle Threads",
                "Stop Roger’s Reply",
                "-",
                "Actual Size",
                "Zoom In",
                "Zoom Out",
                "-",
                "Toggle Full Screen"
            ]
        );
    }

    #[test]
    fn no_two_items_share_an_accelerator() {
        let options = AppMenuOptions {
            can_update: true,
            is_dev: true,
        };
        let mut seen: Vec<Accelerator> = Vec::new();
        for item in application_menu(options, |_| true)
            .unwrap()
            .into_iter()
            .flat_map(|menu| menu.items)
        {
            let (MenuItem::Command { accelerator, .. } | MenuItem::System { accelerator, .. }) =
                item
            else {
                continue;
            };
            if let Some(accelerator) = accelerator {
                assert!(!seen.contains(&accelerator), "{accelerator:?}");
                seen.push(accelerator);
            }
        }
    }

    #[test]
    fn a_misspelled_word_offers_the_systems_guesses() {
        let menu = |guesses: &[&str]| {
            labels(&context_menu(&ContextTarget {
                is_editable: true,
                guesses: Some(guesses.iter().map(|g| g.to_string()).collect()),
                ..Default::default()
            }))
        };
        assert_eq!(
            menu(&["hello", "help"])[..5],
            ["hello", "help", "-", "Learn Spelling", "-"]
        );
        assert_eq!(menu(&[])[..3], ["(No Guesses Found)", "-", "Learn Spelling"]);
    }

    #[test]
    fn context_menus_fit_what_was_clicked() {
        assert!(context_menu(&ContextTarget::default()).is_empty());
        let input = ContextTarget {
            is_editable: true,
            can_paste: true,
            ..Default::default()
        };
        assert_eq!(
            labels(&context_menu(&input)),
            [
                "(Undo)",
                "(Redo)",
                "-",
                "(Cut)",
                "(Copy)",
                "Paste",
                "(Delete)",
                "-",
                "(Select All)"
            ]
        );
        let link = |link: &str| {
            labels(&context_menu(&ContextTarget {
                has_selection: true,
                link: Some(link.into()),
                ..Default::default()
            }))
        };
        assert_eq!(
            link("https://a.b"),
            ["Copy", "-", "Open Link in Browser", "Copy Link Address"]
        );
        assert_eq!(link("file:///etc/passwd"), ["Copy"]);
    }
}
