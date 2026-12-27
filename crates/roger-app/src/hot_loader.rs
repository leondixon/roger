use crate::backend::repo_root;
use anyhow::{anyhow, Context, Result};
use libloading::Library;
use roger_core::{
    FrameOutput, HotViewRenderRequest, HotViewRenderResponse, ResolvedTokens, Size,
    TextMeasurer, ViewMode, HOT_VIEW_ABI_VERSION,
};
use roger_kit::Interaction;
use roger_state::{AppState, WakeCallback};
use roger_test::ViewRenderer;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

pub const VIEWS_DYLIB_NAME: &str = if cfg!(target_os = "macos") {
    "libroger_views.dylib"
} else if cfg!(target_os = "windows") {
    "roger_views.dll"
} else {
    "libroger_views.so"
};

type AbiVersionFn = unsafe extern "C" fn() -> u32;
type WarmupFn = unsafe extern "C" fn();
type RenderJsonFn = unsafe extern "C" fn(*const u8, usize, *mut usize) -> *mut u8;
type FreeBufFn = unsafe extern "C" fn(*mut u8, usize);

struct SnapshotCacheEntry {
    rev: u64,
    inspector_id: Option<String>,
    selected_id: Option<String>,
    key: u64,
    json: String,
}

static NEXT_SNAPSHOT_KEY: AtomicU64 = AtomicU64::new(1);
static STAGED_DYLIB_SEQ: AtomicU64 = AtomicU64::new(1);

struct LoadedDylib {
    _library: Library,
    _copied_path: PathBuf,
    render_json: RenderJsonFn,
    free_buf: FreeBufFn,
}

impl Drop for LoadedDylib {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self._copied_path);
    }
}

struct ReadyDylib {
    loaded: LoadedDylib,
    mtime: Option<SystemTime>,
    generation: u64,
}

struct PendingReload {
    rx: mpsc::Receiver<Result<ReadyDylib>>,
    target_mtime: Option<SystemTime>,
}

pub struct HotViewEngine {
    dylib_source: Option<PathBuf>,
    last_modified: Option<SystemTime>,
    loaded: Option<LoadedDylib>,
    generation: u64,
    prefer_dylib: bool,
    snapshot_cache: Mutex<Option<SnapshotCacheEntry>>,
    pushed_snapshot_key: AtomicU64,
    wake: Option<WakeCallback>,
    pending_reload: Option<PendingReload>,
}

impl HotViewEngine {
    pub fn static_only() -> Self {
        Self {
            dylib_source: None,
            last_modified: None,
            loaded: None,
            generation: 1,
            prefer_dylib: false,
            snapshot_cache: Mutex::new(None),
            pushed_snapshot_key: AtomicU64::new(0),
            wake: None,
            pending_reload: None,
        }
    }

    pub fn zero_copy_with_hot_watch(explicit_path: Option<PathBuf>) -> Self {
        let candidate = explicit_path
            .or_else(|| std::env::var_os("ROGER_VIEWS_DYLIB").map(PathBuf::from))
            .or_else(default_dylib_candidate);
        let initial_mtime = candidate
            .as_ref()
            .and_then(|p| std::fs::metadata(p).ok())
            .and_then(|m| m.modified().ok());
        // why: stay on zero-copy static views until libroger_views.dylib is rebuilt at runtime so interactive frames pay zero JSON FFI overhead.
        Self {
            dylib_source: candidate,
            last_modified: initial_mtime,
            loaded: None,
            generation: 1,
            prefer_dylib: true,
            snapshot_cache: Mutex::new(None),
            pushed_snapshot_key: AtomicU64::new(0),
            wake: None,
            pending_reload: None,
        }
    }

