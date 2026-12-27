use crate::render_request_with_state;
use roger_core::{HotViewRenderRequest, HOT_VIEW_ABI_VERSION};
use roger_state::AppState;
use roger_text::FontEngine;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Mutex, OnceLock};

static FONT_ENGINE: OnceLock<FontEngine> = OnceLock::new();
static SNAPSHOT_CACHE: OnceLock<Mutex<Option<(u64, AppState)>>> = OnceLock::new();

fn font_engine() -> &'static FontEngine {
    FONT_ENGINE.get_or_init(FontEngine::new)
}

fn snapshot_cache() -> &'static Mutex<Option<(u64, AppState)>> {
    SNAPSHOT_CACHE.get_or_init(|| Mutex::new(None))
}

#[no_mangle]
pub extern "C" fn roger_views_abi_version() -> u32 {
    HOT_VIEW_ABI_VERSION
}

#[no_mangle]
pub extern "C" fn roger_views_warmup() {
    let _ = font_engine();
}

#[no_mangle]
#[expect(clippy::missing_safety_doc, reason = "C FFI hot-reload ABI")]
pub unsafe extern "C" fn roger_views_render_json(
    req_ptr: *const u8,
    req_len: usize,
    out_len: *mut usize,
) -> *mut u8 {
    if !out_len.is_null() {
        // SAFETY: caller guarantees `out_len` is valid for writes when non-null.
        unsafe { *out_len = 0 };
    }
    if req_ptr.is_null() || req_len == 0 || out_len.is_null() {
        return std::ptr::null_mut();
    }

    // SAFETY: caller guarantees `req_ptr` points to `req_len` readable bytes for this call.
    let req_bytes = unsafe { std::slice::from_raw_parts(req_ptr, req_len) };
    let rendered = catch_unwind(AssertUnwindSafe(|| {
        let req: HotViewRenderRequest = serde_json::from_slice(req_bytes).ok()?;
        let response = if req.snapshot_json.is_empty() {
            if req.snapshot_key == 0 {
                return None;
            }
            let mut guard = snapshot_cache()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let (cached_key, cached_state) = guard.as_mut()?;
            if *cached_key != req.snapshot_key {
                return None;
            }
            if req.now_ms > 0 {
                cached_state.now_ms = req.now_ms;
            }
            cached_state.features.canvas.orbit_parallax = req.orbit_parallax;
            render_request_with_state(cached_state, &req, font_engine()).ok()?
        } else {
            let mut state: AppState = serde_json::from_str(&req.snapshot_json).ok()?;
            if req.now_ms > 0 {
                state.now_ms = req.now_ms;
            }
            state.features.canvas.orbit_parallax = req.orbit_parallax;
            if req.snapshot_key != 0 {
                let mut guard = snapshot_cache()
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                *guard = Some((req.snapshot_key, state));
                let (_, cached_state) = guard.as_ref()?;
                render_request_with_state(cached_state, &req, font_engine()).ok()?
            } else {
                render_request_with_state(&state, &req, font_engine()).ok()?
            }
        };
        serde_json::to_vec(&response).ok()
    }));

    let Ok(Some(bytes)) = rendered else {
        return std::ptr::null_mut();
    };
    if bytes.is_empty() {
        return std::ptr::null_mut();
    }

    let boxed = bytes.into_boxed_slice();
    let len = boxed.len();
    let raw = Box::into_raw(boxed) as *mut u8;
    // SAFETY: `out_len` was checked non-null above and caller guarantees it is writable.
    unsafe { *out_len = len };
    raw
}

#[no_mangle]
#[expect(clippy::missing_safety_doc, reason = "C FFI hot-reload ABI")]
pub unsafe extern "C" fn roger_views_free_buf(ptr: *mut u8, len: usize) {
    if ptr.is_null() || len == 0 {
        return;
    }
    let slice = std::ptr::slice_from_raw_parts_mut(ptr, len);
    // SAFETY: caller passes a `(ptr, len)` pair previously allocated by `roger_views_render_json`.
    let _ = unsafe { Box::from_raw(slice) };
}
