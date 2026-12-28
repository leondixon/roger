#[cfg(target_os = "macos")]
use crate::WindowRole;
use crate::{ShellError, WindowConfig};
#[cfg(target_os = "macos")]
use anyhow::Context;
use anyhow::Result;
use roger_core::ShellAction;
use std::time::Duration;

#[cfg(target_os = "macos")]
pub(crate) fn nsview_from_winit(
    window: &winit::window::Window,
) -> Result<objc2::rc::Retained<objc2_app_kit::NSView>> {
    use objc2::Message;
    use objc2_app_kit::NSView;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let raw = window
        .window_handle()
        .map_err(|e| ShellError::WindowHandle(e.to_string()))?
        .as_raw();

    let RawWindowHandle::AppKit(handle) = raw else {
        return Err(ShellError::UnsupportedWindowHandle.into());
    };

    let ns_view_ptr = handle.ns_view.as_ptr().cast::<NSView>();
    // SAFETY: winit guarantees AppKitWindowHandle::ns_view is a valid live NSView on the main thread.
    let ns_view: &NSView = unsafe { &*ns_view_ptr };
    Ok(ns_view.retain())
}

#[cfg(target_os = "macos")]
pub(crate) fn nswindow_from_winit(
    window: &winit::window::Window,
) -> Result<objc2::rc::Retained<objc2_app_kit::NSWindow>> {
    nsview_from_winit(window)?
        .window()
        .ok_or_else(|| ShellError::MissingNsWindow.into())
}

#[cfg(target_os = "macos")]
fn apply_appearance_and_bg(ns_window: &objc2_app_kit::NSWindow, dark_mode: bool, set_bg: bool) {
    use objc2_app_kit::{
        NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
        NSColor,
    };

    // SAFETY: NSAppearanceNameDarkAqua and NSAppearanceNameAqua are static AppKit constants.
    let appearance_name = unsafe {
        if dark_mode {
            NSAppearanceNameDarkAqua
        } else {
            NSAppearanceNameAqua
        }
    };
    if let Some(appearance) = NSAppearance::appearanceNamed(appearance_name) {
        ns_window.setAppearance(Some(&appearance));
    }

    if set_bg {
        let bg = if dark_mode {
            NSColor::colorWithSRGBRed_green_blue_alpha(
                8.0 / 255.0,
                9.0 / 255.0,
                10.0 / 255.0,
                1.0,
            )
        } else {
            NSColor::colorWithSRGBRed_green_blue_alpha(
                244.0 / 255.0,
                245.0 / 255.0,
                247.0 / 255.0,
                1.0,
            )
        };
        ns_window.setBackgroundColor(Some(&bg));
    }
}

#[cfg(target_os = "macos")]
pub fn configure_macos_window(
    window: &winit::window::Window,
    config: &WindowConfig,
) -> Result<()> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{
        NSColor, NSTitlebarSeparatorStyle, NSToolbar, NSWindowCollectionBehavior,
        NSWindowToolbarStyle,
    };
    use objc2_foundation::NSString;

    let ns_window = nswindow_from_winit(window)?;

    match config.role {
        WindowRole::Main => {
            apply_appearance_and_bg(&ns_window, config.dark_mode, true);
            ns_window.setMovableByWindowBackground(false);
            ns_window.setCollectionBehavior(NSWindowCollectionBehavior::FullScreenPrimary);
            if let Some(mtm) = MainThreadMarker::new() {
                let id = NSString::from_str("roger.main.titlebar");
                let toolbar = NSToolbar::initWithIdentifier(mtm.alloc(), &id);
                ns_window.setToolbar(Some(&toolbar));
                ns_window.setToolbarStyle(NSWindowToolbarStyle::UnifiedCompact);
                ns_window.setTitlebarSeparatorStyle(NSTitlebarSeparatorStyle::None);
            }
            position_traffic_lights_on_nswindow(&ns_window);
        }
        WindowRole::QuickEntry => {
            apply_appearance_and_bg(&ns_window, config.dark_mode, false);
            ns_window.setLevel(3);
            ns_window.setCollectionBehavior(
                NSWindowCollectionBehavior::CanJoinAllSpaces
                    | NSWindowCollectionBehavior::FullScreenAuxiliary,
            );
            let clear = NSColor::clearColor();
            ns_window.setBackgroundColor(Some(&clear));
            ns_window.setOpaque(false);
            ns_window.setHasShadow(true);
        }
    }

    Ok(())
}

