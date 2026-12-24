use crate::models::{AppSettings, ComputeSnapshot};
use chrono::Utc;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use sysinfo::System;
use tokio::sync::Notify;

const ROLLING_WINDOW: usize = 3;
const RESUME_HYSTERESIS_PCT: u8 = 10;
const RESUME_STREAK_REQUIRED: u8 = 2;
const SPAWN_COOLDOWN: Duration = Duration::from_secs(5);
const STARVATION_RAM_SAFETY_CAP_PCT: f32 = 92.0;
const AUTO_PAUSE_GRACE: Duration = Duration::from_secs(15);
const AUTO_PAUSE_COOLDOWN: Duration = Duration::from_secs(30);
const AUTO_RESUME_DWELL: Duration = Duration::from_secs(20);
const POST_PAUSE_SPAWN_COOLDOWN: Duration = Duration::from_secs(10);
const POST_PAUSE_RECOVERY_WINDOW: Duration = Duration::from_secs(300);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoPauseTrigger {
    pub reason: String,
    pub is_ram_safety_cap: bool,
}

#[derive(Default)]
struct MetricHysteresis {
    window: VecDeque<f32>,
    throttled: bool,
    below_resume_streak: u8,
}

impl MetricHysteresis {
    fn push(&mut self, value: f32, max_pct: u8) -> f32 {
        let clamped = value.clamp(0.0, 100.0);
        if self.window.len() == ROLLING_WINDOW {
            self.window.pop_front();
        }
        self.window.push_back(clamped);

        let avg = self.average();
        let cap = max_pct as f32;
        let resume = max_pct.saturating_sub(RESUME_HYSTERESIS_PCT) as f32;

        if self.throttled {
            if clamped <= resume {
                self.below_resume_streak = self.below_resume_streak.saturating_add(1);
                if self.below_resume_streak >= RESUME_STREAK_REQUIRED {
                    self.throttled = false;
                    self.below_resume_streak = 0;
                }
            } else {
                self.below_resume_streak = 0;
            }
        } else if avg >= cap {
            self.throttled = true;
            self.below_resume_streak = 0;
        }

        avg
    }

    fn clear(&mut self) {
        self.window.clear();
        self.throttled = false;
        self.below_resume_streak = 0;
    }

    fn average(&self) -> f32 {
        if self.window.is_empty() {
            return 0.0;
        }
        self.window.iter().sum::<f32>() / self.window.len() as f32
    }
}

struct MonitorInner {
    cpu: MetricHysteresis,
    gpu: MetricHysteresis,
    ram: MetricHysteresis,
    last_spawn_at: Option<Instant>,
    over_cap_since: Option<Instant>,
    ram_safety_over_since: Option<Instant>,
    last_auto_pause_at: Option<Instant>,
    latest: Option<ComputeSnapshot>,
}

impl MonitorInner {
    fn new() -> Self {
        Self {
            cpu: MetricHysteresis::default(),
            gpu: MetricHysteresis::default(),
            ram: MetricHysteresis::default(),
            last_spawn_at: None,
            over_cap_since: None,
            ram_safety_over_since: None,
            last_auto_pause_at: None,
            latest: None,
        }
    }

    fn metric_throttle_reason(&self, settings: &AppSettings) -> Option<String> {
        let format_reason = |label: &str, avg: f32, max_pct: u8| {
            let resume = max_pct.saturating_sub(RESUME_HYSTERESIS_PCT);
            if avg >= max_pct as f32 {
                format!("{label} {avg:.0}% >= {max_pct}% cap")
            } else {
                format!("{label} {avg:.0}% (cooling to <= {resume}%)")
            }
        };

        if self.ram.throttled {
            return Some(format_reason(
                "RAM",
                self.ram.average(),
                settings.compute_max_ram_pct,
            ));
        }
        if self.cpu.throttled {
            return Some(format_reason(
                "CPU",
                self.cpu.average(),
                settings.compute_max_cpu_pct,
            ));
        }
        if self.gpu.throttled && !self.gpu.window.is_empty() {
            return Some(format_reason(
                "GPU",
                self.gpu.average(),
                settings.compute_max_gpu_pct,
            ));
        }
        None
    }

    fn snapshot_throttle_status(
        &self,
        settings: &AppSettings,
        active_tasks: usize,
    ) -> (bool, Option<String>) {
        if !settings.compute_caps_enabled {
            return (false, None);
        }
        if settings.compute_queue_paused {
            return (true, Some("Queue paused".to_string()));
        }
        if active_tasks == 0 {
            let ram = self.ram.average();
            if ram >= STARVATION_RAM_SAFETY_CAP_PCT {
                return (true, Some(format!("RAM {ram:.0}% >= 92% safety cap")));
            }
        }
        if let Some(reason) = self.metric_throttle_reason(settings) {
            return (true, Some(reason));
        }
        if active_tasks >= settings.compute_max_concurrent_tasks as usize {
            return (
                true,
                Some(format!(
                    "Active thread cap ({active_tasks}/{})",
                    settings.compute_max_concurrent_tasks
                )),
            );
        }
        (false, None)
    }

