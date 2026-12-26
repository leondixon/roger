use super::error_reporter::{DevErrorReport, DevErrorSource, DevScreenshotRect};
use super::redaction::redact_secrets;
use super::text::utf16_prefix;
use std::collections::VecDeque;

pub const LOG_LINES_KEPT: usize = 100;
const LINE_MAX: usize = 2000;
/// Panics in request tasks leave the backend running, so only one this close to the exit can have
/// caused it.
const PANIC_SEARCH_LINES: usize = 20;
/// Looser than the line cap because ANSI codes and secrets are removed before a line is cut.
const PARTIAL_LINE_MAX: usize = LINE_MAX * 4;

/// Length of the terminal escape sequence at the start of `text`.
fn ansi_len(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let kind = *bytes.get(1).filter(|_| bytes[0] == 0x1b)?;
    let run = |from: usize, set: fn(u8) -> bool| {
        from + bytes[from..].iter().take_while(|b| set(**b)).count()
    };
    if kind == b'[' {
        let params = run(2, |b| (b'0'..=b'?').contains(&b));
        let end = run(params, |b| (b' '..=b'/').contains(&b));
        if bytes.get(end).is_some_and(|b| (b'@'..=b'~').contains(b)) {
            return Some(end + 1);
        }
    }
    if kind == b']' {
        let end = run(2, |b| b != 0x07 && b != 0x1b);
        match (bytes.get(end), bytes.get(end + 1)) {
            (Some(0x07), _) => return Some(end + 1),
            (Some(0x1b), Some(b'\\')) => return Some(end + 2),
            _ => {}
        }
    }
    (b'@'..=b'_').contains(&kind).then_some(2)
}

fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('\u{1b}') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let len = ansi_len(rest).unwrap_or_else(|| {
            out.push('\u{1b}');
            1
        });
        rest = &rest[len..];
    }
    out + rest
}

/// The last lines a process printed, without colour codes or secrets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineRing {
    lines: VecDeque<String>,
    max_lines: usize,
    secrets: Vec<String>,
}

impl LineRing {
    pub fn new(max_lines: usize, secrets: Vec<String>) -> Self {
        Self {
            lines: VecDeque::new(),
            max_lines,
            secrets,
        }
    }

    pub fn push(&mut self, line: &str) {
        let line = redact_secrets(&strip_ansi(line), &self.secrets);
        self.lines
            .push_back(utf16_prefix(&line, LINE_MAX).to_string());
        if self.lines.len() > self.max_lines {
            self.lines.pop_front();
        }
    }

    pub fn lines(&self) -> Vec<String> {
        self.lines.iter().cloned().collect()
    }
}

/// Joins output that arrives in chunks back into lines.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LineSplitter {
    partial: Vec<u8>,
}

fn decode_line(line: &[u8]) -> String {
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    String::from_utf8_lossy(line).into_owned()
}

impl LineSplitter {
    pub fn write(&mut self, chunk: &[u8]) -> Vec<String> {
        self.partial.extend_from_slice(chunk);
        let Some(last) = self.partial.iter().rposition(|b| *b == b'\n') else {
            self.partial.truncate(PARTIAL_LINE_MAX);
            return Vec::new();
        };
        let mut rest = self.partial.split_off(last + 1);
        rest.truncate(PARTIAL_LINE_MAX);
        let complete = std::mem::replace(&mut self.partial, rest);
        complete[..last]
            .split(|b| *b == b'\n')
            .map(decode_line)
            .collect()
    }

