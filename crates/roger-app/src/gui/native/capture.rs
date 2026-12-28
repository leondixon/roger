use super::*;
use roger_core::{CaptureState, CaptureStatus};
use roger_gpu::{composite_png_overlay, encode_png, VideoEncoder, VideoFormat};
use roger_shell::clipboard::write_files;
use roger_shell::files::new_dev_capture_path;
use roger_state::clock::now_ms;
use std::sync::mpsc;

pub(super) struct PendingOverlay {
    dest_x: i32,
    dest_y: i32,
    dest_w: u32,
    dest_h: u32,
    visible_clips: Vec<(i32, i32, u32, u32)>,
    png: Option<Vec<u8>>,
}

pub(super) struct PendingScreenshot {
    id: u64,
    session: SessionId,
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    remaining: usize,
    overlays: Vec<PendingOverlay>,
}

struct RecorderFrame {
    rgba: Vec<u8>,
    width: u32,
    height: u32,
}

pub(super) struct ActiveRecording {
    session: SessionId,
    format: VideoFormat,
    started_at: Instant,
    max_duration: Duration,
    frame_interval: Duration,
    next_capture: Instant,
    next_timer_redraw: Instant,
    last_captured_rev: Option<(u64, Size)>,
    last_frame_buf: Option<RecorderFrame>,
    tx: Option<mpsc::SyncSender<RecorderFrame>>,
}

impl RogerAppHandler {
    pub(super) fn capture_rgba(
        &mut self,
        scale_override: Option<f32>,
    ) -> Result<(u32, u32, f32, Vec<u8>)> {
        if (self.layout_due.is_due() || self.last_frame.paint_list.commands.is_empty())
            && !self.layout_now(self.view_time())
        {
            bail!("window is not ready to capture");
        }
        let tokens = self.tokens.resolve(self.state.theme, self.state.accent);
        let clear = match self.state.view_mode {
            ViewMode::QuickEntry => Color::TRANSPARENT,
            ViewMode::Main => tokens.bg_sidebar,
        };
        if let Some(ws) = &mut self.window_state {
            let viewport = self.last_viewport;
            if viewport.width <= 0.0 || viewport.height <= 0.0 {
                bail!("window has no size to capture");
            }
            let scale = scale_override.unwrap_or(ws.window.scale_factor() as f32 * self.zoom);
            let (width, height, rgba) = self.frame_capture.render_rgba(
                &ws.gpu,
                &mut ws.renderer,
                &self.last_frame.paint_list,
                &self.fonts,
                viewport,
                scale,
                clear,
            )?;
            return Ok((width, height, scale, rgba));
        }
        if let Some(offscreen) = &mut self.offscreen {
            let viewport = offscreen.viewport;
            if viewport.width <= 0.0 || viewport.height <= 0.0 {
                bail!("viewport has no size to capture");
            }
            let scale = scale_override.unwrap_or(offscreen.scale);
            let (width, height, rgba) = offscreen.renderer.render_rgba(
                &self.last_frame.paint_list,
                &self.fonts,
                viewport,
                scale,
                clear,
            )?;
            return Ok((width, height, scale, rgba));
        }
        bail!("window is not ready to capture")
    }
}

impl NativeApp {
    pub(super) fn capture_screenshot(&mut self, id: SessionId) -> Result<()> {
        let is_headless = self.native.headless.is_some();
        let (width, height, scale, rgba, overlays, surface_ids) = {
            let session = self.session(id)?;
            let (width, height, scale, rgba) = session.capture_rgba(None)?;
            let viewport = session.last_viewport;
            let mut overlays = Vec::new();
            let mut surface_ids = Vec::new();
            if session.web.is_some() && !is_headless {
                for surface in &session.last_frame.web_surfaces {
                    let visible = surface.visible_regions(viewport);
                    if visible.is_empty() {
                        continue;
                    }
                    let dest_w = (surface.bounds.width * scale).round().max(0.0) as u32;
                    let dest_h = (surface.bounds.height * scale).round().max(0.0) as u32;
                    if dest_w == 0 || dest_h == 0 {
                        continue;
                    }
                    let visible_clips = visible
                        .into_iter()
                        .filter_map(|r| {
                            let cw = (r.width * scale).round().max(0.0) as u32;
                            let ch = (r.height * scale).round().max(0.0) as u32;
                            (cw > 0 && ch > 0).then(|| {
                                (
                                    (r.x * scale).round() as i32,
                                    (r.y * scale).round() as i32,
                                    cw,
                                    ch,
                                )
                            })
                        })
                        .collect::<Vec<_>>();
                    if visible_clips.is_empty() {
                        continue;
                    }
                    overlays.push(PendingOverlay {
                        dest_x: (surface.bounds.x * scale).round() as i32,
                        dest_y: (surface.bounds.y * scale).round() as i32,
                        dest_w,
                        dest_h,
                        visible_clips,
                        png: None,
                    });
                    surface_ids.push(surface.id.clone());
                }
            }
            (width, height, scale, rgba, overlays, surface_ids)
        };
        let _ = scale;

        if surface_ids.is_empty() {
            return self.finish_screenshot(id, width, height, &rgba);
        }

        self.next_shot_id += 1;
        let shot_id = self.next_shot_id;
        let remaining = surface_ids.len();
        self.pending_screenshot = Some(PendingScreenshot {
            id: shot_id,
            session: id,
            width,
            height,
            rgba,
            remaining,
            overlays,
        });

        let proxy = self.proxy.clone();
        let mut failed_indices = Vec::new();
        if let Some(web) = self.session(id)?.web.as_ref() {
            for (index, surface_id) in surface_ids.iter().enumerate() {
                let proxy = proxy.clone();
                let res = web.capture_png(surface_id, move |png| {
                    send(
                        &proxy,
                        NativeAppEvent::WebSnapshotReady {
                            shot_id,
                            index,
                            png,
                        },
                    );
                });
                if let Err(error) = res {
                    tracing::warn!("failed starting web snapshot for {surface_id}: {error:#}");
                    failed_indices.push(index);
                }
            }
        }
        for index in failed_indices {
            self.web_snapshot_ready(shot_id, index, Err(anyhow::anyhow!("web snapshot unavailable")))?;
        }
        Ok(())
    }