    pub fn auto_discover(explicit_path: Option<PathBuf>) -> Self {
        let candidate = explicit_path
            .or_else(|| std::env::var_os("ROGER_VIEWS_DYLIB").map(PathBuf::from))
            .or_else(default_dylib_candidate);

        let mut engine = Self {
            dylib_source: candidate,
            last_modified: None,
            loaded: None,
            generation: 1,
            prefer_dylib: true,
            snapshot_cache: Mutex::new(None),
            pushed_snapshot_key: AtomicU64::new(0),
            wake: None,
            pending_reload: None,
        };
        let _ = engine.reload_if_changed();
        engine
    }

    pub fn set_wake(&mut self, wake: WakeCallback) {
        self.wake = Some(wake);
    }

    pub fn has_pending_reload(&self) -> bool {
        self.pending_reload.is_some()
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn is_dylib_loaded(&self) -> bool {
        self.loaded.is_some()
    }

    fn install_loaded(&mut self, ready: ReadyDylib) {
        let previous = self.loaded.replace(ready.loaded);
        self.last_modified = ready.mtime;
        self.generation = ready.generation;
        self.pushed_snapshot_key.store(0, Ordering::Relaxed);
        if let Some(old) = previous {
            // why: dlclose and unlinking a large cdylib on macOS can stall the main UI thread.
            std::thread::spawn(move || drop(old));
        }
    }

    fn next_reload_target(&self) -> Result<Option<(PathBuf, Option<SystemTime>, u64)>> {
        if !self.prefer_dylib {
            return Ok(None);
        }
        let Some(source) = self.dylib_source.clone() else {
            return Ok(None);
        };
        if !source.exists() {
            return Ok(None);
        }
        let mtime = std::fs::metadata(&source)?.modified().ok();
        if mtime.is_some() && mtime == self.last_modified {
            return Ok(None);
        }
        let next_gen = if self.loaded.is_some() || self.last_modified.is_some() {
            self.generation + 1
        } else {
            self.generation
        };
        Ok(Some((source, mtime, next_gen)))
    }

    pub fn reload_if_changed(&mut self) -> Result<bool> {
        let Some((source, mtime, next_gen)) = self.next_reload_target()? else {
            return Ok(false);
        };
        let loaded = load_dylib_copy(&source, next_gen)?;
        self.pending_reload = None;
        self.install_loaded(ReadyDylib {
            loaded,
            mtime,
            generation: next_gen,
        });
        Ok(true)
    }

    pub fn poll_reload_async(&mut self) -> Result<bool> {
        if let Some(pending) = self.pending_reload.take() {
            match pending.rx.try_recv() {
                Ok(Ok(ready)) => {
                    self.install_loaded(ready);
                    return Ok(true);
                }
                Ok(Err(err)) => {
                    self.last_modified = pending.target_mtime;
                    return Err(err);
                }
                Err(TryRecvError::Empty) => {
                    self.pending_reload = Some(pending);
                    return Ok(false);
                }
                Err(TryRecvError::Disconnected) => {
                    self.last_modified = pending.target_mtime;
                    return Err(anyhow!("background hot-reload loader exited unexpectedly"));
                }
            }
        }
        let Some((source, mtime, next_gen)) = self.next_reload_target()? else {
            return Ok(false);
        };
        let (tx, rx) = mpsc::channel();
        let wake = self.wake.as_ref().map(Arc::clone);
        std::thread::spawn(move || {
            let result = load_dylib_copy(&source, next_gen).map(|loaded| ReadyDylib {
                loaded,
                mtime,
                generation: next_gen,
            });
            let _ = tx.send(result);
            if let Some(wake) = wake {
                wake();
            }
        });
        self.pending_reload = Some(PendingReload {
            rx,
            target_mtime: mtime,
        });
        Ok(false)
    }

    pub fn force_reload(&mut self) -> Result<bool> {
        self.pending_reload = None;
        self.last_modified = None;
        self.reload_if_changed()
    }

    fn cached_snapshot(&self, state: &AppState) -> Result<(u64, String)> {
        let mut guard = self
            .snapshot_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(entry) = guard.as_ref() {
            if entry.rev == state.state_rev
                && entry.inspector_id == state.inspector_task_id
                && entry.selected_id == state.selected_task_id
            {
                return Ok((entry.key, entry.json.clone()));
            }
        }
        let projected = state.hot_view_projection();
        let json = serde_json::to_string(&projected)?;
        let key = NEXT_SNAPSHOT_KEY.fetch_add(1, Ordering::Relaxed);
        *guard = Some(SnapshotCacheEntry {
            rev: state.state_rev,
            inspector_id: state.inspector_task_id.clone(),
            selected_id: state.selected_task_id.clone(),
            key,
            json: json.clone(),
        });
        Ok((key, json))
    }

    #[cfg(test)]
    fn cached_snapshot_json(&self, state: &AppState) -> Result<String> {
        Ok(self.cached_snapshot(state)?.1)
    }

    fn cached_snapshot_for_dylib(&self, state: &AppState) -> Result<(u64, Option<String>)> {
        let mut guard = self
            .snapshot_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(entry) = guard.as_ref() {
            if entry.rev == state.state_rev
                && entry.inspector_id == state.inspector_task_id
                && entry.selected_id == state.selected_task_id
            {
                if self.pushed_snapshot_key.load(Ordering::Relaxed) == entry.key {
                    return Ok((entry.key, None));
                }
                return Ok((entry.key, Some(entry.json.clone())));
            }
        }
        let projected = state.hot_view_projection();
        let json = serde_json::to_string(&projected)?;
        let key = NEXT_SNAPSHOT_KEY.fetch_add(1, Ordering::Relaxed);
        *guard = Some(SnapshotCacheEntry {
            rev: state.state_rev,
            inspector_id: state.inspector_task_id.clone(),
            selected_id: state.selected_task_id.clone(),
            key,
            json: json.clone(),
        });
        Ok((key, Some(json)))
    }

    fn call_dylib(
        dylib: &LoadedDylib,
        req: &HotViewRenderRequest,
    ) -> Result<Option<FrameOutput>> {
        let req_bytes = serde_json::to_vec(req)?;
        let mut out_len: usize = 0;
        // SAFETY: dylib exports valid C-ABI roger_views_render_json and roger_views_free_buf matched to HOT_VIEW_ABI_VERSION.
        let out_ptr = unsafe {
            (dylib.render_json)(req_bytes.as_ptr(), req_bytes.len(), &mut out_len)
        };
        if out_ptr.is_null() || out_len == 0 {
            return Ok(None);
        }
        // SAFETY: out_ptr points to out_len initialized bytes owned by roger_views_render_json until freed below.
        let slice = unsafe { std::slice::from_raw_parts(out_ptr, out_len) };
        let parsed: Result<HotViewRenderResponse, _> = serde_json::from_slice(slice);
        // SAFETY: out_ptr and out_len were returned by roger_views_render_json from the same Library instance.
        unsafe {
            (dylib.free_buf)(out_ptr, out_len);
        }
        Ok(Some(parsed?.frame))
    }

    #[expect(clippy::too_many_arguments, reason = "flat render/layout parameter list")]
    pub fn render_hot(
        &self,
        state: &AppState,
        tokens: &ResolvedTokens,
        viewport: Size,
        mode: ViewMode,
        time_sec: f32,
        ui: &Interaction,
        measurer: &dyn TextMeasurer,
    ) -> Result<FrameOutput> {
        if let Some(dylib) = &self.loaded {
            let (snapshot_key, maybe_json) = self.cached_snapshot_for_dylib(state)?;
            let sent_empty = maybe_json.is_none();
            let interaction_json = serde_json::to_string(ui)?;
            let mut req = HotViewRenderRequest {
                snapshot_json: maybe_json.unwrap_or_default(),
                snapshot_key,
                tokens: tokens.clone(),
                viewport,
                mode,
                time_sec,
                now_ms: state.now_ms,
                orbit_parallax: state.features.canvas.orbit_parallax,
                focused_test_id: ui.focus.focused_test_id.clone(),
                hovered_test_id: ui.focus.hovered_test_id.clone(),
                hot_reload_generation: self.generation,
                interaction_json,
            };
            if let Some(frame) = Self::call_dylib(dylib, &req)? {
                self.pushed_snapshot_key.store(snapshot_key, Ordering::Relaxed);
                return Ok(frame);
            }
            if sent_empty {
                let (fresh_key, fresh_json) = self.cached_snapshot(state)?;
                req.snapshot_key = fresh_key;
                req.snapshot_json = fresh_json;
                if let Some(frame) = Self::call_dylib(dylib, &req)? {
                    self.pushed_snapshot_key.store(fresh_key, Ordering::Relaxed);
                    return Ok(frame);
                }
            }
            return Err(anyhow!("hot dylib returned null or empty render buffer"));
        }

        Ok(roger_views::render_view_with(
            state,
            tokens,
            viewport,
            mode,
            time_sec,
            ui,
            self.generation,
            measurer,
        ))
    }
}

impl ViewRenderer for HotViewEngine {
    fn render_frame(
        &mut self,
        state: &AppState,
        tokens: &ResolvedTokens,
        viewport: Size,
        mode: ViewMode,
        time_sec: f32,
        ui: &Interaction,
        measurer: &dyn TextMeasurer,
    ) -> Result<FrameOutput> {
        self.render_hot(state, tokens, viewport, mode, time_sec, ui, measurer)
    }
}

fn load_dylib_copy(source: &Path, generation: u64) -> Result<LoadedDylib> {
    let ext = if cfg!(target_os = "macos") {
        "dylib"
    } else if cfg!(target_os = "windows") {
        "dll"
    } else {
        "so"
    };
    let pid = std::process::id();
    let seq = STAGED_DYLIB_SEQ.fetch_add(1, Ordering::Relaxed);
    let copied_path =
        std::env::temp_dir().join(format!("libroger_views_{pid}_gen{generation}_{seq}.{ext}"));
    // why: macOS dlopen caches libraries by filesystem path, so copying to a unique path forces a true reload.
    std::fs::copy(source, &copied_path).with_context(|| {
        format!(
            "failed to stage hot-reload dylib from {} to {}",
            source.display(),
            copied_path.display()
        )
    })?;
    // SAFETY: copied_path is a freshly copied libroger_views shared library built by this workspace.
    let library = unsafe { Library::new(&copied_path) }
        .with_context(|| format!("failed to dlopen {}", copied_path.display()))?;
    // SAFETY: verifying exported symbol roger_views_abi_version before calling any render hooks.
    let abi_version = unsafe {
        let f: libloading::Symbol<'_, AbiVersionFn> = library
            .get(b"roger_views_abi_version")
            .context("missing roger_views_abi_version symbol")?;
        f()
    };
    if abi_version != HOT_VIEW_ABI_VERSION {
        return Err(anyhow!(
            "ABI mismatch: host expects {HOT_VIEW_ABI_VERSION}, dylib reported {abi_version}"
        ));
    }
    // SAFETY: symbols live as long as `library`, which is stored inside LoadedDylib.
    let (render_json, free_buf) = unsafe {
        let r: libloading::Symbol<'_, RenderJsonFn> = library
            .get(b"roger_views_render_json")
            .context("missing roger_views_render_json symbol")?;
        let f: libloading::Symbol<'_, FreeBufFn> = library
            .get(b"roger_views_free_buf")
            .context("missing roger_views_free_buf symbol")?;
        (*r, *f)
    };
    // SAFETY: optional roger_views_warmup initializes the dylib's FontEngine off the main UI thread.
    unsafe {
        if let Ok(warmup) = library.get::<WarmupFn>(b"roger_views_warmup") {
            warmup();
        }
    }
    Ok(LoadedDylib {
        _library: library,
        _copied_path: copied_path,
        render_json,
        free_buf,
    })
}

fn default_dylib_candidate() -> Option<PathBuf> {
    let lib_name = VIEWS_DYLIB_NAME;
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let debug = repo_root(&exe).map(|root| root.join("target/debug"));
    [Some(dir.to_path_buf()), dir.parent().map(Path::to_path_buf), debug]
        .into_iter()
        .flatten()
        .map(|dir| dir.join(lib_name))
        .find(|dylib| dylib.exists())
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_protocol::GitDiffResponse;
    use std::sync::atomic::AtomicBool;
    use std::time::{Duration, Instant};

    #[test]
    fn snapshot_cache_projects_active_task_and_invalidates_on_rev_or_inspector_change() {
        let engine = HotViewEngine::static_only();
        let mut state = AppState::demo();
        state.selected_task_id = Some("task_a".to_string());
        state.inspector_task_id = Some("task_a".to_string());
        state.task_diffs.insert(
            "task_a".to_string(),
            GitDiffResponse {
                available: true,
                raw_diff: "+active diff".to_string(),
                ..Default::default()
            },
        );
        state.task_diffs.insert(
            "task_b".to_string(),
            GitDiffResponse {
                available: true,
                raw_diff: "+inactive huge diff".to_string(),
                ..Default::default()
            },
        );

        let (key_a, first_opt) = engine.cached_snapshot_for_dylib(&state).unwrap();
        let first = first_opt.unwrap();
        assert!(first.contains("+active diff"));
        assert!(!first.contains("+inactive huge diff"));

        engine.pushed_snapshot_key.store(key_a, Ordering::Relaxed);
        let (key_hit, omitted) = engine.cached_snapshot_for_dylib(&state).unwrap();
        assert_eq!(key_hit, key_a);
        assert!(omitted.is_none());

        state.task_diffs.get_mut("task_a").unwrap().raw_diff = "+mutated without rev".to_string();
        let cached = engine.cached_snapshot_json(&state).unwrap();
        assert_eq!(cached, first);

        state.inspector_task_id = Some("task_b".to_string());
        let (key_b, switched_opt) = engine.cached_snapshot_for_dylib(&state).unwrap();
        let switched = switched_opt.unwrap();
        assert_ne!(key_b, key_a);
        assert!(switched.contains("+inactive huge diff"));
        assert!(!switched.contains("+mutated without rev"));

        state.task_diffs.get_mut("task_b").unwrap().raw_diff = "+updated task_b diff".to_string();
        state.bump_rev();
        let (key_c, refreshed_opt) = engine.cached_snapshot_for_dylib(&state).unwrap();
        let refreshed = refreshed_opt.unwrap();
        assert_ne!(key_c, key_b);
        assert!(refreshed.contains("+updated task_b diff"));
    }

    #[test]
    fn async_reload_runs_off_main_thread_wakes_and_surfaces_load_errors_once() {
        let bogus = std::env::temp_dir().join(format!(
            "roger_bogus_views_{}_{}.dylib",
            std::process::id(),
            STAGED_DYLIB_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::write(&bogus, b"not a dylib").unwrap();

        let woken = Arc::new(AtomicBool::new(false));
        let mut engine = HotViewEngine::zero_copy_with_hot_watch(Some(bogus.clone()));
        engine.last_modified = None;
        let flag = Arc::clone(&woken);
        engine.set_wake(Arc::new(move || {
            flag.store(true, Ordering::SeqCst);
        }));

        assert!(!engine.poll_reload_async().unwrap());
        assert!(engine.has_pending_reload());

        let deadline = Instant::now() + Duration::from_secs(5);
        let mut outcome = None;
        while Instant::now() < deadline {
            match engine.poll_reload_async() {
                Ok(false) => std::thread::sleep(Duration::from_millis(10)),
                other => {
                    outcome = Some(other);
                    break;
                }
            }
        }
        let _ = std::fs::remove_file(&bogus);
        assert!(matches!(outcome, Some(Err(_))));
        assert!(woken.load(Ordering::SeqCst));
        assert!(!engine.has_pending_reload());
        assert!(!engine.poll_reload_async().unwrap());
    }
}
