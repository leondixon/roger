use roger_backend_models::models::{AppSettings, ComputeSnapshot};
use roger_protocol::{LoadCaps, LoadStage, WorkerLoad};
use chrono::Utc;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use sysinfo::System;
use tokio::sync::Notify;

const ROLLING_WINDOW: usize = 3;
const RESUME_HYSTERESIS_PCT: u8 = 10;
const RESUME_STREAK_REQUIRED: u8 = 2;
const SPAWN_COOLDOWN: Duration = Duration::from_secs(5);
pub const STARVATION_RAM_SAFETY_CAP_PCT: f32 = 92.0;
const AUTO_PAUSE_GRACE: Duration = Duration::from_secs(15);
const RAM_PAUSE_GRACE: Duration = Duration::from_secs(15);
const CPU_GPU_PAUSE_GRACE: Duration = Duration::from_secs(120);
const AUTO_PAUSE_COOLDOWN: Duration = Duration::from_secs(30);
const AUTO_RESUME_DWELL: Duration = Duration::from_secs(20);
const POST_PAUSE_SPAWN_COOLDOWN: Duration = Duration::from_secs(10);
const POST_PAUSE_RECOVERY_WINDOW: Duration = Duration::from_secs(300);

#[derive(Debug, Clone, Default, PartialEq)]
pub struct GpuSample {
    pub pct: Option<f32>,
    pub memory_used_mb: Option<u64>,
    pub memory_total_mb: Option<u64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RawComputeSample {
    pub cpu_pct: f32,
    pub gpu_pct: Option<f32>,
    pub gpu_memory_used_mb: Option<u64>,
    pub gpu_memory_total_mb: Option<u64>,
    pub ram_pct: f32,
    pub ram_used_gb: f32,
    pub ram_total_gb: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WorkerLoadSnapshot {
    pub cpu_pct: f32,
    pub gpu_pct: Option<f32>,
    pub gpu_memory_used_mb: Option<u64>,
    pub gpu_memory_total_mb: Option<u64>,
    pub ram_pct: f32,
    pub ram_used_gb: f32,
    pub ram_total_gb: f32,
    pub load: WorkerLoad,
    pub ram_throttled: bool,
    pub sampled_at: String,
}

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
    ram_over_cap_since: Option<Instant>,
    cpu_over_cap_since: Option<Instant>,
    gpu_over_cap_since: Option<Instant>,
    ram_safety_over_since: Option<Instant>,
    last_auto_pause_at: Option<Instant>,
    load_stage: LoadStage,
    load_stage_since: Option<String>,
    gpu_memory_total_mb: Option<u64>,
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
            ram_over_cap_since: None,
            cpu_over_cap_since: None,
            gpu_over_cap_since: None,
            ram_safety_over_since: None,
            last_auto_pause_at: None,
            load_stage: LoadStage::Open,
            load_stage_since: None,
            gpu_memory_total_mb: None,
            latest: None,
        }
    }

    fn load_caps(settings: &AppSettings) -> LoadCaps {
        LoadCaps {
            cpu_pct: settings.compute_max_cpu_pct,
            gpu_pct: settings.compute_max_gpu_pct,
            ram_pct: settings.compute_max_ram_pct,
        }
    }

    fn evaluate_load_stage(
        &self,
        settings: &AppSettings,
        now: Instant,
    ) -> (LoadStage, Option<String>) {
        if !settings.compute_caps_enabled {
            return (LoadStage::Open, None);
        }

        let ram_avg = self.ram.average();
        let cpu_avg = self.cpu.average();
        let gpu_avg = (!self.gpu.window.is_empty()).then(|| self.gpu.average());

        if settings.compute_auto_pause_enabled {
            if ram_avg >= settings.compute_max_ram_pct as f32
                && self
                    .ram_over_cap_since
                    .is_some_and(|t| now.saturating_duration_since(t) >= RAM_PAUSE_GRACE)
            {
                return (
                    LoadStage::Pausing,
                    Some(format!(
                        "RAM {ram_avg:.0}% >= {}% cap",
                        settings.compute_max_ram_pct
                    )),
                );
            }
            if cpu_avg >= settings.compute_max_cpu_pct as f32
                && self
                    .cpu_over_cap_since
                    .is_some_and(|t| now.saturating_duration_since(t) >= CPU_GPU_PAUSE_GRACE)
            {
                return (
                    LoadStage::Pausing,
                    Some(format!(
                        "CPU {cpu_avg:.0}% >= {}% cap",
                        settings.compute_max_cpu_pct
                    )),
                );
            }
            if let Some(gpu) = gpu_avg {
                if gpu >= settings.compute_max_gpu_pct as f32
                    && self
                        .gpu_over_cap_since
                        .is_some_and(|t| now.saturating_duration_since(t) >= CPU_GPU_PAUSE_GRACE)
                {
                    return (
                        LoadStage::Pausing,
                        Some(format!(
                            "GPU {gpu:.0}% >= {}% cap",
                            settings.compute_max_gpu_pct
                        )),
                    );
                }
            }
        }

        if let Some(reason) = self.metric_throttle_reason(settings) {
            return (LoadStage::Holding, Some(reason));
        }

        (LoadStage::Open, None)
    }

    fn build_worker_load_snapshot(
        &self,
        settings: &AppSettings,
        stage: LoadStage,
        reason: Option<String>,
    ) -> WorkerLoadSnapshot {
        let base = self.latest.as_ref();
        let since = if stage == LoadStage::Open {
            None
        } else {
            self.load_stage_since.clone()
        };
        WorkerLoadSnapshot {
            cpu_pct: base.map(|s| s.cpu_pct).unwrap_or(0.0),
            gpu_pct: base.and_then(|s| s.gpu_pct),
            gpu_memory_used_mb: base.and_then(|s| s.gpu_memory_used_mb),
            gpu_memory_total_mb: self.gpu_memory_total_mb,
            ram_pct: base.map(|s| s.ram_pct).unwrap_or(0.0),
            ram_used_gb: base.map(|s| s.ram_used_gb).unwrap_or(0.0),
            ram_total_gb: base.map(|s| s.ram_total_gb).unwrap_or(0.0),
            load: WorkerLoad {
                stage,
                reason,
                since,
                caps: Self::load_caps(settings),
            },
            ram_throttled: settings.compute_caps_enabled && self.ram.throttled,
            sampled_at: base
                .map(|s| s.sampled_at.clone())
                .unwrap_or_else(|| Utc::now().to_rfc3339()),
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
        Self {
            system: Mutex::new(System::new()),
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

    pub fn has_sample(&self) -> bool {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.latest.is_some()
    }

    pub fn latest_worker_load(&self, settings: &AppSettings) -> WorkerLoadSnapshot {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let (stage, reason) = inner.evaluate_load_stage(settings, Instant::now());
        inner.build_worker_load_snapshot(settings, stage, reason)
    }

    pub async fn sample_raw(&self) -> RawComputeSample {
        let gpu = sample_gpu().await;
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
        RawComputeSample {
            cpu_pct,
            gpu_pct: gpu.pct,
            gpu_memory_used_mb: gpu.memory_used_mb,
            gpu_memory_total_mb: gpu.memory_total_mb,
            ram_pct,
            ram_used_gb,
            ram_total_gb,
        }
    }

    pub async fn sample_worker_load(
        &self,
        settings: &AppSettings,
        active_tasks: usize,
    ) -> WorkerLoadSnapshot {
        let raw = self.sample_raw().await;
        self.ingest_worker_sample_at(raw, settings, active_tasks, Instant::now())
    }

    pub fn ingest_worker_sample_at(
        &self,
        sample: RawComputeSample,
        settings: &AppSettings,
        active_tasks: usize,
        now: Instant,
    ) -> WorkerLoadSnapshot {
        let (_snap, worker_load) = self.ingest_sample_full_at(
            sample,
            settings,
            active_tasks,
            0,
            0,
            now,
        );
        worker_load
    }

    pub async fn sample_once(
        &self,
        settings: &AppSettings,
        active_tasks: usize,
        queued_tasks: usize,
        auto_paused_tasks: usize,
    ) -> ComputeSnapshot {
        let raw = self.sample_raw().await;
        self.ingest_sample_full_at(
            raw,
            settings,
            active_tasks,
            queued_tasks,
            auto_paused_tasks,
            Instant::now(),
        )
        .0
    }

    #[expect(clippy::too_many_arguments, reason = "internal helper with explicit parameters")]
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

    #[expect(clippy::too_many_arguments, reason = "internal helper with explicit parameters")]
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

    #[expect(clippy::too_many_arguments, reason = "internal helper with explicit parameters")]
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
        self.ingest_sample_full_at(
            RawComputeSample {
                cpu_pct,
                gpu_pct,
                gpu_memory_used_mb,
                gpu_memory_total_mb: None,
                ram_pct,
                ram_used_gb,
                ram_total_gb,
            },
            settings,
            active_tasks,
            queued_tasks,
            auto_paused_tasks,
            now,
        )
        .0
    }

    fn ingest_sample_full_at(
        &self,
        sample: RawComputeSample,
        settings: &AppSettings,
        active_tasks: usize,
        queued_tasks: usize,
        auto_paused_tasks: usize,
        now: Instant,
    ) -> (ComputeSnapshot, WorkerLoadSnapshot) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let cpu_avg = inner.cpu.push(sample.cpu_pct, settings.compute_max_cpu_pct);
        let ram_avg = inner.ram.push(sample.ram_pct, settings.compute_max_ram_pct);
        let gpu_avg = match sample.gpu_pct {
            Some(val) => Some(inner.gpu.push(val, settings.compute_max_gpu_pct)),
            None => {
                inner.gpu.clear();
                None
            }
        };
        let gpu_mem = sample.gpu_memory_used_mb;
        inner.gpu_memory_total_mb = sample.gpu_memory_total_mb;

        if !settings.compute_caps_enabled {
            inner.ram_over_cap_since = None;
            inner.cpu_over_cap_since = None;
            inner.gpu_over_cap_since = None;
        } else {
            if ram_avg >= settings.compute_max_ram_pct as f32 {
                inner.ram_over_cap_since.get_or_insert(now);
            } else {
                inner.ram_over_cap_since = None;
            }
            if cpu_avg >= settings.compute_max_cpu_pct as f32 {
                inner.cpu_over_cap_since.get_or_insert(now);
            } else {
                inner.cpu_over_cap_since = None;
            }
            if gpu_avg.is_some_and(|g| g >= settings.compute_max_gpu_pct as f32) {
                inner.gpu_over_cap_since.get_or_insert(now);
            } else {
                inner.gpu_over_cap_since = None;
            }
        }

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

        let (stage, load_reason) = inner.evaluate_load_stage(settings, now);
        let sampled_at = Utc::now().to_rfc3339();
        if stage == LoadStage::Open {
            inner.load_stage = LoadStage::Open;
            inner.load_stage_since = None;
        } else if inner.load_stage != stage {
            inner.load_stage = stage;
            inner.load_stage_since = Some(sampled_at.clone());
        } else if inner.load_stage_since.is_none() {
            inner.load_stage_since = Some(sampled_at.clone());
        }

        let (throttled, throttle_reason) = inner.snapshot_throttle_status(settings, active_tasks);
        let snapshot = ComputeSnapshot {
            cpu_pct: cpu_avg,
            gpu_pct: gpu_avg,
            gpu_memory_used_mb: gpu_mem,
            ram_pct: ram_avg,
            ram_used_gb: sample.ram_used_gb,
            ram_total_gb: sample.ram_total_gb,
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
            sampled_at,
        };
        inner.latest = Some(snapshot.clone());
        let worker_load = inner.build_worker_load_snapshot(settings, stage, load_reason);
        (snapshot, worker_load)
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
async fn sample_gpu() -> GpuSample {
    if roger_backend_models::sandbox_env::sandbox_enabled() {
        return GpuSample::default();
    }
    let output = tokio::time::timeout(
        Duration::from_millis(1500),
        tokio::process::Command::new("ioreg")
            .args(["-r", "-d", "1", "-w", "0", "-c", "IOAccelerator"])
            .output(),
    )
    .await;

    let Ok(Ok(output)) = output else {
        return GpuSample::default();
    };
    if !output.status.success() {
        return GpuSample::default();
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let (pct, memory_used_mb) = parse_ioaccelerator_stats(&text);
    GpuSample {
        pct,
        memory_used_mb,
        memory_total_mb: None,
    }
}

#[cfg(target_os = "linux")]
async fn sample_gpu() -> GpuSample {
    if roger_backend_models::sandbox_env::sandbox_enabled() {
        return GpuSample::default();
    }
    if let Ok(Ok(output)) = tokio::time::timeout(
        Duration::from_millis(1500),
        tokio::process::Command::new("nvidia-smi")
            .args([
                "--query-gpu=utilization.gpu,memory.used,memory.total",
                "--format=csv,noheader,nounits",
            ])
            .output(),
    )
    .await
    {
        if output.status.success() {
            let text = String::from_utf8_lossy(&output.stdout);
            let sample = parse_nvidia_smi_csv(&text);
            if sample.pct.is_some()
                || sample.memory_used_mb.is_some()
                || sample.memory_total_mb.is_some()
            {
                return sample;
            }
        }
    }

    sample_linux_sysfs_gpu()
}

#[cfg(target_os = "linux")]
fn sample_linux_sysfs_gpu() -> GpuSample {
    let Ok(entries) = std::fs::read_dir("/sys/class/drm") else {
        return GpuSample::default();
    };
    let mut best = GpuSample::default();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if !name_str.starts_with("card") || name_str.contains('-') {
            continue;
        }
        let dev = entry.path().join("device");
        if let Ok(contents) = std::fs::read_to_string(dev.join("gpu_busy_percent")) {
            if let Some(pct) = parse_sysfs_gpu_busy_percent(&contents) {
                best.pct = Some(best.pct.map_or(pct, |cur| cur.max(pct)));
            }
        }
        let used = std::fs::read_to_string(dev.join("mem_info_vram_used"))
            .ok()
            .and_then(|c| parse_sysfs_vram_mb(&c));
        let total = std::fs::read_to_string(dev.join("mem_info_vram_total"))
            .ok()
            .and_then(|c| parse_sysfs_vram_mb(&c));
        if used.is_some() || total.is_some() {
            let replace_mem = match (best.memory_used_mb, used) {
                (None, Some(_)) => true,
                (Some(cur), Some(cand)) => cand > cur,
                (None, None) => best.memory_total_mb.is_none() && total.is_some(),
                _ => false,
            };
            if replace_mem {
                best.memory_used_mb = used;
                best.memory_total_mb = total;
            }
        }
    }
    best
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
async fn sample_gpu() -> GpuSample {
    GpuSample::default()
}

pub fn parse_nvidia_smi_csv(output: &str) -> GpuSample {
    let mut best = GpuSample::default();
    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut cols = trimmed.split(',').map(str::trim);
        if let Some(util_col) = cols.next() {
            if let Ok(val) = util_col.parse::<f32>() {
                if val.is_finite() {
                    let pct = val.clamp(0.0, 100.0);
                    best.pct = Some(best.pct.map_or(pct, |cur| cur.max(pct)));
                }
            }
        }
        let used = cols
            .next()
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v >= 0.0)
            .map(|v| v.round() as u64);
        let total = cols
            .next()
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v >= 0.0)
            .map(|v| v.round() as u64);
        if used.is_some() || total.is_some() {
            let replace_mem = match (best.memory_used_mb, used) {
                (None, Some(_)) => true,
                (Some(cur), Some(cand)) => cand > cur,
                (None, None) => best.memory_total_mb.is_none() && total.is_some(),
                _ => false,
            };
            if replace_mem {
                best.memory_used_mb = used;
                best.memory_total_mb = total;
            }
        }
    }
    best
}