    fn build_snapshot(
        &self,
        settings: &AppSettings,
        active_tasks: usize,
        queued_tasks: usize,
        auto_paused_tasks: usize,
    ) -> ComputeSnapshot {
        let (throttled, throttle_reason) = self.snapshot_throttle_status(settings, active_tasks);
        let base = self.latest.as_ref();
        ComputeSnapshot {
            cpu_pct: base.map(|s| s.cpu_pct).unwrap_or(0.0),
            gpu_pct: base.and_then(|s| s.gpu_pct),
            gpu_memory_used_mb: base.and_then(|s| s.gpu_memory_used_mb),
            ram_pct: base.map(|s| s.ram_pct).unwrap_or(0.0),
            ram_used_gb: base.map(|s| s.ram_used_gb).unwrap_or(0.0),
            ram_total_gb: base.map(|s| s.ram_total_gb).unwrap_or(0.0),
            active_tasks,
            queued_tasks,
            auto_paused_tasks,
            max_cpu_pct: settings.compute_max_cpu_pct,
            max_gpu_pct: settings.compute_max_gpu_pct,
            max_ram_pct: settings.compute_max_ram_pct,
            max_concurrent_tasks: settings.compute_max_concurrent_tasks,
            caps_enabled: settings.compute_caps_enabled,
            queue_paused: settings.compute_queue_paused,
            throttled,
            throttle_reason,
            sampled_at: base
                .map(|s| s.sampled_at.clone())
                .unwrap_or_else(|| Utc::now().to_rfc3339()),
        }
    }
}

pub fn evaluate_thread_cap(settings: &AppSettings, active_tasks: usize) -> Result<(), String> {
    let cap = settings.compute_max_concurrent_tasks as usize;
    if !settings.compute_caps_enabled || active_tasks < cap {
        return Ok(());
    }
    Err(format!("Waiting for a free thread ({active_tasks}/{cap} running)"))
}

pub struct ComputeMonitor {
    system: Mutex<System>,
    inner: Mutex<MonitorInner>,
    changed: Arc<Notify>,
}

impl Default for ComputeMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl ComputeMonitor {
    pub fn new() -> Self {
        let mut system = System::new();
        system.refresh_cpu_usage();
        system.refresh_memory();
        Self {
            system: Mutex::new(system),
            inner: Mutex::new(MonitorInner::new()),
            changed: Arc::new(Notify::new()),
        }
    }

    pub fn latest_snapshot(
        &self,
        settings: &AppSettings,
        active_tasks: usize,
        queued_tasks: usize,
        auto_paused_tasks: usize,
    ) -> ComputeSnapshot {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.build_snapshot(settings, active_tasks, queued_tasks, auto_paused_tasks)
    }

