//! Connects a mockup preview to its sandbox.

use super::SandboxConnection;
use serde_json::json;

/// Stricter than the plain mockup policy: the preview may reach its sandbox and nothing else.
pub fn content_security_policy(port: u16) -> String {
    let http = format!("http://127.0.0.1:{port}");
    format!(
        "sandbox allow-scripts; default-src 'none'; script-src 'unsafe-inline' 'unsafe-eval' data: blob:; style-src 'unsafe-inline' data: blob:; img-src data: blob: {http}; media-src data: blob: {http}; font-src data: blob:; connect-src {http} ws://127.0.0.1:{port}; form-action 'none'; base-uri 'none'"
    )
}

/// Puts the connection and the client ahead of every script in the mockup.
pub fn inject_client(html: &str, connection: &SandboxConnection) -> String {
    let config = json!({
        "baseUrl": format!("http://127.0.0.1:{}", connection.port),
        "token": connection.token,
    })
    .to_string()
    .replace('<', "\\u003c");
    let client = escape_script(&connection.client_js);
    let at = first_script_position(html);
    format!(
        "{}<script>window.__ROGER_SANDBOX__={config};</script><script>{client}</script>{}",
        &html[..at],
        &html[at..]
    )
}

/// Keeps inline script text from closing its own element or opening an HTML comment.
fn escape_script(script: &str) -> String {
    let lower = script.to_ascii_lowercase();
    let mut out = String::with_capacity(script.len());
    let mut copied = 0;
    for (at, _) in lower.match_indices('<') {
        let rest = &lower[at + 1..];
        if rest.starts_with("/script") || rest.starts_with("!--") {
            out.push_str(&script[copied..=at]);
            out.push('\\');
            copied = at + 1;
        }
    }
    out.push_str(&script[copied..]);
    out
}

/// Right after the doctype, else the very start. The parser moves a script there to the start of
/// `<head>`, and unlike searching for `<head>` this cannot land inside a comment or a string.
fn first_script_position(html: &str) -> usize {
    let mut rest = html.trim_start_matches('\u{feff}');
    loop {
        rest = rest.trim_start();
        let Some(comment) = rest.strip_prefix("<!--") else {
            break;
        };
        let Some(end) = comment.find("-->") else {
            break;
        };
        rest = &comment[end + 3..];
    }
    let is_doctype = rest
        .get(..9)
        .is_some_and(|start| start.eq_ignore_ascii_case("<!doctype"));
    match rest.find('>') {
        Some(end) if is_doctype => html.len() - rest.len() + end + 1,
        _ => html.len() - html.trim_start_matches('\u{feff}').len(),
    }
}
