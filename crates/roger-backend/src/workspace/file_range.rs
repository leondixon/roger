use axum::{
    body::{Body, Bytes},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde_json::json;

fn parse_single_byte_range(range_header: &str, total_len: u64) -> Option<(u64, u64)> {
    if total_len == 0 {
        return None;
    }
    let spec = range_header.trim().strip_prefix("bytes=")?;
    // Only handle a single byte range; multi-range falls back to full content.
    if spec.contains(',') {
        return None;
    }
    let (start_s, end_s) = spec.split_once('-')?;
    let start_s = start_s.trim();
    let end_s = end_s.trim();
    if start_s.is_empty() {
        // Suffix range: bytes=-N
        let suffix: u64 = end_s.parse().ok()?;
        if suffix == 0 {
            return None;
        }
        let start = total_len.saturating_sub(suffix);
        return Some((start, total_len - 1));
    }
    let start: u64 = start_s.parse().ok()?;
    if start >= total_len {
        return None;
    }
    let end = if end_s.is_empty() {
        total_len - 1
    } else {
        let parsed_end: u64 = end_s.parse().ok()?;
        parsed_end.min(total_len - 1)
    };
    if end < start {
        return None;
    }
    Some((start, end))
}

/// Streams `file`, honouring a single byte range so media elements can seek. Sets only the
/// length/range headers; an `Err` is the finished response for a request that cannot be served.
pub(crate) async fn stream_file_range(
    mut file: tokio::fs::File,
    total_len: u64,
    headers: &HeaderMap,
) -> Result<Response, Response> {
    use tokio::io::{AsyncReadExt, AsyncSeekExt};

    let range_header = headers.get(header::RANGE).and_then(|v| v.to_str().ok());
    let mut status = StatusCode::OK;
    let mut content_len = total_len;
    let mut content_range = None;

    if let Some(rh) = range_header {
        if let Some((start, end)) = parse_single_byte_range(rh, total_len) {
            if let Err(e) = file.seek(std::io::SeekFrom::Start(start)).await {
                return Err((
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "error": format!("Seek failed: {e}") })),
                )
                    .into_response());
            }
            status = StatusCode::PARTIAL_CONTENT;
            content_len = end - start + 1;
            content_range = Some(format!("bytes {start}-{end}/{total_len}"));
        } else if total_len > 0 && rh.trim().starts_with("bytes=") && !rh.contains(',') {
            let mut resp = Response::new(Body::empty());
            *resp.status_mut() = StatusCode::RANGE_NOT_SATISFIABLE;
            if let Ok(v) = format!("bytes */{total_len}").parse() {
                resp.headers_mut().insert(header::CONTENT_RANGE, v);
            }
            return Err(resp);
        }
    }

    let limited = file.take(content_len);
    let stream = futures_util::stream::try_unfold(limited, |mut reader| async move {
        let mut buf = vec![0u8; 64 * 1024];
        match reader.read(&mut buf).await {
            Ok(0) => Ok::<_, std::io::Error>(None),
            Ok(n) => {
                buf.truncate(n);
                Ok(Some((Bytes::from(buf), reader)))
            }
            Err(e) => Err(e),
        }
    });

    let mut resp = Response::new(Body::from_stream(stream));
    *resp.status_mut() = status;
    let hdrs = resp.headers_mut();
    if let Ok(v) = content_len.to_string().parse() {
        hdrs.insert(header::CONTENT_LENGTH, v);
    }
    hdrs.insert(header::ACCEPT_RANGES, header::HeaderValue::from_static("bytes"));
    if let Some(Ok(v)) = content_range.map(|cr| cr.parse()) {
        hdrs.insert(header::CONTENT_RANGE, v);
    }
    Ok(resp)
}