    pub async fn sample_once(
        &self,
        settings: &AppSettings,
        active_tasks: usize,
        queued_tasks: usize,
        auto_paused_tasks: usize,
    ) -> ComputeSnapshot {
        let (gpu_pct, gpu_memory_used_mb) = sample_gpu().await;
        let (cpu_pct, ram_pct, ram_used_gb, ram_total_gb) = {
            let mut system = self.system.lock().unwrap_or_else(|e| e.into_inner());
            system.refresh_cpu_usage();
            system.refresh_memory();
            let cpu = system.global_cpu_usage().clamp(0.0, 100.0);
            let total_bytes = system.total_memory();
            let used_bytes = total_bytes.saturating_sub(system.available_memory());
            let total_gb = total_bytes as f32 / (1024.0 * 1024.0 * 1024.0);
            let used_gb = used_bytes as f32 / (1024.0 * 1024.0 * 1024.0);
            let ram = if total_bytes > 0 {
                (used_bytes as f32 / total_bytes as f32 * 100.0).clamp(0.0, 100.0)
            } else {
                0.0
            };
            (cpu, ram, used_gb, total_gb)
        };

        self.ingest_sample_with_paused(
            cpu_pct,
            gpu_pct,
            gpu_memory_used_mb,
            ram_pct,
            ram_used_gb,
            ram_total_gb,
            settings,
            active_tasks,
            queued_tasks,
            auto_paused_tasks,
        )
    }

    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub fn ingest_sample(
        &self,
        cpu_pct: f32,
        gpu_pct: Option<f32>,
        gpu_memory_used_mb: Option<u64>,
        ram_pct: f32,
        ram_used_gb: f32,
        ram_total_gb: f32,
        settings: &AppSettings,
        active_tasks: usize,
        queued_tasks: usize,
    ) -> ComputeSnapshot {
        self.ingest_sample_with_paused(
            cpu_pct,
            gpu_pct,
            gpu_memory_used_mb,
            ram_pct,
            ram_used_gb,
            ram_total_gb,
            settings,
            active_tasks,
            queued_tasks,
            0,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn ingest_sample_with_paused(
        &self,
        cpu_pct: f32,
        gpu_pct: Option<f32>,
        gpu_memory_used_mb: Option<u64>,
        ram_pct: f32,
        ram_used_gb: f32,
        ram_total_gb: f32,
        settings: &AppSettings,
        active_tasks: usize,
        queued_tasks: usize,
        auto_paused_tasks: usize,
    ) -> ComputeSnapshot {
        self.ingest_sample_at(
            cpu_pct,
            gpu_pct,
            gpu_memory_used_mb,
            ram_pct,
            ram_used_gb,
            ram_total_gb,
            settings,
            active_tasks,
            queued_tasks,
            auto_paused_tasks,
            Instant::now(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn ingest_sample_at(
        &self,
        cpu_pct: f32,
        gpu_pct: Option<f32>,
        gpu_memory_used_mb: Option<u64>,
        ram_pct: f32,
        ram_used_gb: f32,
        ram_total_gb: f32,
        settings: &AppSettings,
        active_tasks: usize,
        queued_tasks: usize,
        auto_paused_tasks: usize,
        now: Instant,
    ) -> ComputeSnapshot {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let cpu_avg = inner.cpu.push(cpu_pct, settings.compute_max_cpu_pct);
        let ram_avg = inner.ram.push(ram_pct, settings.compute_max_ram_pct);
        let (gpu_avg, gpu_mem) = match gpu_pct {
            Some(val) => (
                Some(inner.gpu.push(val, settings.compute_max_gpu_pct)),
                gpu_memory_used_mb,
            ),
            None => {
                inner.gpu.clear();
                (None, None)
            }
        };

        if !settings.compute_caps_enabled
            || !settings.compute_auto_pause_enabled
            || active_tasks == 0
        {
            inner.over_cap_since = None;
            inner.ram_safety_over_since = None;
        } else {
            let any_over_cap = ram_avg >= settings.compute_max_ram_pct as f32
                || cpu_avg >= settings.compute_max_cpu_pct as f32
                || gpu_avg.is_some_and(|g| g >= settings.compute_max_gpu_pct as f32);
            if any_over_cap {
                inner.over_cap_since.get_or_insert(now);
            } else {
                inner.over_cap_since = None;
            }
            if ram_avg >= STARVATION_RAM_SAFETY_CAP_PCT {
                inner.ram_safety_over_since.get_or_insert(now);
            } else {
                inner.ram_safety_over_since = None;
            }
        }

        let (throttled, throttle_reason) = inner.snapshot_throttle_status(settings, active_tasks);
        let snapshot = ComputeSnapshot {
            cpu_pct: cpu_avg,
            gpu_pct: gpu_avg,
            gpu_memory_used_mb: gpu_mem,
            ram_pct: ram_avg,
            ram_used_gb,
            ram_total_gb,
            active_tasks,
            queued_tasks,
            auto_paused_tasks,
            max_cpu_pct: settings.compute_max_cpu_pct,
            max_gpu_pct: settings.compute_max_gpu_pct,
            max_ram_pct: settings.compute_max_ram_pct,
            max_concurrent_tasks: settings.compute_max_concurrent_tasks,
            caps_enabled: settings.compute_caps_enabled,
            queue_paused: settings.compute_queue_paused,
            throttled,
            throttle_reason,
            sampled_at: Utc::now().to_rfc3339(),
        };
        inner.latest = Some(snapshot.clone());
        snapshot
    }

    pub fn evaluate_admission(
        &self,
        settings: &AppSettings,
        active_tasks: usize,
        force_override: bool,
    ) -> Result<(), String> {
        self.evaluate_admission_at(settings, active_tasks, force_override, Instant::now())
    }

    fn evaluate_admission_at(
        &self,
        settings: &AppSettings,
        active_tasks: usize,
        force_override: bool,
        now: Instant,
    ) -> Result<(), String> {
        if force_override {
            return Ok(());
        }
        if !settings.compute_caps_enabled {
            return Ok(());
        }
        if settings.compute_queue_paused {
            return Err("Queue paused".to_string());
        }

        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner
            .last_auto_pause_at
            .is_some_and(|t| now.saturating_duration_since(t) < AUTO_RESUME_DWELL)
        {
            return Err("Cooling after auto-pause (20s)".to_string());
        }
        if active_tasks == 0 {
            let ram = inner.ram.average();
            if ram >= STARVATION_RAM_SAFETY_CAP_PCT {
                return Err(format!("RAM {ram:.0}% >= 92% safety cap"));
            }
            return Ok(());
        }
        if active_tasks >= settings.compute_max_concurrent_tasks as usize {
            return Err(format!(
                "Active thread cap ({active_tasks}/{})",
                settings.compute_max_concurrent_tasks
            ));
        }
        if let Some(reason) = inner.metric_throttle_reason(settings) {
            return Err(reason);
        }
        if let Some(last_spawn) = inner.last_spawn_at {
            let cooldown = if inner
                .last_auto_pause_at
                .is_some_and(|t| now.saturating_duration_since(t) < POST_PAUSE_RECOVERY_WINDOW)
            {
                POST_PAUSE_SPAWN_COOLDOWN
            } else {
                SPAWN_COOLDOWN
            };
            if now.saturating_duration_since(last_spawn) < cooldown {
                return Err(format!("Spawn cooldown ({}s)", cooldown.as_secs()));
            }
        }
        Ok(())
    }

    pub fn evaluate_background_render(&self, settings: &AppSettings) -> Result<(), String> {
        if !settings.compute_caps_enabled {
            return Ok(());
        }
        if settings.compute_queue_paused {
            return Err("Queue paused".to_string());
        }
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let ram = inner.ram.average();
        if ram >= STARVATION_RAM_SAFETY_CAP_PCT {
            return Err(format!("RAM {ram:.0}% >= 92% safety cap"));
        }
        if let Some(reason) = inner.metric_throttle_reason(settings) {
            return Err(reason);
        }
        Ok(())
    }

    pub fn record_spawn(&self) {
        self.record_spawn_at(Instant::now());
    }

    fn record_spawn_at(&self, now: Instant) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.last_spawn_at = Some(now);
    }

    pub fn is_metric_throttled(&self, settings: &AppSettings) -> bool {
        if !settings.compute_caps_enabled {
            return false;
        }
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.ram.average() >= STARVATION_RAM_SAFETY_CAP_PCT
            || inner.metric_throttle_reason(settings).is_some()
    }

    pub fn evaluate_auto_pause(
        &self,
        settings: &AppSettings,
        active_tasks: usize,
    ) -> Option<AutoPauseTrigger> {
        self.evaluate_auto_pause_at(settings, active_tasks, Instant::now())
    }

    fn evaluate_auto_pause_at(
        &self,
        settings: &AppSettings,
        active_tasks: usize,
        now: Instant,
    ) -> Option<AutoPauseTrigger> {
        if !settings.compute_caps_enabled
            || !settings.compute_auto_pause_enabled
            || active_tasks == 0
        {
            return None;
        }
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner
            .last_auto_pause_at
            .is_some_and(|t| now.saturating_duration_since(t) < AUTO_PAUSE_COOLDOWN)
        {
            return None;
        }
        let ram_avg = inner.ram.average();
        if ram_avg >= STARVATION_RAM_SAFETY_CAP_PCT
            && inner
                .ram_safety_over_since
                .is_some_and(|t| now.saturating_duration_since(t) >= AUTO_PAUSE_GRACE)
        {
            return Some(AutoPauseTrigger {
                reason: format!("RAM {ram_avg:.0}% >= 92% safety cap"),
                is_ram_safety_cap: true,
            });
        }
        if active_tasks <= 1 {
            return None;
        }
        if inner
            .over_cap_since
            .is_some_and(|t| now.saturating_duration_since(t) >= AUTO_PAUSE_GRACE)
        {
            let cpu_avg = inner.cpu.average();
            let reason = if ram_avg >= settings.compute_max_ram_pct as f32 {
                Some(format!(
                    "RAM {ram_avg:.0}% >= {}% cap",
                    settings.compute_max_ram_pct
                ))
            } else if cpu_avg >= settings.compute_max_cpu_pct as f32 {
                Some(format!(
                    "CPU {cpu_avg:.0}% >= {}% cap",
                    settings.compute_max_cpu_pct
                ))
            } else if !inner.gpu.window.is_empty()
                && inner.gpu.average() >= settings.compute_max_gpu_pct as f32
            {
                Some(format!(
                    "GPU {:.0}% >= {}% cap",
                    inner.gpu.average(),
                    settings.compute_max_gpu_pct
                ))
            } else {
                None
            };
            return reason.map(|reason| AutoPauseTrigger {
                reason,
                is_ram_safety_cap: false,
            });
        }
        None
    }

    pub fn record_auto_pause(&self) {
        self.record_auto_pause_at(Instant::now());
    }

    fn record_auto_pause_at(&self, now: Instant) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.last_auto_pause_at = Some(now);
        inner.over_cap_since = None;
        inner.ram_safety_over_since = None;
    }

    pub fn notify_change(&self) {
        self.changed.notify_one();
    }

    pub fn changed_notify(&self) -> Arc<Notify> {
        Arc::clone(&self.changed)
    }
}

#[cfg(target_os = "macos")]
async fn sample_gpu() -> (Option<f32>, Option<u64>) {
    if crate::sandbox_mode::enabled() {
        return (None, None);
    }
    let output = tokio::time::timeout(
        Duration::from_millis(1500),
        tokio::process::Command::new("ioreg")
            .args(["-r", "-d", "1", "-w", "0", "-c", "IOAccelerator"])
            .output(),
    )
    .await;

    let Ok(Ok(output)) = output else {
        return (None, None);
    };
    if !output.status.success() {
        return (None, None);
    }
    let text = String::from_utf8_lossy(&output.stdout);
    parse_ioaccelerator_stats(&text)
}

#[cfg(not(target_os = "macos"))]
async fn sample_gpu() -> (Option<f32>, Option<u64>) {
    (None, None)
}

pub fn parse_ioaccelerator_stats(output: &str) -> (Option<f32>, Option<u64>) {
    let mut best_util: Option<f32> = None;
    let mut best_mem_mb: Option<u64> = None;

    for block in extract_perf_stats_blocks(output) {
        if let Some(util) = extract_numeric_field(block, "Device Utilization %") {
            let pct = (util as f32).clamp(0.0, 100.0);
            best_util = Some(best_util.map_or(pct, |cur| cur.max(pct)));
        }
        if let Some(bytes) = extract_numeric_field(block, "In use system memory") {
            let mb = (bytes.max(0.0) as u64) / (1024 * 1024);
            best_mem_mb = Some(best_mem_mb.map_or(mb, |cur| cur.max(mb)));
        }
    }

    (best_util, best_mem_mb)
}

fn extract_perf_stats_blocks(output: &str) -> Vec<&str> {
    let marker = "\"PerformanceStatistics\"";
    let mut blocks = Vec::new();
    let mut cursor = 0;

    while let Some(rel_idx) = output[cursor..].find(marker) {
        let after_marker = cursor + rel_idx + marker.len();
        let rest = &output[after_marker..];
        let trimmed = rest.trim_start();
        let Some(after_eq) = trimmed.strip_prefix('=') else {
            cursor = after_marker;
            continue;
        };
        let after_eq_trimmed = after_eq.trim_start();
        if !after_eq_trimmed.starts_with('{') {
            cursor = after_marker;
            continue;
        }
        let brace_offset = output.len() - after_eq_trimmed.len();
        let mut depth = 0usize;
        let mut end = None;
        for (i, ch) in output[brace_offset..].char_indices() {
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(brace_offset + i);
                        break;
                    }
                }
                _ => {}
            }
        }
        if let Some(end_idx) = end {
            blocks.push(&output[brace_offset + 1..end_idx]);
            cursor = end_idx + 1;
        } else {
            break;
        }
    }