    pub(super) fn web_snapshot_ready(
        &mut self,
        shot_id: u64,
        index: usize,
        png: Result<Vec<u8>>,
    ) -> Result<()> {
        let Some(shot) = self.pending_screenshot.as_mut() else {
            return Ok(());
        };
        if shot.id != shot_id {
            return Ok(());
        }
        match png {
            Ok(bytes) => {
                if let Some(overlay) = shot.overlays.get_mut(index) {
                    overlay.png = Some(bytes);
                }
            }
            Err(error) => {
                tracing::warn!("web snapshot failed: {error:#}");
            }
        }
        shot.remaining = shot.remaining.saturating_sub(1);
        if shot.remaining > 0 {
            return Ok(());
        }
        let Some(mut completed) = self.pending_screenshot.take() else {
            return Ok(());
        };
        for overlay in &completed.overlays {
            if let Some(png) = &overlay.png {
                if let Err(error) = composite_png_overlay(
                    &mut completed.rgba,
                    completed.width,
                    completed.height,
                    png,
                    overlay.dest_x,
                    overlay.dest_y,
                    overlay.dest_w,
                    overlay.dest_h,
                    &overlay.visible_clips,
                ) {
                    tracing::warn!("failed compositing web snapshot: {error:#}");
                }
            }
        }
        self.finish_screenshot(
            completed.session,
            completed.width,
            completed.height,
            &completed.rgba,
        )
    }

