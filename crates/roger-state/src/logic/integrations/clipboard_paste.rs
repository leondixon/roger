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

/// why: screenshots arrive only in `items`, with no files listed.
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