#[cfg(target_os = "macos")]
fn position_traffic_lights_on_nswindow(ns_window: &objc2_app_kit::NSWindow) {
    use objc2_app_kit::{NSWindowButton, NSWindowStyleMask};
    use objc2_foundation::NSPoint;

    if ns_window
        .styleMask()
        .contains(NSWindowStyleMask::FullScreen)
    {
        return;
    }

    let buttons = [
        (NSWindowButton::CloseButton, 16.0_f64),
        (NSWindowButton::MiniaturizeButton, 36.0_f64),
        (NSWindowButton::ZoomButton, 56.0_f64),
    ];

    for (kind, target_x) in buttons {
        let Some(btn) = ns_window.standardWindowButton(kind) else {
            continue;
        };
        // SAFETY: `btn` is a live `NSButton` owned by `ns_window` on the main thread.
        let Some(superview) = (unsafe { btn.superview() }) else {
            continue;
        };
        let super_bounds = superview.bounds();
        let frame = btn.frame();
        let target_y = if superview.isFlipped() {
            16.0
        } else {
            (super_bounds.size.height - 16.0 - frame.size.height).max(0.0)
        };
        btn.setFrameOrigin(NSPoint::new(target_x, target_y));
    }
}

#[cfg(target_os = "macos")]
pub fn layout_macos_traffic_lights(window: &winit::window::Window) {
    if let Ok(ns_window) = nswindow_from_winit(window) {
        position_traffic_lights_on_nswindow(&ns_window);
    }
}

#[cfg(target_os = "macos")]
pub fn sync_macos_window_appearance(window: &winit::window::Window, dark_mode: bool) {
    if let Ok(ns_window) = nswindow_from_winit(window) {
        apply_appearance_and_bg(&ns_window, dark_mode, true);
    }
}

#[cfg(target_os = "macos")]
pub fn macos_double_click_interval() -> Duration {
    use objc2_app_kit::NSEvent;

    let secs = NSEvent::doubleClickInterval();
    if secs.is_finite() && secs > 0.05 {
        Duration::from_secs_f64(secs.clamp(0.15, 1.5))
    } else {
        Duration::from_millis(500)
    }
}

#[cfg(target_os = "macos")]
pub fn perform_macos_titlebar_double_click(window: &winit::window::Window) {
    use objc2_app_kit::NSWindowStyleMask;
    use objc2_foundation::{ns_string, NSUserDefaults};

    let Ok(ns_window) = nswindow_from_winit(window) else {
        return;
    };
    if ns_window
        .styleMask()
        .contains(NSWindowStyleMask::FullScreen)
    {
        return;
    }
    let defaults = NSUserDefaults::standardUserDefaults();
    let action = defaults.stringForKey(ns_string!("AppleActionOnDoubleClick"));
    if let Some(action) = action {
        if action.isEqualToString(ns_string!("Minimize")) {
            ns_window.performMiniaturize(None);
            return;
        }
        if action.isEqualToString(ns_string!("None")) {
            return;
        }
    }
    window.set_maximized(!window.is_maximized());
    position_traffic_lights_on_nswindow(&ns_window);
}

#[cfg(target_os = "macos")]
pub fn minimize_macos_window(window: &winit::window::Window) {
    if let Ok(ns_window) = nswindow_from_winit(window) {
        ns_window.performMiniaturize(None);
    }
}

#[cfg(target_os = "macos")]
pub fn toggle_macos_fullscreen(window: &winit::window::Window) {
    if let Ok(ns_window) = nswindow_from_winit(window) {
        ns_window.toggleFullScreen(None);
    }
}

#[cfg(target_os = "macos")]
pub fn hide_macos_application() {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;

    if let Some(mtm) = MainThreadMarker::new() {
        let app = NSApplication::sharedApplication(mtm);
        app.hide(None);
    }
}

/// why: takes focus from whatever app the user is in, so only call it on their request.
#[cfg(target_os = "macos")]
pub fn focus_macos_application() {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;

    if let Some(mtm) = MainThreadMarker::new() {
        // why: the replacement, `activate`, only asks, and macOS refuses it for a hot key.
        #[expect(deprecated, reason = "macOS AppKit compatibility API")]
        NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
    }
}

#[cfg(target_os = "macos")]
pub fn macos_app_is_active() -> bool {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;

    MainThreadMarker::new().is_some_and(|mtm| NSApplication::sharedApplication(mtm).isActive())
}

