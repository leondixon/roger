//! The player page for [`roger_core::WebContent::Media`], and byte ranges for local files.

use std::ops::Range;

pub(super) const PLAYER_CSP: &str = "default-src 'none'; media-src roger-web:; \
    style-src 'unsafe-inline'; script-src 'unsafe-inline'";

/// Posts `{"type":"roger:media","state":"ready","width":…,"height":…,"duration":…}` once the file
/// can play, and `{"type":"roger:media","state":"error"}` when it cannot.
pub(super) fn player_page(title: &str, media_url: &str) -> String {
    let title = escape_html(title);
    // why: WebKit shows nothing until it has to seek, where Chromium shows the first frame.
    let media_url = escape_html(&format!("{media_url}#t=0.001"));
    format!(
        r#"<!DOCTYPE html>
<meta charset="utf-8">
<title>{title}</title>
<style>
  html, body {{ margin: 0; height: 100%; background: #000; }}
  video {{ width: 100%; height: 100%; object-fit: contain; outline: none; }}
</style>
<video controls playsinline preload="metadata" src="{media_url}" aria-label="Video player for {title}"></video>
<script>
  const video = document.querySelector('video');
  const report = (state, more) =>
    parent.postMessage({{ type: 'roger:media', state, ...more }}, '*');
  video.addEventListener('loadedmetadata', () =>
    report('ready', {{
      width: video.videoWidth,
      height: video.videoHeight,
      duration: Number.isFinite(video.duration) ? video.duration : null
    }})
  );
  video.addEventListener('error', () => report('error', {{ message: video.error?.message ?? '' }}));
</script>"#
    )
}

pub(super) fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The part of a `len`-byte file that a `Range` header asks for. `None` means it cannot be met.
pub(super) fn requested_range(header: Option<&str>, len: u64) -> Option<Range<u64>> {
    let Some(spec) = header.and_then(|h| h.trim().strip_prefix("bytes=")) else {
        return Some(0..len);
    };
    // why: a server may answer a request for several ranges with the whole file.
    if spec.contains(',') {
        return Some(0..len);
    }
    let (first, last) = spec.split_once('-')?;
    let range = if first.is_empty() {
        len.saturating_sub(last.parse().ok()?)..len
    } else {
        let end = if last.is_empty() {
            len
        } else {
            last.parse::<u64>().ok()?.saturating_add(1).min(len)
        };
        first.parse().ok()?..end
    };
    (range.start < range.end).then_some(range)
}

pub(super) fn media_mime(path: &str) -> &'static str {
    let extension = path
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase());
    match extension.as_deref() {
        Some("mp4" | "m4v") => "video/mp4",
        Some("mov") => "video/quicktime",
        Some("webm") => "video/webm",
        Some("mp3") => "audio/mpeg",
        Some("m4a") => "audio/mp4",
        Some("wav") => "audio/wav",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_follow_the_http_rules() {
        assert_eq!(requested_range(None, 10), Some(0..10));
        assert_eq!(requested_range(Some("bytes=0-1"), 10), Some(0..2));
        assert_eq!(requested_range(Some("bytes=4-"), 10), Some(4..10));
        assert_eq!(requested_range(Some("bytes=4-99"), 10), Some(4..10));
        assert_eq!(requested_range(Some("bytes=-3"), 10), Some(7..10));
        assert_eq!(requested_range(Some("bytes=10-"), 10), None);
        assert_eq!(requested_range(Some("bytes=x-"), 10), None);
        assert_eq!(requested_range(Some("bytes=5-2"), 10), None);
        assert_eq!(requested_range(Some("bytes=0-1,4-5"), 10), Some(0..10));
    }

    #[test]
    fn a_title_cannot_break_out_of_the_player_page() {
        let page = player_page("\"><script>x</script>", "roger-web://page/media");
        assert!(!page.contains("<script>x"));
        assert!(page.contains("&quot;&gt;&lt;script&gt;x"));
    }
}
