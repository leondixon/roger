use anyhow::{anyhow, Context, Result};
use libloading::Library;
use roger_core::{
    FocusState, FrameOutput, HotViewRenderRequest, HotViewRenderResponse, ResolvedTokens, Size,
    TextMeasurer, ViewMode, HOT_VIEW_ABI_VERSION,
};
use roger_state::AppState;
use roger_test::ViewRenderer;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

type AbiVersionFn = unsafe extern "C" fn() -> u32;
type RenderJsonFn = unsafe extern "C" fn(*const u8, usize, *mut usize) -> *mut u8;
type FreeBufFn = unsafe extern "C" fn(*mut u8, usize);

type SnapshotCacheEntry = (u64, Option<String>, String);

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

pub struct HotViewEngine {
    dylib_source: Option<PathBuf>,
    last_modified: Option<SystemTime>,
    loaded: Option<LoadedDylib>,
    generation: u64,
    prefer_dylib: bool,
    snapshot_cache: Mutex<Option<SnapshotCacheEntry>>,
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
        };
        let _ = engine.reload_if_changed();
        engine
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn is_dylib_loaded(&self) -> bool {
        self.loaded.is_some()
    }

    pub fn reload_if_changed(&mut self) -> Result<bool> {
        if !self.prefer_dylib {
            return Ok(false);
        }
        let Some(source) = self.dylib_source.clone() else {
            return Ok(false);
        };
        if !source.exists() {
            return Ok(false);
        }
        let mtime = std::fs::metadata(&source)?.modified().ok();
        if mtime.is_some() && mtime == self.last_modified {
            return Ok(false);
        }
        let next_gen = if self.loaded.is_some() || self.last_modified.is_some() {
            self.generation + 1
        } else {
            self.generation
        };
        let loaded = load_dylib_copy(&source, next_gen)?;
        self.loaded = Some(loaded);
        self.last_modified = mtime;
        self.generation = next_gen;
        Ok(true)
    }

    pub fn force_reload(&mut self) -> Result<bool> {
        self.last_modified = None;
        self.reload_if_changed()
    }

    fn cached_snapshot_json(&self, state: &AppState) -> Result<String> {
        let mut guard = self
            .snapshot_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some((rev, inspector_id, json)) = guard.as_ref() {
            if *rev == state.state_rev && *inspector_id == state.inspector_task_id {
                return Ok(json.clone());
            }
        }
        let projected = state.hot_view_projection();
        let json = serde_json::to_string(&projected)?;
        *guard = Some((
            state.state_rev,
            state.inspector_task_id.clone(),
            json.clone(),
        ));
        Ok(json)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render_hot(
        &self,
        state: &AppState,
        tokens: &ResolvedTokens,
        viewport: Size,
        mode: ViewMode,
        time_sec: f32,
        focus: &FocusState,
        measurer: &dyn TextMeasurer,
    ) -> Result<FrameOutput> {
        if let Some(dylib) = &self.loaded {
            let snapshot_json = self.cached_snapshot_json(state)?;
            let req = HotViewRenderRequest {
                snapshot_json,
                tokens: tokens.clone(),
                viewport,
                mode,
                time_sec,
                focused_test_id: focus.focused_test_id.clone(),
                hovered_test_id: focus.hovered_test_id.clone(),
                hot_reload_generation: self.generation,
                interaction_json: String::new(),
            };
            let req_bytes = serde_json::to_vec(&req)?;
            let mut out_len: usize = 0;
            // SAFETY: dylib exports valid C-ABI roger_views_render_json and roger_views_free_buf matched to HOT_VIEW_ABI_VERSION.
            let out_ptr = unsafe {
                (dylib.render_json)(req_bytes.as_ptr(), req_bytes.len(), &mut out_len)
            };
            if out_ptr.is_null() || out_len == 0 {
                return Err(anyhow!("hot dylib returned null or empty render buffer"));
            }
            // SAFETY: out_ptr points to out_len initialized bytes owned by roger_views_render_json until freed below.
            let slice = unsafe { std::slice::from_raw_parts(out_ptr, out_len) };
            let parsed: Result<HotViewRenderResponse, _> = serde_json::from_slice(slice);
            // SAFETY: out_ptr and out_len were returned by roger_views_render_json from the same Library instance.
            unsafe {
                (dylib.free_buf)(out_ptr, out_len);
            }
            return Ok(parsed?.frame);
        }

        Ok(roger_views::render_view(
            state,
            tokens,
            viewport,
            mode,
            time_sec,
            focus.focused_test_id.as_deref(),
            focus.hovered_test_id.as_deref(),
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
        focus: &FocusState,
        measurer: &dyn TextMeasurer,
    ) -> Result<FrameOutput> {
        self.render_hot(state, tokens, viewport, mode, time_sec, focus, measurer)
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
    let copied_path = std::env::temp_dir().join(format!("libroger_views_{pid}_gen{generation}.{ext}"));
    // why: macOS dlopen caches libraries by filesystem path, so copying to a generation-tagged path forces a true reload.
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
    Ok(LoadedDylib {
        _library: library,
        _copied_path: copied_path,
        render_json,
        free_buf,
    })
}

fn default_dylib_candidate() -> Option<PathBuf> {
    let lib_name = if cfg!(target_os = "macos") {
        "libroger_views.dylib"
    } else if cfg!(target_os = "windows") {
        "roger_views.dll"
    } else {
        "libroger_views.so"
    };
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling = dir.join(lib_name);
            if sibling.exists() {
                return Some(sibling);
            }
            if let Some(parent) = dir.parent() {
                let up = parent.join(lib_name);
                if up.exists() {
                    return Some(up);
                }
            }
        }
    }
    let dev_debug = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/debug")
        .join(lib_name);
    if dev_debug.exists() {
        return Some(dev_debug);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_protocol::GitDiffResponse;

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

        let first = engine.cached_snapshot_json(&state).unwrap();
        assert!(first.contains("+active diff"));
        assert!(!first.contains("+inactive huge diff"));

        // Mutate inactive diff without bumping rev or inspector_task_id -> hits cache
        state.task_diffs.get_mut("task_a").unwrap().raw_diff = "+mutated without rev".to_string();
        let cached = engine.cached_snapshot_json(&state).unwrap();
        assert_eq!(cached, first);

        // Changing inspector_task_id invalidates cache and projects task_b instead
        state.inspector_task_id = Some("task_b".to_string());
        let switched = engine.cached_snapshot_json(&state).unwrap();
        assert!(switched.contains("+inactive huge diff"));
        assert!(!switched.contains("+mutated without rev"));

        // Bumping state_rev invalidates cache even with same inspector_task_id
        state.task_diffs.get_mut("task_b").unwrap().raw_diff = "+updated task_b diff".to_string();
        state.bump_rev();
        let refreshed = engine.cached_snapshot_json(&state).unwrap();
        assert!(refreshed.contains("+updated task_b diff"));
    }
}