#[cfg(target_os = "macos")]
pub fn place_quick_entry_window(window: &winit::window::Window) -> Result<()> {
    use crate::quick_entry::quick_entry_frame;
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSEvent, NSScreen};
    use objc2_foundation::{NSPoint, NSRect, NSSize};
    use roger_core::Rect;

    let mtm = MainThreadMarker::new().ok_or(ShellError::NotOnMainThread)?;
    let pointer = NSEvent::mouseLocation();
    let screens = NSScreen::screens(mtm);
    let holds_pointer = |screen: &NSScreen| {
        let f = screen.frame();
        pointer.x >= f.origin.x
            && pointer.x < f.origin.x + f.size.width
            && pointer.y >= f.origin.y
            && pointer.y <= f.origin.y + f.size.height
    };
    let screen = screens
        .iter()
        .find(|screen| holds_pointer(screen))
        .or_else(|| NSScreen::mainScreen(mtm))
        .ok_or(ShellError::Unsupported(
            "showing a window without a display",
        ))?;
    let area = screen.visibleFrame();
    let frame = quick_entry_frame(Rect::new(
        0.0,
        0.0,
        area.size.width as f32,
        area.size.height as f32,
    ));
    // why: AppKit measures from the bottom of the screen.
    let bottom = area.origin.y + area.size.height - f64::from(frame.bottom());
    nswindow_from_winit(window)?.setFrame_display(
        NSRect::new(
            NSPoint::new(area.origin.x + f64::from(frame.x), bottom),
            NSSize::new(frame.width.into(), frame.height.into()),
        ),
        true,
    );
    Ok(())
}

/// why: a build that does not run from an app bundle gets no Dock icon by itself.
#[cfg(target_os = "macos")]
pub fn set_macos_dock_icon() -> Result<()> {
    use objc2::{AnyThread, MainThreadMarker};
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::{NSBundle, NSData};

    if NSBundle::mainBundle().bundleIdentifier().is_some() {
        return Ok(());
    }
    let mtm = MainThreadMarker::new().ok_or(ShellError::NotOnMainThread)?;
    let data = NSData::with_bytes(include_bytes!("../assets/icon-mac.png"));
    let icon = NSImage::initWithData(NSImage::alloc(), &data);
    // SAFETY: the image is a valid icon, or null, which restores the default.
    unsafe { NSApplication::sharedApplication(mtm).setApplicationIconImage(icon.as_deref()) };
    Ok(())
}

#[cfg(target_os = "macos")]
const CORE_EVENT_CLASS: u32 = u32::from_be_bytes(*b"aevt");
#[cfg(target_os = "macos")]
const REOPEN_APPLICATION: u32 = u32::from_be_bytes(*b"rapp");

#[cfg(target_os = "macos")]
pub struct DockClicks {
    _target: objc2::rc::Retained<DockClickTarget>,
}

#[cfg(target_os = "macos")]
objc2::define_class!(
    // SAFETY: NSObject has no subclassing requirements and the class does not implement Drop.
    #[unsafe(super(objc2_foundation::NSObject))]
    #[thread_kind = objc2::MainThreadOnly]
    #[name = "RogerDockClickTarget"]
    #[ivars = Box<dyn Fn()>]
    struct DockClickTarget;

    impl DockClickTarget {
        #[unsafe(method(handleReopen:withReply:))]
        fn handle_reopen(
            &self,
            _event: &objc2_foundation::NSAppleEventDescriptor,
            _reply: &objc2_foundation::NSAppleEventDescriptor,
        ) {
            (objc2::DefinedClass::ivars(self))();
        }
    }
);

#[cfg(target_os = "macos")]
impl DockClicks {
    // why: winit owns the application delegate, where AppKit would report this.
    pub fn watch(on_click: impl Fn() + 'static) -> Result<Self> {
        use objc2::{msg_send, sel, MainThreadMarker, MainThreadOnly};
        use objc2_foundation::NSAppleEventManager;

        let mtm = MainThreadMarker::new().ok_or(ShellError::NotOnMainThread)?;
        let target = DockClickTarget::alloc(mtm).set_ivars(Box::new(on_click));
        // SAFETY: init is NSObject's designated initializer.
        let target: objc2::rc::Retained<DockClickTarget> =
            unsafe { msg_send![super(target), init] };
        let manager = NSAppleEventManager::sharedAppleEventManager();
        // SAFETY: the types match the method, the selector takes the two descriptors that the
        // manager passes, and `drop` removes the handler before the target goes away.
        unsafe {
            let _: () = msg_send![
                &manager,
                setEventHandler: &*target,
                andSelector: sel!(handleReopen:withReply:),
                forEventClass: CORE_EVENT_CLASS,
                andEventID: REOPEN_APPLICATION
            ];
        }
        Ok(Self { _target: target })
    }
}