pub fn parse_sysfs_vram_mb(contents: &str) -> Option<u64> {
    let bytes = contents.trim().parse::<u64>().ok()?;
    Some(bytes / (1024 * 1024))
}

pub fn parse_nvidia_smi_gpu_pct(output: &str) -> Option<f32> {
    let mut best: Option<f32> = None;
    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(val) = trimmed.parse::<f32>() {
            if val.is_finite() {
                let pct = val.clamp(0.0, 100.0);
                best = Some(best.map_or(pct, |cur| cur.max(pct)));
            }
        }
    }
    best
}

pub fn parse_sysfs_gpu_busy_percent(contents: &str) -> Option<f32> {
    let trimmed = contents.trim();
    if trimmed.is_empty() {
        return None;
    }
    let val = trimmed.parse::<f32>().ok()?;
    if !val.is_finite() {
        return None;
    }
    Some(val.clamp(0.0, 100.0))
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

#[derive(Debug, Clone, PartialEq)]
pub struct LocalHardwareProfile {
    pub os: String,
    pub arch: String,
    pub cpu_model: Option<String>,
    pub cpu_cores: usize,
    pub ram_total_gb: f32,
    pub gpu_model: Option<String>,
    pub gpu_vram_mb: Option<u64>,
}

pub fn local_hardware_profile() -> &'static LocalHardwareProfile {
    static PROFILE: OnceLock<LocalHardwareProfile> = OnceLock::new();
    PROFILE.get_or_init(detect_local_hardware_profile)
}

