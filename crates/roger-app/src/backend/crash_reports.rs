//! Dev-mode crash reports for the backend's auto-fix endpoint.

use anyhow::{Context, Result};
use regex::Regex;
use serde_json::{json, Value};
use std::backtrace::Backtrace;
use std::collections::VecDeque;
use std::io::Write;
use std::panic::PanicHookInfo;
use std::process::ExitStatus;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Child;
use tokio::task::JoinSet;

const MAX_LOG_LINES: usize = 100;
const MAX_LINE_CHARS: usize = 2000;
// why: panics in request tasks leave the backend running, so only one this close to the exit can have caused it.
const PANIC_SEARCH_LINES: usize = 20;
// why: looser than the line cap because ANSI codes and secrets are removed before the line is truncated.
const MAX_PARTIAL_BYTES: usize = MAX_LINE_CHARS * 4;
const DRAIN_TIMEOUT: Duration = Duration::from_millis(400);
const POST_TIMEOUT: Duration = Duration::from_secs(30);

static ANSI: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r"\x1b(?:\[[0-?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\)|[@-_])")
});
static URL_QUERY: LazyLock<Regex> =
    LazyLock::new(|| pattern(r#"(https?://[^\s"'?]+)\?[^\s"']*"#));
static TOKEN_PARAM: LazyLock<Regex> =
    LazyLock::new(|| pattern(r#"(?i)\b([\w-]*token|pt)=[^&\s"',;)]+"#));
static BEARER: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)\bBearer\s+[\w.~+/=-]+"));
static PANIC_ONE_LINE: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"^panicked at '.*', (.+:\d+:\d+)$"));
static PANIC_TWO_LINES: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"^panicked at (.+:\d+:\d+):$"));

fn pattern(source: &str) -> Regex {
    Regex::new(source).expect("built-in pattern is valid")
}

fn redact(text: &str, secret: &str) -> String {
    let text = if secret.is_empty() {
        text.to_string()
    } else {
        text.replace(secret, "[redacted]")
    };
    let text = URL_QUERY.replace_all(&text, "$1");
    let text = TOKEN_PARAM.replace_all(&text, "${1}=[redacted]");
    BEARER.replace_all(&text, "Bearer [redacted]").into_owned()
}

#[derive(Clone)]
struct LineRing {
    secret: String,
    max_lines: usize,
    lines: Arc<Mutex<VecDeque<String>>>,
}

impl LineRing {
    fn new(secret: &str, max_lines: usize) -> Self {
        Self {
            secret: secret.to_string(),
            max_lines,
            lines: Arc::default(),
        }
    }

    fn push(&self, line: &str) {
        let line = redact(&ANSI.replace_all(line, ""), &self.secret)
            .chars()
            .take(MAX_LINE_CHARS)
            .collect();
        let mut lines = self.lines.lock().expect("no holder can panic");
        lines.push_back(line);
        if lines.len() > self.max_lines {
            lines.pop_front();
        }
    }

    fn lines(&self) -> Vec<String> {
        let lines = self.lines.lock().expect("no holder can panic");
        lines.iter().cloned().collect()
    }
}

#[derive(Default)]
struct LineSplitter {
    partial: Vec<u8>,
}

impl LineSplitter {
    fn write(&mut self, chunk: &[u8], mut on_line: impl FnMut(&str)) {
        let mut parts = chunk.split(|byte| *byte == b'\n').peekable();
        while let Some(part) = parts.next() {
            let room = MAX_PARTIAL_BYTES.saturating_sub(self.partial.len());
            self.partial.extend(part.iter().take(room));
            if parts.peek().is_some() {
                self.emit(&mut on_line);
            }
        }
    }

    fn end(&mut self, mut on_line: impl FnMut(&str)) {
        if !self.partial.is_empty() {
            self.emit(&mut on_line);
        }
    }

    fn emit(&mut self, on_line: &mut impl FnMut(&str)) {
        let line = std::mem::take(&mut self.partial);
        let line = String::from_utf8_lossy(&line);
        on_line(line.strip_suffix('\r').unwrap_or(&line));
    }
}

/// The last output of every backend this app ran, so a report also shows what led up to a crash.
#[derive(Clone)]
pub struct BackendLog {
    ring: LineRing,
}

impl BackendLog {
    pub fn new(token: &str) -> Self {
        Self {
            ring: LineRing::new(token, MAX_LOG_LINES),
        }
    }

    /// Still shows the output in this app's own terminal.
    pub fn capture(&self, child: &mut Child) -> Result<ProcessOutput> {
        let stdout = child.stdout.take().context("the backend has no stdout")?;
        let stderr = child.stderr.take().context("the backend has no stderr")?;
        let own = LineRing::new(&self.ring.secret, PANIC_SEARCH_LINES);
        let mut readers = JoinSet::new();
        readers.spawn(tee(
            stdout,
            std::io::stdout(),
            [self.ring.clone(), own.clone()],
        ));
        readers.spawn(tee(
            stderr,
            std::io::stderr(),
            [self.ring.clone(), own.clone()],
        ));
        Ok(ProcessOutput {
            shared: self.ring.clone(),
            own,
            readers,
        })
    }

