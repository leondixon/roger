//! Pictures and files on the clipboard. Text stays with [`ClipboardBridge`](crate::ClipboardBridge).

use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Paste {
    Files(Vec<PathBuf>),
    /// PNG data.
    Image(Vec<u8>),
    Text(String),
    Empty,
}

#[cfg(target_os = "macos")]
pub(crate) use macos::png_from_image;
#[cfg(target_os = "macos")]
pub use macos::{read_paste, write_image};
#[cfg(not(target_os = "macos"))]
pub use unsupported::{read_paste, write_image};

#[cfg(target_os = "macos")]
mod macos {
    use super::Paste;
    use anyhow::{anyhow, bail, Result};
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, ProtocolObject};
    use objc2::{AnyThread, ClassType};
    use objc2_app_kit::{
        NSBitmapImageFileType, NSBitmapImageRep, NSImage, NSPasteboard, NSPasteboardTypePNG,
        NSPasteboardTypeString, NSPasteboardTypeTIFF, NSPasteboardURLReadingFileURLsOnlyKey,
    };
    use objc2_foundation::{NSArray, NSData, NSDictionary, NSNumber, NSURL};
    use std::path::PathBuf;

    /// Files win over pictures and pictures over text, because Finder and browsers put a name or
    /// an address beside them.
    pub fn read_paste() -> Result<Paste> {
        read_from(&NSPasteboard::generalPasteboard())
    }

    /// Accepts any picture format macOS can decode.
    pub fn write_image(data: &[u8]) -> Result<()> {
        write_to(&NSPasteboard::generalPasteboard(), data)
    }

    fn read_from(pasteboard: &NSPasteboard) -> Result<Paste> {
        let files = file_paths(pasteboard);
        if !files.is_empty() {
            return Ok(Paste::Files(files));
        }
        // SAFETY: the pasteboard types are constant AppKit strings.
        let (png, tiff, string) = unsafe {
            (
                NSPasteboardTypePNG,
                NSPasteboardTypeTIFF,
                NSPasteboardTypeString,
            )
        };
        if let Some(png) = pasteboard.dataForType(png) {
            return Ok(Paste::Image(png.to_vec()));
        }
        if let Some(tiff) = pasteboard.dataForType(tiff) {
            return Ok(Paste::Image(png_from_tiff(&tiff)?));
        }
        Ok(match pasteboard.stringForType(string) {
            Some(text) if !text.is_empty() => Paste::Text(text.to_string()),
            _ => Paste::Empty,
        })
    }

    fn file_paths(pasteboard: &NSPasteboard) -> Vec<PathBuf> {
        let classes: Retained<NSArray<AnyClass>> = NSArray::from_slice(&[NSURL::class()]);
        // SAFETY: the option takes a boolean number, and only NSURL objects are requested.
        let found = unsafe {
            let options = NSDictionary::from_slices(
                &[NSPasteboardURLReadingFileURLsOnlyKey],
                &[NSNumber::new_bool(true).as_ref()],
            );
            pasteboard.readObjectsForClasses_options(&classes, Some(&options))
        };
        found
            .into_iter()
            .flatten()
            .filter_map(|object| object.downcast::<NSURL>().ok())
            .filter_map(|url| url.path())
            .map(|path| PathBuf::from(path.to_string()))
            .collect()
    }

    fn write_to(pasteboard: &NSPasteboard, data: &[u8]) -> Result<()> {
        let image = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(data))
            .ok_or_else(|| anyhow!("Unsupported or invalid image data"))?;
        pasteboard.clearContents();
        let objects = NSArray::from_retained_slice(&[ProtocolObject::from_retained(image)]);
        if !pasteboard.writeObjects(&objects) {
            bail!("the clipboard did not accept the picture");
        }
        Ok(())
    }

    pub(crate) fn png_from_image(image: &NSImage) -> Result<Vec<u8>> {
        let tiff = image
            .TIFFRepresentation()
            .ok_or_else(|| anyhow!("the picture has no pixels"))?;
        png_from_tiff(&tiff)
    }

    fn png_from_tiff(tiff: &NSData) -> Result<Vec<u8>> {
        let bitmap = NSBitmapImageRep::imageRepWithData(tiff)
            .ok_or_else(|| anyhow!("the picture could not be decoded"))?;
        // SAFETY: an empty property dictionary is valid for every file type.
        let png = unsafe {
            bitmap.representationUsingType_properties(
                NSBitmapImageFileType::PNG,
                &NSDictionary::new(),
            )
        };
        png.map(|png| png.to_vec())
            .ok_or_else(|| anyhow!("the picture could not be stored as PNG"))
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use objc2_foundation::NSString;

        const PIXEL: &[u8] = include_bytes!("../assets/icon-mac.png");

        // why: a private pasteboard leaves the clipboard of whoever runs the tests alone.
        fn private_pasteboard() -> Retained<NSPasteboard> {
            NSPasteboard::pasteboardWithUniqueName()
        }

        #[test]
        fn a_picture_survives_the_clipboard_as_png() {
            let pasteboard = private_pasteboard();
            write_to(&pasteboard, PIXEL).unwrap();
            let Paste::Image(png) = read_from(&pasteboard).unwrap() else {
                panic!("expected a picture");
            };
            assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
            assert!(write_to(&pasteboard, b"not a picture").is_err());
        }

        #[test]
        fn a_copied_file_is_a_file_and_text_is_text() {
            let pasteboard = private_pasteboard();
            assert_eq!(read_from(&pasteboard).unwrap(), Paste::Empty);

            let url = NSURL::fileURLWithPath(&NSString::from_str("/tmp/a b.txt"));
            pasteboard.clearContents();
            pasteboard.writeObjects(&NSArray::from_retained_slice(&[
                ProtocolObject::from_retained(url),
            ]));
            assert_eq!(
                read_from(&pasteboard).unwrap(),
                Paste::Files(vec![PathBuf::from("/tmp/a b.txt")])
            );

            pasteboard.clearContents();
            pasteboard.setString_forType(&NSString::from_str("https://a.b"), unsafe {
                NSPasteboardTypeString
            });
            assert_eq!(
                read_from(&pasteboard).unwrap(),
                Paste::Text("https://a.b".into())
            );
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod unsupported {
    use super::Paste;
    use crate::ShellError;
    use anyhow::Result;

    pub fn read_paste() -> Result<Paste> {
        Err(ShellError::Unsupported("pasting pictures and files").into())
    }

    pub fn write_image(_data: &[u8]) -> Result<()> {
        Err(ShellError::Unsupported("copying pictures").into())
    }
}
