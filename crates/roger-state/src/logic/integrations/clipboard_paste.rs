use super::text::utf16_len;

pub const LARGE_PASTE_CHARS: usize = 2000;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClipboardFile {
    pub name: String,
    pub mime: String,
    pub bytes: Vec<u8>,
}

fn default_file_name(mime: &str, index: usize) -> String {
    let suffix = if index > 0 {
        format!("-{}", index + 1)
    } else {
        String::new()
    };
    let mime = mime.to_ascii_lowercase();
    let extension = match mime.as_str() {
        "image/jpeg" | "image/jpg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        image if image.starts_with("image/") => "png",
        _ => return format!("pasted-file{suffix}"),
    };
    format!("pasted-image{suffix}.{extension}")
}

/// `items` is only used when the clipboard lists no files, which is how screenshots arrive.
/// Unnamed files get a name.
pub fn pasted_files(files: Vec<ClipboardFile>, items: Vec<ClipboardFile>) -> Vec<ClipboardFile> {
    let mut pasted = if files.is_empty() { items } else { files };
    for (index, file) in pasted.iter_mut().enumerate() {
        if file.name.trim().is_empty() {
            file.name = default_file_name(&file.mime, index);
        }
        if file.mime.is_empty() {
            file.mime = "application/octet-stream".to_string();
        }
    }
    pasted
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LargePaste {
    pub file: ClipboardFile,
    pub lines: usize,
}

/// Text too long to type into an input, as a `.txt` file to attach instead.
pub fn large_paste(text: &str) -> Option<LargePaste> {
    if utf16_len(text) <= LARGE_PASTE_CHARS {
        return None;
    }
    let lines = text.split('\n').count();
    Some(LargePaste {
        lines,
        file: ClipboardFile {
            name: format!("pasted-text-{lines}-lines.txt"),
            mime: "text/plain".to_string(),
            bytes: text.as_bytes().to_vec(),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(name: &str) -> ClipboardFile {
        ClipboardFile {
            name: name.to_string(),
            mime: "image/png".to_string(),
            bytes: b"png-bytes".to_vec(),
        }
    }

    #[test]
    fn listed_files_win_over_items() {
        assert_eq!(
            pasted_files(vec![png("screenshot.png")], vec![png("other.png")]),
            [png("screenshot.png")]
        );
    }

    #[test]
    fn a_screenshot_without_a_name_gets_one() {
        assert_eq!(
            pasted_files(Vec::new(), vec![png(""), png(" ")]),
            [png("pasted-image.png"), png("pasted-image-2.png")]
        );
        for (mime, name) in [
            ("image/JPEG", "pasted-image.jpg"),
            ("image/webp", "pasted-image.webp"),
            ("image/gif", "pasted-image.gif"),
            ("image/tiff", "pasted-image.png"),
            ("", "pasted-file"),
        ] {
            assert_eq!(default_file_name(mime, 0), name);
        }
    }

    #[test]
    fn a_clipboard_with_only_text_has_no_files() {
        assert!(pasted_files(Vec::new(), Vec::new()).is_empty());
    }

    #[test]
    fn oversized_text_becomes_a_file() {
        let text = (1..=120)
            .map(|i| format!("line {i}: {}", "x".repeat(20)))
            .collect::<Vec<_>>()
            .join("\n");
        let paste = large_paste(&text).unwrap();
        assert_eq!(paste.lines, 120);
        assert_eq!(paste.file.name, "pasted-text-120-lines.txt");
        assert_eq!(paste.file.mime, "text/plain");
        assert_eq!(paste.file.bytes, text.as_bytes());
        assert_eq!(large_paste(&"x".repeat(LARGE_PASTE_CHARS)), None);
    }
}