    pub fn panic_report(&self, panic: AppPanic, backend_stale: bool) -> CrashReport {
        self.report(
            "app_panic",
            &panic.message,
            Some(&panic.stack),
            &self.ring.lines(),
            backend_stale,
        )
    }

    fn report(
        &self,
        source: &'static str,
        message: &str,
        stack: Option<&str>,
        backend_log: &[String],
        backend_stale: bool,
    ) -> CrashReport {
        let secret = &self.ring.secret;
        CrashReport {
            source,
            body: json!({
                "source": source,
                "message": redact(message, secret),
                "stack": stack.map(|stack| redact(stack, secret)),
                "backend_log": backend_log,
                "backend_stale": backend_stale,
            }),
        }
    }
}

async fn tee(mut from: impl AsyncRead + Unpin, mut to: impl Write, rings: [LineRing; 2]) {
    let mut splitter = LineSplitter::default();
    let mut chunk = [0u8; 8192];
    let push = |line: &str| rings.iter().for_each(|ring| ring.push(line));
    // why: a failed read means the process is gone just as much as a clean end of file does.
    while let Ok(read @ 1..) = from.read(&mut chunk).await {
        // why: losing this app's terminal must not stop the backend's output from being read.
        let _ = to.write_all(&chunk[..read]).and_then(|()| to.flush());
        splitter.write(&chunk[..read], push);
    }
    splitter.end(push);
}

pub struct ProcessOutput {
    shared: LineRing,
    own: LineRing,
    readers: JoinSet<()>,
}

impl ProcessOutput {
    /// Taken before a restart, so the next backend can neither shift nor add to what is reported.
    pub async fn crash_report(
        mut self,
        log: &BackendLog,
        status: &std::io::Result<ExitStatus>,
        backend_stale: bool,
    ) -> CrashReport {
        let drained = async { while self.readers.join_next().await.is_some() {} };
        // why: a grandchild that holds the pipes open would otherwise delay the restart for ever.
        if tokio::time::timeout(DRAIN_TIMEOUT, drained).await.is_err() {
            self.readers.detach_all();
        }
        let exit = match status {
            Ok(status) => format!("Backend exited unexpectedly ({status})"),
            Err(err) => format!("Backend exited unexpectedly ({err})"),
        };
        let panic = extract_rust_panic(&self.own.lines());
        let message = match &panic {
            Some(panic) => format!("{exit}: {}", panic.text),
            None => exit,
        };
        log.report(
            "backend_crash",
            &message,
            panic.as_ref().and_then(|p| p.location.as_deref()),
            &self.shared.lines(),
            backend_stale,
        )
    }
}

#[derive(Debug, PartialEq)]
struct RustPanic {
    text: String,
    location: Option<String>,
}

fn extract_rust_panic(lines: &[String]) -> Option<RustPanic> {
    let (index, start) = lines
        .iter()
        .enumerate()
        .rev()
        .find_map(|(index, line)| Some((index, line.find("panicked at ")?)))?;
    let line = lines[index][start..].trim();
    let location = |pattern: &Regex| Some(pattern.captures(line)?[1].to_string());

    if let Some(location) = location(&PANIC_ONE_LINE) {
        return Some(RustPanic {
            text: line.to_string(),
            location: Some(location),
        });
    }
    let location = location(&PANIC_TWO_LINES);
    let message = lines
        .get(index + 1)
        .map(|next| next.trim())
        .filter(|next| location.is_some() && !next.is_empty() && !next.starts_with("note:"));
    Some(RustPanic {
        text: match message {
            Some(message) => format!("{line} {message}"),
            None => line.to_string(),
        },
        location,
    })
}

#[derive(Debug)]
pub struct AppPanic {
    message: String,
    stack: String,
}

impl AppPanic {
    pub fn capture(info: &PanicHookInfo<'_>) -> Self {
        let location = info
            .location()
            .map_or_else(|| "unknown location".to_string(), ToString::to_string);
        let message = info.payload_as_str().unwrap_or("no message");
        let frames = app_frames(&Backtrace::force_capture().to_string());
        Self {
            message: format!("App panicked at {location}: {message}"),
            stack: format!("{location}\n{frames}"),
        }
    }
}