    pub fn finish(&mut self) -> Option<String> {
        let rest = std::mem::take(&mut self.partial);
        (!rest.is_empty()).then(|| decode_line(&rest))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputStream {
    Stdout,
    Stderr,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProcessSnapshot {
    pub backend_log: Vec<String>,
    pub process_lines: Vec<String>,
}

/// Feeds one backend process's output into the ring that all of them share.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessOutput {
    own: LineRing,
    stdout: LineSplitter,
    stderr: LineSplitter,
    snapshot: Option<ProcessSnapshot>,
}

impl ProcessOutput {
    pub fn new(secrets: Vec<String>) -> Self {
        Self {
            own: LineRing::new(PANIC_SEARCH_LINES, secrets),
            stdout: LineSplitter::default(),
            stderr: LineSplitter::default(),
            snapshot: None,
        }
    }

    fn splitter(&mut self, stream: OutputStream) -> &mut LineSplitter {
        match stream {
            OutputStream::Stdout => &mut self.stdout,
            OutputStream::Stderr => &mut self.stderr,
        }
    }

    pub fn write(&mut self, stream: OutputStream, chunk: &[u8], shared: &mut LineRing) {
        for line in self.splitter(stream).write(chunk) {
            shared.push(&line);
            self.own.push(&line);
        }
    }

    pub fn finish(&mut self, stream: OutputStream, shared: &mut LineRing) {
        if let Some(line) = self.splitter(stream).finish() {
            shared.push(&line);
            self.own.push(&line);
        }
    }

    /// Fixed on the first call, so a restarted backend cannot shift or pollute the lines.
    pub fn snapshot(&mut self, shared: &LineRing) -> &ProcessSnapshot {
        self.snapshot.get_or_insert_with(|| ProcessSnapshot {
            backend_log: shared.lines(),
            process_lines: self.own.lines(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RustPanic {
    pub text: String,
    pub location: Option<String>,
}

fn as_location(text: &str) -> Option<&str> {
    let mut parts = text.rsplitn(3, ':');
    let is_number = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    let has_position = parts.next().is_some_and(is_number) && parts.next().is_some_and(is_number);
    (has_position && parts.next().is_some_and(|path| !path.is_empty())).then_some(text)
}

/// The latest panic in `lines`, in either format Rust has used.
pub fn extract_rust_panic(lines: &[String]) -> Option<RustPanic> {
    const MARKER: &str = "panicked at ";
    let (index, start) = lines
        .iter()
        .enumerate()
        .rev()
        .find_map(|(index, line)| Some((index, line.find(MARKER)?)))?;
    let line = lines[index][start..].trim();
    let detail = line.strip_prefix(MARKER).unwrap_or_default();

    let one_line = detail
        .strip_prefix('\'')
        .and_then(|rest| as_location(rest.rsplit_once("', ")?.1));
    if let Some(location) = one_line {
        return Some(RustPanic {
            text: line.to_string(),
            location: Some(location.to_string()),
        });
    }
    let location = detail.strip_suffix(':').and_then(as_location);
    let message = lines
        .get(index + 1)
        .map(|next| next.trim())
        .filter(|next| location.is_some() && !next.is_empty() && !next.starts_with("note:"));
    Some(RustPanic {
        text: message.map_or(line.to_string(), |message| format!("{line} {message}")),
        location: location.map(str::to_string),
    })
}

/// `rect` is in the view's own pixels; the result is in window pixels, within the content.
pub fn clamp_capture_rect(
    rect: &DevScreenshotRect,
    content_width: f64,
    content_height: f64,
    zoom: f64,
) -> Option<DevScreenshotRect> {
    let DevScreenshotRect {
        x,
        y,
        width,
        height,
    } = *rect;
    if ![x, y, width, height].iter().all(|side| side.is_finite()) {
        return None;
    }
    let scaled = |value: f64| (value * zoom + 0.5).floor();
    let (left, top) = (scaled(x).max(0.0), scaled(y).max(0.0));
    let right = scaled(x + width).min(content_width);
    let bottom = scaled(y + height).min(content_height);
    (right > left && bottom > top).then_some(DevScreenshotRect {
        x: left,
        y: top,
        width: right - left,
        height: bottom - top,
    })
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CrashContext<'a> {
    pub backend_log: &'a [String],
    pub is_backend_stale: bool,
    pub secrets: &'a [String],
}

fn or_null(value: Option<impl ToString>) -> String {
    value.map_or("null".to_string(), |value| value.to_string())
}

/// `process_lines` are the lines this process printed last, where its panic would be.
pub fn backend_crash_report(
    code: Option<i32>,
    signal: Option<&str>,
    process_lines: &[String],
    context: &CrashContext,
) -> DevErrorReport {
    let redact = |text: &str| redact_secrets(text, context.secrets);
    let panic = extract_rust_panic(process_lines);
    let mut message = format!(
        "Backend exited unexpectedly (code={}, signal={})",
        or_null(code),
        or_null(signal)
    );
    if let Some(panic) = &panic {
        message.push_str(&format!(": {}", panic.text));
    }
    DevErrorReport {
        source: DevErrorSource::BackendCrash,
        message: redact(&message),
        stack: panic
            .and_then(|panic| panic.location)
            .map(|location| redact(&location)),
        backend_log: context.backend_log.iter().map(|l| redact(l)).collect(),
        backend_stale: context.is_backend_stale,
        ..DevErrorReport::default()
    }
}

pub fn window_crash_report(
    reason: &str,
    exit_code: i32,
    view: Option<&str>,
    context: &CrashContext,
) -> DevErrorReport {
    let redact = |text: &str| redact_secrets(text, context.secrets);
    DevErrorReport {
        source: DevErrorSource::WindowCrash,
        message: redact(&format!(
            "Window renderer process gone (reason={reason}, exitCode={exit_code})"
        )),
        view: view.map(str::to_string),
        backend_log: context.backend_log.iter().map(|l| redact(l)).collect(),
        backend_stale: context.is_backend_stale,
        ..DevErrorReport::default()
    }
}

/// Holds crashes while the backend is down. Build each report from what this returns, so output
/// drained after the process exits is still included.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrashReportQueue<T> {
    held: Vec<T>,
    is_down: bool,
}

impl<T> Default for CrashReportQueue<T> {
    fn default() -> Self {
        Self {
            held: Vec::new(),
            is_down: false,
        }
    }
}

impl<T> CrashReportQueue<T> {
    fn take_ready(&mut self) -> Vec<T> {
        if self.is_down {
            Vec::new()
        } else {
            std::mem::take(&mut self.held)
        }
    }

    pub fn push(&mut self, crash: T) -> Vec<T> {
        self.held.push(crash);
        self.take_ready()
    }

    pub fn backend_down(&mut self) {
        self.is_down = true;
    }

    pub fn backend_up(&mut self) -> Vec<T> {
        self.is_down = false;
        self.take_ready()
    }

    pub fn held_count(&self) -> usize {
        self.held.len()
    }
}

#[cfg(test)]
mod tests {
    use super::OutputStream::{Stderr, Stdout};
    use super::*;

    fn lines(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|line| line.to_string()).collect()
    }

    fn shared_ring() -> LineRing {
        LineRing::new(LOG_LINES_KEPT, Vec::new())
    }

    fn crash(snapshot: &ProcessSnapshot) -> DevErrorReport {
        let context = CrashContext {
            backend_log: &snapshot.backend_log,
            ..CrashContext::default()
        };
        backend_crash_report(Some(1), None, &snapshot.process_lines, &context)
    }

    #[test]
    fn joins_lines_split_inside_a_character() {
        let mut splitter = LineSplitter::default();
        let bytes = "héllo wor".as_bytes();
        assert!(splitter.write(&bytes[..2]).is_empty());
        assert!(splitter.write(&bytes[2..]).is_empty());
        assert_eq!(
            splitter.write(b"ld\r\nsecond\nthi"),
            ["héllo world", "second"]
        );
        assert_eq!(splitter.finish().as_deref(), Some("thi"));
        assert_eq!(splitter.finish(), None);
    }

    #[test]
    fn a_line_that_never_ends_is_bounded() {
        let mut splitter = LineSplitter::default();
        for _ in 0..100 {
            splitter.write(&[b'x'; 1000]);
        }
        let done = splitter.write(b"\nnext\n");
        assert!(done[0].len() <= 8000);
        assert_eq!(done[1], "next");
    }

    #[test]
    fn keeps_recent_lines_without_colours() {
        let mut ring = shared_ring();
        for i in 0..150 {
            ring.push(&format!("line {i}"));
        }
        assert_eq!(ring.lines().len(), 100);
        assert_eq!(ring.lines()[0], "line 50");
        ring.push("\x1b[2m2026\x1b[0m \x1b[31mERROR\x1b[0m \x1b]0;title\x07boom");
        assert_eq!(ring.lines()[99], "2026 ERROR boom");
        ring.push(&"y".repeat(5000));
        assert_eq!(ring.lines()[99].len(), 2000);
    }

    #[test]
    fn a_secret_is_removed_before_the_line_is_cut() {
        let mut ring = LineRing::new(LOG_LINES_KEPT, lines(&["s3cretvalue"]));
        ring.push(&format!("{}s3cretvalue", "a".repeat(1995)));
        assert!(!ring.lines()[0].contains("s3cr"));
    }

    #[test]
    fn a_panic_of_an_earlier_process_is_only_logged() {
        let mut ring = shared_ring();
        let mut first = ProcessOutput::new(Vec::new());
        first.write(
            Stderr,
            b"thread 'main' panicked at src/old.rs:1:1:\nold boom\n",
            &mut ring,
        );
        let mut second = ProcessOutput::new(Vec::new());
        second.write(Stderr, b"exiting\n", &mut ring);

        let report = crash(second.snapshot(&ring));
        assert_eq!(report.stack, None);
        assert!(!report.message.contains("panicked"));
        assert!(report.backend_log.contains(&"old boom".to_string()));
        assert!(report.backend_log.contains(&"exiting".to_string()));
    }

    #[test]
    fn output_after_the_snapshot_is_ignored() {
        let mut ring = shared_ring();
        let mut crashed = ProcessOutput::new(Vec::new());
        crashed.write(
            Stderr,
            b"thread 'main' panicked at src/real.rs:2:2:\nreal boom",
            &mut ring,
        );
        crashed.finish(Stderr, &mut ring);
        crashed.snapshot(&ring);
        let mut restarted = ProcessOutput::new(Vec::new());
        restarted.write(
            Stderr,
            b"thread 'main' panicked at src/new.rs:3:3:\nnew boom\n",
            &mut ring,
        );

        let report = crash(crashed.snapshot(&ring));
        assert_eq!(report.stack.as_deref(), Some("src/real.rs:2:2"));
        assert!(report
            .message
            .ends_with("panicked at src/real.rs:2:2: real boom"));
        assert_eq!(
            report.backend_log,
            ["thread 'main' panicked at src/real.rs:2:2:", "real boom"]
        );
    }

    #[test]
    fn a_panic_long_before_the_exit_is_not_the_cause() {
        let mut ring = shared_ring();
        let mut process = ProcessOutput::new(Vec::new());
        process.write(
            Stderr,
            b"thread 'w' panicked at src/task.rs:4:4:\ntask boom\n",
            &mut ring,
        );
        for i in 0..25 {
            process.write(Stdout, format!("served {i}\n").as_bytes(), &mut ring);
        }
        assert_eq!(crash(process.snapshot(&ring)).stack, None);
    }

    #[test]
    fn reads_both_panic_formats() {
        let found = |input: &[&str]| {
            extract_rust_panic(&lines(input))
                .map(|panic| (panic.text, panic.location.unwrap_or_default()))
        };
        let expected = |text: &str, location: &str| Some((text.to_string(), location.to_string()));
        assert_eq!(
            found(&[
                "starting",
                "thread 'tokio-runtime-worker' (4242) panicked at src/http/routes.rs:10:5:",
                "index out of bounds",
                "note: run with `RUST_BACKTRACE=1`"
            ]),
            expected(
                "panicked at src/http/routes.rs:10:5: index out of bounds",
                "src/http/routes.rs:10:5"
            )
        );
        assert_eq!(
            found(&["thread 'main' panicked at 'boom, really', src/main.rs:2:9"]),
            expected(
                "panicked at 'boom, really', src/main.rs:2:9",
                "src/main.rs:2:9"
            )
        );
        assert_eq!(
            found(&[
                "thread 'a' panicked at src/a.rs:1:1:",
                "first",
                "thread 'b' panicked at src/b.rs:2:2:",
                "second"
            ]),
            expected("panicked at src/b.rs:2:2: second", "src/b.rs:2:2")
        );
        assert_eq!(found(&["all good"]), None);
    }

    fn rect(x: f64, y: f64, width: f64, height: f64) -> DevScreenshotRect {
        DevScreenshotRect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn screenshots_stay_inside_the_window() {
        let clamp = |r: DevScreenshotRect, zoom| clamp_capture_rect(&r, 800.0, 600.0, zoom);
        assert_eq!(
            clamp(rect(-10.4, 20.6, 900.0, 100.2), 1.0),
            Some(rect(0.0, 21.0, 800.0, 100.0))
        );
        assert_eq!(
            clamp(rect(10.0, 10.0, 100.0, 50.0), 2.0),
            Some(rect(20.0, 20.0, 200.0, 100.0))
        );
        for bad in [
            rect(0.0, 0.0, f64::NAN, 10.0),
            rect(0.0, 0.0, f64::INFINITY, 10.0),
            rect(0.0, 0.0, 0.0, 10.0),
            rect(0.0, 0.0, -5.0, 10.0),
            rect(900.0, 0.0, 10.0, 10.0),
        ] {
            assert_eq!(clamp(bad, 1.0), None);
        }
    }

    #[test]
    fn a_backend_crash_carries_its_exit_panic_and_redacted_log() {
        let output = lines(&[
            "token=abc",
            "thread 'main' panicked at src/main.rs:441:17:",
            "bad bind hunter2",
        ]);
        let secrets = lines(&["hunter2"]);
        let context = CrashContext {
            backend_log: &output,
            is_backend_stale: true,
            secrets: &secrets,
        };
        let report = backend_crash_report(Some(101), None, &output, &context);
        assert_eq!(report.source, DevErrorSource::BackendCrash);
        assert_eq!(
            report.message,
            "Backend exited unexpectedly (code=101, signal=null): panicked at src/main.rs:441:17: bad bind [redacted]"
        );
        assert_eq!(report.stack.as_deref(), Some("src/main.rs:441:17"));
        assert_eq!(
            report.backend_log,
            [
                "token=[redacted]",
                "thread 'main' panicked at src/main.rs:441:17:",
                "bad bind [redacted]"
            ]
        );
        assert!(report.backend_stale);
        assert_eq!(report.screenshot_png_base64, None);
    }

    #[test]
    fn a_crash_report_has_every_field() {
        let killed = backend_crash_report(None, Some("SIGSEGV"), &[], &CrashContext::default());
        assert_eq!(
            killed.message,
            "Backend exited unexpectedly (code=null, signal=SIGSEGV)"
        );
        assert_eq!(killed.stack, None);

        let log = lines(&["ok"]);
        let context = CrashContext {
            backend_log: &log,
            ..CrashContext::default()
        };
        let window = window_crash_report("oom", 9, None, &context);
        assert_eq!(
            window.message,
            "Window renderer process gone (reason=oom, exitCode=9)"
        );
        assert!(!window.backend_stale);
        let json = serde_json::to_value(&window).unwrap();
        assert_eq!(json["source"], "window_crash");
        let keys: Vec<&String> = json.as_object().unwrap().keys().collect();
        assert_eq!(
            keys,
            [
                "api_calls",
                "artifact_id",
                "artifact_kind",
                "artifact_path",
                "backend_log",
                "backend_stale",
                "component",
                "console",
                "displayed_as",
                "message",
                "screenshot_png_base64",
                "source",
                "stack",
                "status",
                "task_id",
                "url",
                "view"
            ]
        );
    }

    #[test]
    fn crashes_wait_for_the_backend_to_return() {
        let mut queue = CrashReportQueue::default();
        queue.backend_down();
        assert!(queue.push("early").is_empty());
        assert_eq!(queue.held_count(), 1);
        assert_eq!(queue.backend_up(), ["early"]);
        assert_eq!(queue.push("now"), ["now"]);
    }
}
