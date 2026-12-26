use roger_core::Point;

/// Where the pointer is, in window coordinates.
///
/// why: winit reports no pointer movement while files are dragged in from another application.
#[cfg(target_os = "macos")]
pub fn pointer_in_window(window: &winit::window::Window) -> Option<Point> {
    let ns_window = crate::macos::nswindow_from_winit(window).ok()?;
    let at = ns_window.mouseLocationOutsideOfEventStream();
    let height = ns_window.contentView()?.frame().size.height;
    Some(Point::new(at.x as f32, (height - at.y) as f32))
}

#[cfg(not(target_os = "macos"))]
pub fn pointer_in_window(_window: &winit::window::Window) -> Option<Point> {
    None
}

#[cfg(target_os = "macos")]
pub fn prefers_reduced_motion() -> bool {
    objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

#[cfg(not(target_os = "macos"))]
pub fn prefers_reduced_motion() -> bool {
    false
}