pub fn format_vram_mb(vram_mb: u64) -> String {
    if vram_mb >= 1024 {
        let gb = (vram_mb as f64) / 1024.0;
        if (gb - gb.round()).abs() < 0.05 {
            format!("{}GB", gb.round() as u64)
        } else {
            format!("{gb:.1}GB")
        }
    } else {
        format!("{vram_mb}MB")
    }
}

fn detect_local_hardware_profile() -> LocalHardwareProfile {
    let mut sys = System::new();
    sys.refresh_cpu_all();
    sys.refresh_memory();
    let cpu_cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or_else(|_| sys.cpus().len().max(1));
    let ram_total_gb = (sys.total_memory() as f64 / (1024.0 * 1024.0 * 1024.0)) as f32;
    let cpu_model = sys
        .cpus()
        .first()
        .map(|c| c.brand().trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(detect_cpu_model_fallback);
    let (gpu_model, gpu_vram_mb) = detect_gpu_identity(cpu_model.as_deref());
    LocalHardwareProfile {
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        cpu_model,
        cpu_cores,
        ram_total_gb,
        gpu_model,
        gpu_vram_mb,
    }
}

#[cfg(target_os = "macos")]
fn detect_cpu_model_fallback() -> Option<String> {
    if roger_backend_models::sandbox_env::sandbox_enabled() {
        return None;
    }
    let out = std::process::Command::new("sysctl")
        .args(["-n", "machdep.cpu.brand_string"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!s.is_empty()).then_some(s)
}

#[cfg(not(target_os = "macos"))]
fn detect_cpu_model_fallback() -> Option<String> {
    None
}

#[cfg(target_os = "linux")]
fn detect_gpu_identity(_cpu_model: Option<&str>) -> (Option<String>, Option<u64>) {
    if roger_backend_models::sandbox_env::sandbox_enabled() {
        return (None, None);
    }
    if let Ok(output) = std::process::Command::new("nvidia-smi")
        .args([
            "--query-gpu=name,memory.total",
            "--format=csv,noheader,nounits",
        ])
        .output()
    {
        if output.status.success() {
            let text = String::from_utf8_lossy(&output.stdout);
            if let Some(found) = parse_nvidia_smi_gpu_info(&text) {
                return found;
            }
        }
    }
    (None, None)
}

#[cfg(target_os = "macos")]
fn detect_gpu_identity(cpu_model: Option<&str>) -> (Option<String>, Option<u64>) {
    if let Some(cpu) = cpu_model {
        if cpu.contains("Apple") {
            return (Some(format!("{cpu} GPU")), None);
        }
    }
    (None, None)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn detect_gpu_identity(_cpu_model: Option<&str>) -> (Option<String>, Option<u64>) {
    (None, None)
}

#[cfg_attr(
    all(not(target_os = "linux"), not(test)),
    expect(dead_code, reason = "Linux-only helper")
)]
fn parse_nvidia_smi_gpu_info(text: &str) -> Option<(Option<String>, Option<u64>)> {
    let mut best: Option<(String, Option<u64>)> = None;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.splitn(2, ',');
        let name = parts.next().map(str::trim).unwrap_or("");
        if name.is_empty() || name.eq_ignore_ascii_case("[N/A]") {
            continue;
        }
        let vram_mb = parts
            .next()
            .map(str::trim)
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v > 0.0)
            .map(|v| v.round() as u64);
        let replace = match &best {
            None => true,
            Some((_, prev_vram)) => vram_mb.unwrap_or(0) > prev_vram.unwrap_or(0),
        };
        if replace {
            best = Some((name.to_string(), vram_mb));
        }
    }
    best.map(|(name, vram)| (Some(name), vram))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_settings() -> AppSettings {
        AppSettings {
            compute_caps_enabled: true,
            compute_auto_pause_enabled: true,
            compute_max_cpu_pct: 90,
            compute_max_gpu_pct: 85,
            compute_max_ram_pct: 85,
            ..Default::default()
        }
    }

    fn raw(cpu: f32, gpu: Option<f32>, ram: f32) -> RawComputeSample {
        RawComputeSample {
            cpu_pct: cpu,
            gpu_pct: gpu,
            gpu_memory_used_mb: None,
            gpu_memory_total_mb: None,
            ram_pct: ram,
            ram_used_gb: ram * 0.32,
            ram_total_gb: 32.0,
        }
    }

    #[test]
    fn parse_nvidia_smi_gpu_info_picks_highest_vram() {
        let out = "NVIDIA GeForce RTX 3060, 12288\nNVIDIA GeForce RTX 4090, 24576\n";
        assert_eq!(
            parse_nvidia_smi_gpu_info(out),
            Some((Some("NVIDIA GeForce RTX 4090".to_string()), Some(24576)))
        );
        assert_eq!(format_vram_mb(24576), "24GB");
        assert_eq!(format_vram_mb(512), "512MB");
        assert_eq!(parse_nvidia_smi_gpu_info(""), None);
    }

    #[test]
    fn parse_nvidia_smi_single_and_multi_gpu() {
        assert_eq!(parse_nvidia_smi_gpu_pct("37\n"), Some(37.0));
        assert_eq!(parse_nvidia_smi_gpu_pct(" 12 \n 88 \n 45 \n"), Some(88.0));
        assert_eq!(parse_nvidia_smi_gpu_pct("150\n"), Some(100.0));
        assert_eq!(parse_nvidia_smi_gpu_pct("-5\n"), Some(0.0));
        assert_eq!(parse_nvidia_smi_gpu_pct("[N/A]\n42\n"), Some(42.0));
        assert_eq!(parse_nvidia_smi_gpu_pct("[N/A]\n\n"), None);
        assert_eq!(parse_nvidia_smi_gpu_pct(""), None);

        let multi = parse_nvidia_smi_csv("12, 2048, 24576\n88, 12288, 24576\n");
        assert_eq!(multi.pct, Some(88.0));
        assert_eq!(multi.memory_used_mb, Some(12288));
        assert_eq!(multi.memory_total_mb, Some(24576));

        let partial = parse_nvidia_smi_csv("[N/A], [N/A], [N/A]\n");
        assert_eq!(partial, GpuSample::default());
    }

    #[test]
    fn parse_sysfs_gpu_busy_percent_values() {
        assert_eq!(parse_sysfs_gpu_busy_percent("0\n"), Some(0.0));
        assert_eq!(parse_sysfs_gpu_busy_percent("64\n"), Some(64.0));
        assert_eq!(parse_sysfs_gpu_busy_percent("  100  \n"), Some(100.0));
        assert_eq!(parse_sysfs_gpu_busy_percent("140\n"), Some(100.0));
        assert_eq!(parse_sysfs_gpu_busy_percent("-3\n"), Some(0.0));
        assert_eq!(parse_sysfs_gpu_busy_percent(""), None);
        assert_eq!(parse_sysfs_gpu_busy_percent("N/A\n"), None);
        assert_eq!(parse_sysfs_vram_mb("17179869184\n"), Some(16384));
        assert_eq!(parse_sysfs_vram_mb("bad\n"), None);
    }

    #[test]
    fn load_stage_hysteresis_prevents_flapping_between_cap_and_resume() {
        let monitor = ComputeMonitor::new();
        let settings = test_settings();
        let t0 = Instant::now();

        let s1 = monitor.ingest_worker_sample_at(raw(20.0, None, 88.0), &settings, 2, t0);
        assert_eq!(s1.load.stage, LoadStage::Holding);
        assert!(s1.load.since.is_some());
        assert!(s1.ram_throttled);

        let s2 = monitor.ingest_worker_sample_at(
            raw(20.0, None, 80.0),
            &settings,
            2,
            t0 + Duration::from_secs(3),
        );
        assert_eq!(s2.load.stage, LoadStage::Holding);

        let s3 = monitor.ingest_worker_sample_at(
            raw(20.0, None, 76.0),
            &settings,
            2,
            t0 + Duration::from_secs(6),
        );
        assert_eq!(s3.load.stage, LoadStage::Holding);

        let s4 = monitor.ingest_worker_sample_at(
            raw(20.0, None, 75.0),
            &settings,
            2,
            t0 + Duration::from_secs(9),
        );
        assert_eq!(s4.load.stage, LoadStage::Holding);

        let s5 = monitor.ingest_worker_sample_at(
            raw(20.0, None, 74.0),
            &settings,
            2,
            t0 + Duration::from_secs(12),
        );
        assert_eq!(s5.load.stage, LoadStage::Open);
        assert_eq!(s5.load.reason, None);
        assert_eq!(s5.load.since, None);
        assert!(!s5.ram_throttled);
    }

    #[test]
    fn ram_pauses_after_15s_while_cpu_and_gpu_require_120s() {
        let settings = test_settings();
        let t0 = Instant::now();

        let ram_monitor = ComputeMonitor::new();
        let h1 = ram_monitor.ingest_worker_sample_at(raw(10.0, None, 88.0), &settings, 2, t0);
        assert_eq!(h1.load.stage, LoadStage::Holding);
        let h2 = ram_monitor.ingest_worker_sample_at(
            raw(10.0, None, 88.0),
            &settings,
            2,
            t0 + Duration::from_secs(14),
        );
        assert_eq!(h2.load.stage, LoadStage::Holding);
        let p = ram_monitor.ingest_worker_sample_at(
            raw(10.0, None, 88.0),
            &settings,
            2,
            t0 + Duration::from_secs(15),
        );
        assert_eq!(p.load.stage, LoadStage::Pausing);
        assert!(p.load.reason.as_deref().unwrap_or("").starts_with("RAM "));

        let cpu_monitor = ComputeMonitor::new();
        let c1 = cpu_monitor.ingest_worker_sample_at(raw(95.0, None, 40.0), &settings, 2, t0);
        assert_eq!(c1.load.stage, LoadStage::Holding);
        let c2 = cpu_monitor.ingest_worker_sample_at(
            raw(95.0, None, 40.0),
            &settings,
            2,
            t0 + Duration::from_secs(119),
        );
        assert_eq!(c2.load.stage, LoadStage::Holding);
        let c3 = cpu_monitor.ingest_worker_sample_at(
            raw(95.0, None, 40.0),
            &settings,
            2,
            t0 + Duration::from_secs(120),
        );
        assert_eq!(c3.load.stage, LoadStage::Pausing);
        assert!(c3.load.reason.as_deref().unwrap_or("").starts_with("CPU "));

        let gpu_monitor = ComputeMonitor::new();
        let g1 = gpu_monitor.ingest_worker_sample_at(raw(20.0, Some(90.0), 40.0), &settings, 2, t0);
        assert_eq!(g1.load.stage, LoadStage::Holding);
        let g2 = gpu_monitor.ingest_worker_sample_at(
            raw(20.0, Some(90.0), 40.0),
            &settings,
            2,
            t0 + Duration::from_secs(119),
        );
        assert_eq!(g2.load.stage, LoadStage::Holding);
        let g3 = gpu_monitor.ingest_worker_sample_at(
            raw(20.0, Some(90.0), 40.0),
            &settings,
            2,
            t0 + Duration::from_secs(120),
        );
        assert_eq!(g3.load.stage, LoadStage::Pausing);
        assert!(g3.load.reason.as_deref().unwrap_or("").starts_with("GPU "));

        let mut no_pause = settings.clone();
        no_pause.compute_auto_pause_enabled = false;
        let still_holding = ram_monitor.ingest_worker_sample_at(
            raw(10.0, None, 88.0),
            &no_pause,
            2,
            t0 + Duration::from_secs(30),
        );
        assert_eq!(still_holding.load.stage, LoadStage::Holding);
    }

    #[test]
    fn missing_gpu_metric_and_gpu_memory_never_trigger_hold_or_pause() {
        let monitor = ComputeMonitor::new();
        let settings = test_settings();
        let t0 = Instant::now();

        let sample = RawComputeSample {
            cpu_pct: 30.0,
            gpu_pct: None,
            gpu_memory_used_mb: Some(24000),
            gpu_memory_total_mb: Some(24576),
            ram_pct: 40.0,
            ram_used_gb: 12.8,
            ram_total_gb: 32.0,
        };
        let out = monitor.ingest_worker_sample_at(sample.clone(), &settings, 2, t0);
        assert_eq!(out.load.stage, LoadStage::Open);
        assert_eq!(out.gpu_pct, None);
        assert_eq!(out.gpu_memory_used_mb, Some(24000));
        assert_eq!(out.gpu_memory_total_mb, Some(24576));

        let later = monitor.ingest_worker_sample_at(
            sample,
            &settings,
            2,
            t0 + Duration::from_secs(180),
        );
        assert_eq!(later.load.stage, LoadStage::Open);
    }
}