/// Drops the frames of dependencies and of the panic machinery, which would fill the report.
fn app_frames(backtrace: &str) -> String {
    let lines: Vec<&str> = backtrace.lines().collect();
    lines
        .windows(2)
        .filter(|pair| {
            let at = pair[1].trim_start();
            at.starts_with("at ") && at.contains("crates/") && !at.contains(file!())
        })
        .map(|pair| pair.join("\n"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[derive(Debug)]
pub struct CrashReport {
    source: &'static str,
    body: Value,
}

impl CrashReport {
    pub async fn post(self, http: reqwest::Client, backend_url: String, token: String) {
        let sent = http
            .post(format!("{backend_url}/api/dev/error-reports"))
            .bearer_auth(token)
            .timeout(POST_TIMEOUT)
            .json(&self.body)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status);
        if let Err(err) = sent {
            eprintln!("[dev-errors] {} report not delivered: {err}", self.source);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|line| line.to_string()).collect()
    }

    #[test]
    fn joins_lines_split_across_chunks_and_bounds_one_that_never_ends() {
        let mut lines = Vec::new();
        let mut splitter = LineSplitter::default();
        let bytes = "héllo wor".as_bytes();
        for chunk in [&bytes[..2], &bytes[2..], b"ld\r\nsecond\n\nthi"] {
            splitter.write(chunk, |line| lines.push(line.to_string()));
        }
        assert_eq!(lines, ["héllo world", "second", ""]);
        splitter.end(|line| lines.push(line.to_string()));
        assert_eq!(lines.pop().unwrap(), "thi");

        lines.clear();
        for _ in 0..100 {
            splitter.write(&[b'x'; 1000], |line| lines.push(line.to_string()));
        }
        splitter.write(b"\nnext\n", |line| lines.push(line.to_string()));
        assert_eq!(lines[0].len(), MAX_PARTIAL_BYTES);
        assert_eq!(lines[1], "next");
    }

    #[test]
    fn the_ring_keeps_the_last_lines_clean_and_short() {
        let ring = LineRing::new("s3cretvalue", MAX_LOG_LINES);
        for i in 0..150 {
            ring.push(&format!("line {i}"));
        }
        assert_eq!(ring.lines().len(), 100);
        assert_eq!(ring.lines()[0], "line 50");
        ring.push("\x1b[2m2026\x1b[0m \x1b[31mERROR\x1b[0m boom");
        assert_eq!(ring.lines().last().unwrap(), "2026 ERROR boom");
        ring.push(&format!("{}s3cretvalue", "a".repeat(MAX_LINE_CHARS - 5)));
        let last = ring.lines().pop().unwrap();
        assert_eq!(last.len(), MAX_LINE_CHARS);
        assert!(!last.contains("s3cr"));
    }

    #[test]
    fn redacts_tokens_bearer_values_and_url_queries() {
        let out = redact(
            "token=abc123 ?auth_token=zzz&pt=p9&x=1 Authorization: Bearer ey.J-_x raw=deadbeef http://127.0.0.1:47821/api/x?secret=1 script=ok",
            "deadbeef",
        );
        for secret in ["abc123", "zzz", "p9", "ey.J", "deadbeef", "secret=1"] {
            assert!(!out.contains(secret), "{out}");
        }
        assert!(out.contains("http://127.0.0.1:47821/api/x"));
        assert!(out.contains("script=ok"));
    }

    #[test]
    fn reads_the_latest_rust_panic() {
        let panic = |lines: &[&str]| extract_rust_panic(&strings(lines));
        assert_eq!(
            panic(&[
                "thread 'a' panicked at src/a.rs:1:1:",
                "first",
                "thread 'tokio-runtime-worker' (4242) panicked at src/routes.rs:10:5:",
                "index out of bounds",
                "note: run with `RUST_BACKTRACE=1`",
            ]),
            Some(RustPanic {
                text: "panicked at src/routes.rs:10:5: index out of bounds".into(),
                location: Some("src/routes.rs:10:5".into()),
            })
        );
        assert_eq!(
            panic(&["thread 'main' panicked at 'boom, really', src/main.rs:2:9"]),
            Some(RustPanic {
                text: "panicked at 'boom, really', src/main.rs:2:9".into(),
                location: Some("src/main.rs:2:9".into()),
            })
        );
        assert_eq!(panic(&["all good"]), None);
    }

    #[test]
    fn a_panic_report_keeps_only_the_apps_own_frames() {
        let frames = app_frames(
            "   0: std::panicking::begin\n             at /rustc/abc/library/std/src/panicking.rs:1:1\n   1: roger_app::gui::draw\n             at ./crates/roger-app/src/gui.rs:7:3\n   2: winit::run\n             at /h/.cargo/registry/src/index.crates.io-1/winit/src/lib.rs:1:1",
        );
        assert_eq!(
            frames,
            "   1: roger_app::gui::draw\n             at ./crates/roger-app/src/gui.rs:7:3"
        );
        let report = BackendLog::new("hunter2").panic_report(
            AppPanic {
                message: "App panicked at a.rs:1:1: hunter2".into(),
                stack: "a.rs:1:1\n?token=x".into(),
            },
            true,
        );
        assert_eq!(report.body["source"], "app_panic");
        assert_eq!(report.body["message"], "App panicked at a.rs:1:1: [redacted]");
        assert_eq!(report.body["stack"], "a.rs:1:1\n?token=[redacted]");
        assert_eq!(report.body["backend_stale"], true);
    }
}
