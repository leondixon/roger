pub const IMAGE_DIFF_PREFIX: &str = "roger-diff:";

pub fn encode_image_diff_source(before: &str, after: &str) -> String {
    format!("{IMAGE_DIFF_PREFIX}{}:{before}{after}", before.len())
}

pub fn decode_image_diff_source(source: &str) -> Option<(&str, &str)> {
    let rest = source.strip_prefix(IMAGE_DIFF_PREFIX)?;
    let (len_str, payload) = rest.split_once(':')?;
    let len: usize = len_str.parse().ok()?;
    if len > payload.len() || !payload.is_char_boundary(len) {
        return None;
    }
    Some((&payload[..len], &payload[len..]))
}
