use crate::{ShellError, WindowConfig, WindowRole};
use anyhow::Result;

#[cfg(target_os = "macos")]
pub fn configure_macos_window(
    window: &winit::window::Window,
    config: &WindowConfig,
) -> Result<()> {
    use objc2_app_kit::{
        NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
        NSColor, NSView, NSWindowCollectionBehavior,
    };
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
    let ns_window = ns_view.window().ok_or(ShellError::MissingNsWindow)?;

    // SAFETY: NSAppearanceNameDarkAqua and NSAppearanceNameAqua are static AppKit constants.
    let appearance_name = unsafe {
        if config.dark_mode {
            NSAppearanceNameDarkAqua
        } else {
            NSAppearanceNameAqua
        }
    };
    if let Some(appearance) = NSAppearance::appearanceNamed(appearance_name) {
        ns_window.setAppearance(Some(&appearance));
    }

    match config.role {
        WindowRole::Main => {
            use objc2::MainThreadMarker;
            use objc2_app_kit::{NSTitlebarSeparatorStyle, NSToolbar, NSWindowToolbarStyle};
            use objc2_foundation::NSString;

            let bg = if config.dark_mode {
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
            ns_window.setMovableByWindowBackground(false);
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
    use objc2_app_kit::NSWindowButton;
    use objc2_foundation::NSPoint;

    let buttons = [
        (NSWindowButton::CloseButton, 16.0_f64),
        (NSWindowButton::MiniaturizeButton, 36.0_f64),
        (NSWindowButton::ZoomButton, 56.0_f64),
    ];

    for (kind, target_x) in buttons {
        let Some(btn) = ns_window.standardWindowButton(kind) else {
            continue;
        };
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
    use objc2_app_kit::NSView;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let Ok(raw) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = raw.as_raw() else {
        return;
    };
    let ns_view_ptr = handle.ns_view.as_ptr().cast::<NSView>();
    // SAFETY: winit guarantees AppKitWindowHandle::ns_view is a valid live NSView on the main thread.
    let ns_view: &NSView = unsafe { &*ns_view_ptr };
    if let Some(ns_window) = ns_view.window() {
        position_traffic_lights_on_nswindow(&ns_window);
    }
}

#[cfg(not(target_os = "macos"))]
pub fn layout_macos_traffic_lights(_window: &winit::window::Window) {}

#[cfg(not(target_os = "macos"))]
pub fn configure_macos_window(
    _window: &winit::window::Window,
    _config: &WindowConfig,
) -> Result<()> {
    Ok(())
}