    blocks
}

fn extract_numeric_field(block: &str, key: &str) -> Option<f64> {
    let needle = format!("\"{key}\"");
    let start = block.find(&needle)? + needle.len();
    let after_eq = block[start..].trim_start().strip_prefix('=')?;
    let val_str = after_eq.trim_start();
    let mut end = 0;
    let mut seen_dot = false;
    for (i, ch) in val_str.char_indices() {
        if ch.is_ascii_digit() {
            end = i + ch.len_utf8();
        } else if ch == '.' && !seen_dot {
            seen_dot = true;
            end = i + ch.len_utf8();
        } else {
            break;
        }
    }
    if end == 0 {
        return None;
    }
    val_str[..end].parse::<f64>().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn default_settings() -> AppSettings {
        AppSettings {
            compute_caps_enabled: true,
            compute_auto_pause_enabled: true,
            compute_max_cpu_pct: 90,
            compute_max_gpu_pct: 85,
            compute_max_ram_pct: 85,
            compute_max_concurrent_tasks: 4,
            compute_queue_paused: false,
            ..AppSettings::default()
        }
    }

    #[test]
    fn parses_realistic_ioaccelerator_output() {
        let sample = r#"
+-o AGXAcceleratorG14X  <class AGXAcceleratorG14X, id 0x1000002d2, registered, matched, active, busy 0 (1234 ms), retain 15>
  {
    "IOClass" = "AGXAcceleratorG14X"
    "PerformanceStatistics" = {"Alloc system memory"=2147483648,"In use system memory"=1073741824,"Renderer Utilization %"=20,"Tiler Utilization %"=5,"Device Utilization %"=37}
  }
"#;
        let (util, mem_mb) = parse_ioaccelerator_stats(sample);
        assert_eq!(util, Some(37.0));
        assert_eq!(mem_mb, Some(1024));
    }

    #[test]
    fn parses_empty_or_missing_ioaccelerator_output() {
        assert_eq!(parse_ioaccelerator_stats(""), (None, None));
        assert_eq!(
            parse_ioaccelerator_stats(r#"{"IOClass" = "Other"}"#),
            (None, None)
        );
        assert_eq!(
            parse_ioaccelerator_stats(r#"{"PerformanceStatistics" = {"Other"=1}}"#),
            (None, None)
        );
    }

    #[test]
    fn ram_hysteresis_requires_two_consecutive_samples_below_resume_band() {
        let monitor = ComputeMonitor::new();
        let settings = default_settings();

        monitor.ingest_sample(10.0, None, None, 86.0, 27.5, 32.0, &settings, 1, 0);
        let err = monitor
            .evaluate_admission(&settings, 1, false)
            .expect_err("should throttle at >= 85% RAM");
        assert!(err.starts_with("RAM "), "unexpected reason: {err}");

        monitor.ingest_sample(10.0, None, None, 78.0, 25.0, 32.0, &settings, 1, 0);
        assert!(monitor.evaluate_admission(&settings, 1, false).is_err());

        monitor.ingest_sample(10.0, None, None, 75.0, 24.0, 32.0, &settings, 1, 0);
        assert!(monitor.evaluate_admission(&settings, 1, false).is_err());

        monitor.ingest_sample(10.0, None, None, 74.0, 23.7, 32.0, &settings, 1, 0);
        assert!(monitor.evaluate_admission(&settings, 1, false).is_ok());
    }

    #[test]
    fn starvation_guard_allows_zero_active_until_92_ram() {
        let monitor = ComputeMonitor::new();
        let settings = default_settings();

        monitor.ingest_sample(10.0, None, None, 88.0, 28.0, 32.0, &settings, 0, 1);
        assert!(monitor.evaluate_admission(&settings, 0, false).is_ok());
        assert!(monitor.evaluate_admission(&settings, 1, false).is_err());

        monitor.ingest_sample(10.0, None, None, 95.0, 30.4, 32.0, &settings, 0, 1);
        monitor.ingest_sample(10.0, None, None, 96.0, 30.7, 32.0, &settings, 0, 1);
        let err = monitor
            .evaluate_admission(&settings, 0, false)
            .expect_err("should block at >= 92% RAM");
        assert!(err.contains("92%"), "unexpected reason: {err}");
    }

    #[test]
    fn active_thread_cap_and_force_override() {
        let monitor = ComputeMonitor::new();
        let settings = default_settings();
        monitor.ingest_sample(10.0, None, None, 40.0, 12.8, 32.0, &settings, 4, 1);

        let err = monitor
            .evaluate_admission(&settings, 4, false)
            .expect_err("should block at 4/4");
        assert_eq!(err, "Active thread cap (4/4)");
        assert!(monitor.evaluate_admission(&settings, 4, true).is_ok());
    }

    #[test]
    fn thread_cap_ignores_pause_and_disabled_caps() {
        let mut settings = default_settings();
        settings.compute_queue_paused = true;
        assert!(evaluate_thread_cap(&settings, 3).is_ok());
        assert_eq!(
            evaluate_thread_cap(&settings, 4),
            Err("Waiting for a free thread (4/4 running)".to_string())
        );
        settings.compute_caps_enabled = false;
        assert!(evaluate_thread_cap(&settings, 10).is_ok());
    }

    #[test]
    fn paused_and_disabled_caps() {
        let monitor = ComputeMonitor::new();
        let mut settings = default_settings();
        settings.compute_queue_paused = true;
        monitor.ingest_sample(10.0, None, None, 20.0, 6.4, 32.0, &settings, 0, 1);

        assert_eq!(
            monitor.evaluate_admission(&settings, 0, false),
            Err("Queue paused".to_string())
        );
        assert!(monitor.evaluate_admission(&settings, 0, true).is_ok());

        settings.compute_caps_enabled = false;
        assert!(monitor.evaluate_admission(&settings, 0, false).is_ok());
        assert!(monitor.evaluate_admission(&settings, 10, false).is_ok());
    }

    #[test]
    fn unavailable_gpu_never_blocks() {
        let monitor = ComputeMonitor::new();
        let settings = default_settings();

        monitor.ingest_sample(
            10.0,
            Some(95.0),
            Some(4096),
            40.0,
            12.8,
            32.0,
            &settings,
            1,
            0,
        );
        assert!(monitor.evaluate_admission(&settings, 1, false).is_err());

        let snap = monitor.ingest_sample(10.0, None, None, 40.0, 12.8, 32.0, &settings, 1, 0);
        assert_eq!(snap.gpu_pct, None);
        assert_eq!(snap.gpu_memory_used_mb, None);
        assert!(monitor.evaluate_admission(&settings, 1, false).is_ok());
    }

    #[test]
    fn background_render_enforces_hysteresis_with_zero_active_tasks() {
        let settings = default_settings();

        let ram_monitor = ComputeMonitor::new();
        ram_monitor.ingest_sample(10.0, None, None, 86.0, 27.5, 32.0, &settings, 0, 0);
        let err = ram_monitor
            .evaluate_background_render(&settings)
            .expect_err("should throttle RAM even when active_tasks == 0");
        assert!(err.starts_with("RAM "), "unexpected reason: {err}");
        ram_monitor.ingest_sample(10.0, None, None, 74.0, 23.7, 32.0, &settings, 0, 0);
        assert!(ram_monitor.evaluate_background_render(&settings).is_err());
        ram_monitor.ingest_sample(10.0, None, None, 73.0, 23.4, 32.0, &settings, 0, 0);
        assert!(ram_monitor.evaluate_background_render(&settings).is_ok());

        let cpu_monitor = ComputeMonitor::new();
        cpu_monitor.ingest_sample(95.0, None, None, 40.0, 12.8, 32.0, &settings, 0, 0);
        let err = cpu_monitor
            .evaluate_background_render(&settings)
            .expect_err("should throttle CPU even when active_tasks == 0");
        assert!(err.starts_with("CPU "), "unexpected reason: {err}");
        cpu_monitor.ingest_sample(50.0, None, None, 40.0, 12.8, 32.0, &settings, 0, 0);
        assert!(cpu_monitor.evaluate_background_render(&settings).is_err());
        cpu_monitor.ingest_sample(50.0, None, None, 40.0, 12.8, 32.0, &settings, 0, 0);
        assert!(cpu_monitor.evaluate_background_render(&settings).is_ok());

        let gpu_monitor = ComputeMonitor::new();
        gpu_monitor.ingest_sample(10.0, Some(90.0), None, 40.0, 12.8, 32.0, &settings, 0, 0);
        let err = gpu_monitor
            .evaluate_background_render(&settings)
            .expect_err("should throttle GPU even when active_tasks == 0");
        assert!(err.starts_with("GPU "), "unexpected reason: {err}");
        gpu_monitor.ingest_sample(10.0, Some(70.0), None, 40.0, 12.8, 32.0, &settings, 0, 0);
        assert!(gpu_monitor.evaluate_background_render(&settings).is_err());
        gpu_monitor.ingest_sample(10.0, Some(70.0), None, 40.0, 12.8, 32.0, &settings, 0, 0);
        assert!(gpu_monitor.evaluate_background_render(&settings).is_ok());
    }

    #[test]
    fn background_render_rejects_pause_and_ignores_disabled_and_task_cap() {
        let monitor = ComputeMonitor::new();
        let mut settings = default_settings();
        settings.compute_max_concurrent_tasks = 1;
        monitor.ingest_sample(10.0, None, None, 40.0, 12.8, 32.0, &settings, 4, 0);

        assert!(monitor.evaluate_background_render(&settings).is_ok());

        settings.compute_queue_paused = true;
        assert_eq!(
            monitor.evaluate_background_render(&settings),
            Err("Queue paused".to_string())
        );

        monitor.ingest_sample(99.0, Some(99.0), None, 98.0, 31.3, 32.0, &settings, 4, 0);
        settings.compute_caps_enabled = false;
        assert!(monitor.evaluate_background_render(&settings).is_ok());
    }

    #[test]
    fn auto_pause_ignores_short_spikes_even_with_rapid_samples() {
        let monitor = ComputeMonitor::new();
        let settings = default_settings();
        let base = Instant::now();

        for sec in 0..15 {
            monitor.ingest_sample_at(
                95.0,
                None,
                None,
                40.0,
                12.8,
                32.0,
                &settings,
                2,
                0,
                0,
                base + Duration::from_secs(sec),
            );
            assert_eq!(
                monitor.evaluate_auto_pause_at(&settings, 2, base + Duration::from_secs(sec)),
                None
            );
        }

        monitor.ingest_sample_at(
            95.0,
            None,
            None,
            40.0,
            12.8,
            32.0,
            &settings,
            2,
            0,
            0,
            base + Duration::from_secs(14),
        );
        assert_eq!(
            monitor.evaluate_auto_pause_at(&settings, 2, base + Duration::from_secs(14)),
            None
        );

        monitor.ingest_sample_at(
            10.0,
            None,
            None,
            40.0,
            12.8,
            32.0,
            &settings,
            2,
            0,
            0,
            base + Duration::from_secs(14),
        );
        monitor.ingest_sample_at(
            10.0,
            None,
            None,
            40.0,
            12.8,
            32.0,
            &settings,
            2,
            0,
            0,
            base + Duration::from_secs(15),
        );
        assert_eq!(
            monitor.evaluate_auto_pause_at(&settings, 2, base + Duration::from_secs(20)),
            None
        );
    }

    #[test]
    fn auto_pause_triggers_after_grace_in_metric_priority_order() {
        let settings = default_settings();
        let base = Instant::now();

        let ram_monitor = ComputeMonitor::new();
        ram_monitor.ingest_sample_at(95.0, Some(95.0), None, 88.0, 28.0, 32.0, &settings, 2, 0, 0, base);
        assert_eq!(
            ram_monitor.evaluate_auto_pause_at(&settings, 2, base + Duration::from_secs(15)),
            Some(AutoPauseTrigger {
                reason: "RAM 88% >= 85% cap".to_string(),
                is_ram_safety_cap: false,
            })
        );

        let cpu_monitor = ComputeMonitor::new();
        cpu_monitor.ingest_sample_at(95.0, Some(95.0), None, 40.0, 12.8, 32.0, &settings, 3, 0, 0, base);
        assert_eq!(
            cpu_monitor.evaluate_auto_pause_at(&settings, 3, base + Duration::from_secs(15)),
            Some(AutoPauseTrigger {
                reason: "CPU 95% >= 90% cap".to_string(),
                is_ram_safety_cap: false,
            })
        );

        let gpu_monitor = ComputeMonitor::new();
        gpu_monitor.ingest_sample_at(10.0, Some(90.0), Some(2048), 40.0, 12.8, 32.0, &settings, 2, 0, 0, base);
        assert_eq!(
            gpu_monitor.evaluate_auto_pause_at(&settings, 2, base + Duration::from_secs(15)),
            Some(AutoPauseTrigger {
                reason: "GPU 90% >= 85% cap".to_string(),
                is_ram_safety_cap: false,
            })
        );
    }

    #[test]
    fn auto_pause_enforces_30s_cooldown_after_record() {
        let monitor = ComputeMonitor::new();
        let settings = default_settings();
        let base = Instant::now();

        monitor.ingest_sample_at(95.0, None, None, 40.0, 12.8, 32.0, &settings, 2, 0, 0, base);
        let t1 = base + Duration::from_secs(15);
        assert!(monitor.evaluate_auto_pause_at(&settings, 2, t1).is_some());

        monitor.record_auto_pause_at(t1);
        monitor.ingest_sample_at(95.0, None, None, 40.0, 12.8, 32.0, &settings, 2, 0, 1, t1);
        monitor.ingest_sample_at(
            95.0,
            None,
            None,
            40.0,
            12.8,
            32.0,
            &settings,
            2,
            0,
            1,
            t1 + Duration::from_secs(20),
        );
        assert_eq!(
            monitor.evaluate_auto_pause_at(&settings, 2, t1 + Duration::from_secs(29)),
            None
        );
        assert!(monitor
            .evaluate_auto_pause_at(&settings, 2, t1 + Duration::from_secs(30))
            .is_some());
    }

    #[test]
    fn auto_pause_minimum_floor_keeps_last_task_until_92_ram() {
        let monitor = ComputeMonitor::new();
        let settings = default_settings();
        let base = Instant::now();

        monitor.ingest_sample_at(99.0, Some(99.0), None, 89.0, 28.5, 32.0, &settings, 1, 0, 0, base);
        assert_eq!(
            monitor.evaluate_auto_pause_at(&settings, 1, base + Duration::from_secs(20)),
            None
        );

        let ram_base = base + Duration::from_secs(25);
        for i in 0..3 {
            monitor.ingest_sample_at(
                10.0,
                None,
                None,
                95.0,
                30.4,
                32.0,
                &settings,
                1,
                0,
                0,
                ram_base + Duration::from_secs(i),
            );
        }
        assert_eq!(
            monitor.evaluate_auto_pause_at(&settings, 1, ram_base + Duration::from_secs(14)),
            None
        );
        assert_eq!(
            monitor.evaluate_auto_pause_at(&settings, 1, ram_base + Duration::from_secs(15)),
            Some(AutoPauseTrigger {
                reason: "RAM 95% >= 92% safety cap".to_string(),
                is_ram_safety_cap: true,
            })
        );
    }

    #[test]
    fn auto_pause_disabled_and_caps_disabled_clear_timers() {
        let base = Instant::now();
        let settings = default_settings();

        let monitor = ComputeMonitor::new();
        monitor.ingest_sample_at(95.0, None, None, 95.0, 30.4, 32.0, &settings, 2, 0, 0, base);

        let mut no_auto_pause = settings.clone();
        no_auto_pause.compute_auto_pause_enabled = false;
        assert_eq!(
            monitor.evaluate_auto_pause_at(&no_auto_pause, 2, base + Duration::from_secs(20)),
            None
        );
        monitor.ingest_sample_at(
            95.0,
            None,
            None,
            95.0,
            30.4,
            32.0,
            &no_auto_pause,
            2,
            0,
            0,
            base + Duration::from_secs(20),
        );
        assert_eq!(
            monitor.evaluate_auto_pause_at(&settings, 2, base + Duration::from_secs(21)),
            None
        );

        monitor.ingest_sample_at(
            95.0,
            None,
            None,
            95.0,
            30.4,
            32.0,
            &settings,
            2,
            0,
            0,
            base + Duration::from_secs(22),
        );
        let mut caps_off = settings.clone();
        caps_off.compute_caps_enabled = false;
        assert_eq!(
            monitor.evaluate_auto_pause_at(&caps_off, 2, base + Duration::from_secs(40)),
            None
        );
        monitor.ingest_sample_at(
            95.0,
            None,
            None,
            95.0,
            30.4,
            32.0,
            &caps_off,
            2,
            0,
            0,
            base + Duration::from_secs(40),
        );
        assert_eq!(
            monitor.evaluate_auto_pause_at(&settings, 2, base + Duration::from_secs(41)),
            None
        );
    }

    #[test]
    fn admission_enforces_20s_resume_dwell_and_10s_post_pause_spawn_cooldown() {
        let monitor = ComputeMonitor::new();
        let settings = default_settings();
        let base = Instant::now();

        monitor.ingest_sample_at(10.0, None, None, 40.0, 12.8, 32.0, &settings, 1, 0, 0, base);
        assert!(monitor.evaluate_admission_at(&settings, 0, false, base).is_ok());

        monitor.record_auto_pause_at(base);
        assert_eq!(
            monitor.evaluate_admission_at(&settings, 0, false, base + Duration::from_secs(10)),
            Err("Cooling after auto-pause (20s)".to_string())
        );
        assert_eq!(
            monitor.evaluate_admission_at(&settings, 1, false, base + Duration::from_secs(19)),
            Err("Cooling after auto-pause (20s)".to_string())
        );
        assert!(monitor
            .evaluate_admission_at(&settings, 0, false, base + Duration::from_secs(20))
            .is_ok());
        assert!(monitor
            .evaluate_admission_at(&settings, 1, false, base + Duration::from_secs(20))
            .is_ok());

        let spawn_at = base + Duration::from_secs(20);
        monitor.record_spawn_at(spawn_at);
        assert_eq!(
            monitor.evaluate_admission_at(&settings, 1, false, spawn_at + Duration::from_secs(9)),
            Err("Spawn cooldown (10s)".to_string())
        );
        assert!(monitor
            .evaluate_admission_at(&settings, 1, false, spawn_at + Duration::from_secs(10))
            .is_ok());

        let after_window = base + Duration::from_secs(300);
        monitor.record_spawn_at(after_window);
        assert_eq!(
            monitor.evaluate_admission_at(
                &settings,
                1,
                false,
                after_window + Duration::from_secs(4)
            ),
            Err("Spawn cooldown (5s)".to_string())
        );
        assert!(monitor
            .evaluate_admission_at(
                &settings,
                1,
                false,
                after_window + Duration::from_secs(5)
            )
            .is_ok());
    }

    #[test]
    fn is_metric_throttled_reflects_metrics_not_queue_pause_or_thread_cap() {
        let mut settings = default_settings();

        let idle_monitor = ComputeMonitor::new();
        idle_monitor.ingest_sample(10.0, None, None, 40.0, 12.8, 32.0, &settings, 4, 1);
        assert!(!idle_monitor.is_metric_throttled(&settings));

        settings.compute_queue_paused = true;
        assert!(!idle_monitor.is_metric_throttled(&settings));
        settings.compute_queue_paused = false;

        let ram_monitor = ComputeMonitor::new();
        ram_monitor.ingest_sample(10.0, None, None, 86.0, 27.5, 32.0, &settings, 1, 0);
        assert!(ram_monitor.is_metric_throttled(&settings));

        let cpu_monitor = ComputeMonitor::new();
        cpu_monitor.ingest_sample(92.0, None, None, 40.0, 12.8, 32.0, &settings, 1, 0);
        assert!(cpu_monitor.is_metric_throttled(&settings));

        let gpu_monitor = ComputeMonitor::new();
        gpu_monitor.ingest_sample(10.0, Some(90.0), None, 40.0, 12.8, 32.0, &settings, 1, 0);
        assert!(gpu_monitor.is_metric_throttled(&settings));

        let mut caps_off = settings.clone();
        caps_off.compute_caps_enabled = false;
        assert!(!ram_monitor.is_metric_throttled(&caps_off));
    }
}
