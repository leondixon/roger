//! System dialogs. Each one returns at once and calls `on_done` when the user answers.
//!
//! why: a dialog that blocks would run a nested event loop, and winit panics when an event arrives
//! while it is still handling another.

use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageBox {
    pub is_error: bool,
    pub title: String,
    pub detail: String,
    /// The first button is the default. Escape chooses the last.
    pub buttons: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveSuggestion {
    pub directory: Option<PathBuf>,
    pub filename: String,
}

#[cfg(target_os = "macos")]
pub use macos::{pick_directory, pick_files, pick_save_path, show_message};
#[cfg(not(target_os = "macos"))]
pub use unsupported::{pick_directory, pick_files, pick_save_path, show_message};

#[cfg(target_os = "macos")]
mod macos {
    use super::{MessageBox, SaveSuggestion};
    use crate::macos::nswindow_from_winit;
    use crate::ShellError;
    use anyhow::Result;
    use block2::RcBlock;
    use objc2::MainThreadMarker;
    use objc2_app_kit::{
        NSAlert, NSAlertFirstButtonReturn, NSAlertStyle, NSModalResponse, NSModalResponseOK,
        NSOpenPanel, NSSavePanel,
    };
    use objc2_foundation::{NSString, NSURL};
    use std::cell::Cell;
    use std::path::PathBuf;
    use winit::window::Window;

    pub fn pick_files(window: &Window, on_done: impl FnOnce(Vec<PathBuf>) + 'static) -> Result<()> {
        let panel = open_panel()?;
        panel.setCanChooseFiles(true);
        panel.setAllowsMultipleSelection(true);
        show_open_panel(window, panel, on_done)
    }

    pub fn pick_directory(
        window: &Window,
        on_done: impl FnOnce(Option<PathBuf>) + 'static,
    ) -> Result<()> {
        let panel = open_panel()?;
        panel.setCanChooseFiles(false);
        panel.setCanChooseDirectories(true);
        panel.setCanCreateDirectories(true);
        show_open_panel(window, panel, |paths| on_done(paths.into_iter().next()))
    }

    pub fn pick_save_path(
        window: &Window,
        suggestion: &SaveSuggestion,
        on_done: impl FnOnce(Option<PathBuf>) + 'static,
    ) -> Result<()> {
        let mtm = MainThreadMarker::new().ok_or(ShellError::NotOnMainThread)?;
        let panel = NSSavePanel::savePanel(mtm);
        panel.setNameFieldStringValue(&NSString::from_str(&suggestion.filename));
        if let Some(directory) = &suggestion.directory {
            panel.setDirectoryURL(Some(&NSURL::fileURLWithPath(&NSString::from_str(
                &directory.to_string_lossy(),
            ))));
        }
        let shown = panel.clone();
        let handler = once(move |response| {
            on_done(
                (response == NSModalResponseOK)
                    .then(|| shown.URL().and_then(|url| path_of(&url)))
                    .flatten(),
            );
        });
        panel.beginSheetModalForWindow_completionHandler(&*nswindow_from_winit(window)?, &handler);
        Ok(())
    }

    /// Calls `on_done` with the index of the chosen button.
    pub fn show_message(
        window: &Window,
        message: &MessageBox,
        on_done: impl FnOnce(usize) + 'static,
    ) -> Result<()> {
        let mtm = MainThreadMarker::new().ok_or(ShellError::NotOnMainThread)?;
        let alert = NSAlert::new(mtm);
        alert.setAlertStyle(if message.is_error {
            NSAlertStyle::Critical
        } else {
            NSAlertStyle::Informational
        });
        alert.setMessageText(&NSString::from_str(&message.title));
        alert.setInformativeText(&NSString::from_str(&message.detail));
        let last = message.buttons.len().saturating_sub(1);
        for (index, label) in message.buttons.iter().enumerate() {
            let button = alert.addButtonWithTitle(&NSString::from_str(label));
            if index == last && index > 0 {
                button.setKeyEquivalent(&NSString::from_str("\u{1b}"));
            }
        }
        let handler = once(move |response| {
            on_done((response - NSAlertFirstButtonReturn).clamp(0, last as isize) as usize);
        });
        alert.beginSheetModalForWindow_completionHandler(
            &*nswindow_from_winit(window)?,
            Some(&handler),
        );
        Ok(())
    }

    fn open_panel() -> Result<objc2::rc::Retained<NSOpenPanel>> {
        let mtm = MainThreadMarker::new().ok_or(ShellError::NotOnMainThread)?;
        Ok(NSOpenPanel::openPanel(mtm))
    }

    fn show_open_panel(
        window: &Window,
        panel: objc2::rc::Retained<NSOpenPanel>,
        on_done: impl FnOnce(Vec<PathBuf>) + 'static,
    ) -> Result<()> {
        let shown = panel.clone();
        let handler = once(move |response| {
            let paths = if response == NSModalResponseOK {
                shown
                    .URLs()
                    .iter()
                    .filter_map(|url| path_of(&url))
                    .collect()
            } else {
                Vec::new()
            };
            on_done(paths);
        });
        panel.beginSheetModalForWindow_completionHandler(&*nswindow_from_winit(window)?, &handler);
        Ok(())
    }

    fn once(on_done: impl FnOnce(NSModalResponse) + 'static) -> RcBlock<dyn Fn(NSModalResponse)> {
        let on_done = Cell::new(Some(on_done));
        RcBlock::new(move |response| {
            if let Some(on_done) = on_done.take() {
                on_done(response);
            }
        })
    }

    fn path_of(url: &NSURL) -> Option<PathBuf> {
        url.path().map(|path| PathBuf::from(path.to_string()))
    }
}

#[cfg(not(target_os = "macos"))]
mod unsupported {
    use super::{MessageBox, SaveSuggestion};
    use crate::ShellError;
    use anyhow::Result;
    use std::path::PathBuf;
    use winit::window::Window;

    pub fn pick_files(_: &Window, _: impl FnOnce(Vec<PathBuf>) + 'static) -> Result<()> {
        Err(ShellError::Unsupported("file dialogs").into())
    }

    pub fn pick_directory(_: &Window, _: impl FnOnce(Option<PathBuf>) + 'static) -> Result<()> {
        Err(ShellError::Unsupported("file dialogs").into())
    }

    pub fn pick_save_path(
        _: &Window,
        _: &SaveSuggestion,
        _: impl FnOnce(Option<PathBuf>) + 'static,
    ) -> Result<()> {
        Err(ShellError::Unsupported("file dialogs").into())
    }

    pub fn show_message(_: &Window, _: &MessageBox, _: impl FnOnce(usize) + 'static) -> Result<()> {
        Err(ShellError::Unsupported("message boxes").into())
    }
}