#[cfg(target_os = "macos")]
impl Drop for DockClicks {
    fn drop(&mut self) {
        let manager = objc2_foundation::NSAppleEventManager::sharedAppleEventManager();
        // SAFETY: the types match the method.
        unsafe {
            let _: () = objc2::msg_send![
                &manager,
                removeEventHandlerForEventClass: CORE_EVENT_CLASS,
                andEventID: REOPEN_APPLICATION
            ];
        }
    }
}

/// why: AppKit reports a swipe to the view under it, and winit's view drops it.
#[cfg(target_os = "macos")]
pub struct Swipes {
    monitor: objc2::rc::Retained<objc2::runtime::AnyObject>,
}

#[cfg(target_os = "macos")]
impl Swipes {
    pub fn watch(on_swipe: impl Fn(ShellAction) + 'static) -> Result<Self> {
        use objc2_app_kit::{NSEvent, NSEventMask};
        use std::ptr::NonNull;

        let handler = block2::RcBlock::new(move |event: NonNull<NSEvent>| {
            // SAFETY: AppKit passes a live event for the length of the call.
            let delta_x = unsafe { event.as_ref() }.deltaX();
            if let Some(action) = swipe_navigation(delta_x) {
                on_swipe(action);
            }
            event.as_ptr()
        });
        // SAFETY: the block returns the event it was given, which stays valid for AppKit.
        let monitor = unsafe {
            NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::Swipe, &handler)
        };
        monitor
            .map(|monitor| Self { monitor })
            .context("macOS refused to report swipes")
    }
}

#[cfg(target_os = "macos")]
impl Drop for Swipes {
    fn drop(&mut self) {
        // SAFETY: `monitor` is what adding the monitor returned, and is removed only here.
        unsafe { objc2_app_kit::NSEvent::removeMonitor(&self.monitor) };
    }
}

#[cfg(not(target_os = "macos"))]
pub struct Swipes;

#[cfg(not(target_os = "macos"))]
impl Swipes {
    pub fn watch(_on_swipe: impl Fn(ShellAction) + 'static) -> Result<Self> {
        Err(ShellError::Unsupported("swiping").into())
    }
}

/// why: AppKit's horizontal delta is positive for a swipe to the left, which goes back.
pub fn swipe_navigation(delta_x: f64) -> Option<ShellAction> {
    if delta_x > 0.0 {
        Some(ShellAction::NavigateBack)
    } else if delta_x < 0.0 {
        Some(ShellAction::NavigateForward)
    } else {
        None
    }
}

#[cfg(not(target_os = "macos"))]
pub struct DockClicks;

#[cfg(not(target_os = "macos"))]
impl DockClicks {
    pub fn watch(_on_click: impl Fn() + 'static) -> Result<Self> {
        Err(ShellError::Unsupported("a dock").into())
    }
}

#[cfg(not(target_os = "macos"))]
pub fn focus_macos_application() {}

#[cfg(not(target_os = "macos"))]
pub fn macos_app_is_active() -> bool {
    true
}

#[cfg(not(target_os = "macos"))]
pub fn place_quick_entry_window(_window: &winit::window::Window) -> Result<()> {
    Err(ShellError::Unsupported("the quick-entry window").into())
}

#[cfg(not(target_os = "macos"))]
pub fn set_macos_dock_icon() -> Result<()> {
    Err(ShellError::Unsupported("a dock icon").into())
}

#[cfg(not(target_os = "macos"))]
pub fn configure_macos_window(
    _window: &winit::window::Window,
    _config: &WindowConfig,
) -> Result<()> {
    Ok(())
}

#[cfg(not(target_os = "macos"))]
pub fn layout_macos_traffic_lights(_window: &winit::window::Window) {}

#[cfg(not(target_os = "macos"))]
pub fn sync_macos_window_appearance(_window: &winit::window::Window, _dark_mode: bool) {}

#[cfg(not(target_os = "macos"))]
pub fn macos_double_click_interval() -> Duration {
    Duration::from_millis(500)
}

#[cfg(not(target_os = "macos"))]
pub fn perform_macos_titlebar_double_click(window: &winit::window::Window) {
    window.set_maximized(!window.is_maximized());
}

#[cfg(not(target_os = "macos"))]
pub fn minimize_macos_window(window: &winit::window::Window) {
    window.set_minimized(true);
}

#[cfg(not(target_os = "macos"))]
pub fn toggle_macos_fullscreen(window: &winit::window::Window) {
    let next = if window.fullscreen().is_some() {
        None
    } else {
        Some(winit::window::Fullscreen::Borderless(None))
    };
    window.set_fullscreen(next);
}

#[cfg(not(target_os = "macos"))]
pub fn hide_macos_application() {}