    fn finish_screenshot(
        &mut self,
        id: SessionId,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> Result<()> {
        let png = encode_png(width, height, rgba)?;
        if self.native.headless.is_none() {
            write_image(&png)?;
        }
        if let Some(session) = self.sessions.get_mut(&id) {
            session.tell(NativeEvent::Info(
                "Screenshot copied to clipboard".to_string(),
            ));
        }
        Ok(())
    }

    pub(super) fn toggle_screen_recording(&mut self, id: SessionId) -> Result<()> {
        if self.encoding_capture {
            return Ok(());
        }
        if self.recording.is_some() {
            self.stop_recording();
            return Ok(());
        }
        self.start_recording(id)
    }

    fn start_recording(&mut self, id: SessionId) -> Result<()> {
        let (width, height) = {
            let session = self.session(id)?;
            if session.last_viewport.width <= 0.0 || session.last_viewport.height <= 0.0 {
                if let Some(offscreen) = &session.offscreen {
                    (
                        offscreen.viewport.width.round().max(2.0) as u32,
                        offscreen.viewport.height.round().max(2.0) as u32,
                    )
                } else {
                    bail!("window has no size to record");
                }
            } else {
                (
                    session.last_viewport.width.round().max(2.0) as u32,
                    session.last_viewport.height.round().max(2.0) as u32,
                )
            }
        };

        let mp4_path = new_dev_capture_path("mp4")?;
        let gif_path = new_dev_capture_path("gif")?;
        let (mut encoder, format, _output_path) = VideoEncoder::start(width, height, mp4_path, gif_path)?;
        let (tx, rx) = mpsc::sync_channel::<RecorderFrame>(4);
        let proxy = self.proxy.clone();

        std::thread::Builder::new()
            .name("roger-dev-recorder".to_string())
            .spawn(move || {
                let mut push_err: Option<anyhow::Error> = None;
                while let Ok(frame) = rx.recv() {
                    if push_err.is_none() {
                        if let Err(error) =
                            encoder.push_frame(&frame.rgba, frame.width, frame.height)
                        {
                            push_err = Some(error);
                        }
                    }
                }
                let result = match push_err {
                    Some(error) => Err(error),
                    None => encoder.finish(),
                };
                send(&proxy, NativeAppEvent::RecordingFinished { session: id, result });
            })
            .context("failed starting recording encoder thread")?;

        let now = Instant::now();
        let started_at_ms = now_ms().max(0) as u64;
        let max_duration_secs = format.max_duration_secs();
        let frame_interval = Duration::from_nanos(1_000_000_000 / u64::from(format.fps()));
        self.recording = Some(ActiveRecording {
            session: id,
            format,
            started_at: now,
            max_duration: Duration::from_secs(u64::from(max_duration_secs)),
            frame_interval,
            next_capture: now,
            next_timer_redraw: now + Duration::from_secs(1),
            last_captured_rev: None,
            last_frame_buf: None,
            tx: Some(tx),
        });
        if let Some(session) = self.sessions.get_mut(&id) {
            session.state.now_ms = started_at_ms as i64;
            session.tell(NativeEvent::Capture(CaptureStatus {
                state: CaptureState::Recording,
                started_at_ms: Some(started_at_ms),
                max_duration_secs,
            }));
        }
        self.capture_recording_frame();
        Ok(())
    }

    pub(super) fn stop_recording(&mut self) {
        let Some(mut rec) = self.recording.take() else {
            return;
        };
        drop(rec.tx.take());
        self.encoding_capture = true;
        if let Some(session) = self.sessions.get_mut(&rec.session) {
            session.tell(NativeEvent::Capture(CaptureStatus {
                state: CaptureState::Encoding,
                started_at_ms: None,
                max_duration_secs: rec.format.max_duration_secs(),
            }));
        }
    }

    pub(super) fn stop_recording_for_session(&mut self, id: SessionId) {
        if self
            .recording
            .as_ref()
            .is_some_and(|rec| rec.session == id)
        {
            self.stop_recording();
        }
    }

    pub(super) fn tick_recording(&mut self) {
        let now = Instant::now();
        let (expired, timer_due, frame_due, session_id) = {
            let Some(rec) = self.recording.as_ref() else {
                return;
            };
            (
                now >= rec.started_at + rec.max_duration,
                now >= rec.next_timer_redraw,
                now >= rec.next_capture,
                rec.session,
            )
        };
        if expired {
            self.stop_recording();
            return;
        }
        if timer_due {
            if let Some(rec) = self.recording.as_mut() {
                rec.next_timer_redraw = now + Duration::from_secs(1);
            }
            if let Some(session) = self.sessions.get_mut(&session_id) {
                session.state.now_ms = now_ms();
                session.mark_dirty(LayoutCause::Native);
            }
        }
        if frame_due {
            self.capture_recording_frame();
        }
    }

    fn capture_recording_frame(&mut self) {
        let now = Instant::now();
        let Some(rec) = self.recording.as_mut() else {
            return;
        };
        let next = rec.next_capture + rec.frame_interval;
        rec.next_capture = if next <= now {
            now + rec.frame_interval
        } else {
            next
        };
        let Some(session) = self.sessions.get_mut(&rec.session) else {
            self.stop_recording();
            return;
        };
        let sig = (session.state.state_rev, session.last_viewport);
        let needs_render = rec.last_frame_buf.is_none()
            || rec.last_captured_rev != Some(sig)
            || session.layout_due.is_due()
            || session.redraw_needed
            || session.is_animating()
            || session.input.ui.is_animating();

        let frame = if needs_render {
            match session.capture_rgba(Some(1.0)) {
                Ok((width, height, _, rgba)) => {
                    rec.last_captured_rev = Some(sig);
                    rec.last_frame_buf = Some(RecorderFrame {
                        rgba: rgba.clone(),
                        width,
                        height,
                    });
                    Some(RecorderFrame {
                        rgba,
                        width,
                        height,
                    })
                }
                Err(error) => {
                    tracing::warn!("recording frame capture failed: {error:#}");
                    None
                }
            }
        } else {
            rec.last_frame_buf.as_ref().map(|buf| RecorderFrame {
                rgba: buf.rgba.clone(),
                width: buf.width,
                height: buf.height,
            })
        };

        if let (Some(tx), Some(frame)) = (&rec.tx, frame) {
            let _ = tx.try_send(frame);
        }
    }

    pub(super) fn recording_deadline(&self) -> Option<Instant> {
        self.recording.as_ref().map(|rec| {
            rec.next_capture
                .min(rec.next_timer_redraw)
                .min(rec.started_at + rec.max_duration)
        })
    }

    pub(super) fn recording_finished(
        &mut self,
        id: SessionId,
        result: Result<PathBuf>,
    ) -> Result<()> {
        self.encoding_capture = false;
        if let Some(session) = self.sessions.get_mut(&id) {
            session.tell(NativeEvent::Capture(CaptureStatus::default()));
        }
        match result {
            Ok(path) => {
                if self.native.headless.is_none() {
                    write_files(std::slice::from_ref(&path))?;
                } else {
                    let _ = std::fs::remove_file(&path);
                }
                if let Some(session) = self.sessions.get_mut(&id) {
                    session.tell(NativeEvent::Info(
                        "Recording copied to clipboard".to_string(),
                    ));
                }
                Ok(())
            }
            Err(error) => {
                if let Some(session) = self.sessions.get_mut(&id) {
                    session.tell(NativeEvent::Failed(format!(
                        "Recording failed: {error:#}"
                    )));
                }
                Ok(())
            }
        }
    }
}
