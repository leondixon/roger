use crate::render_request;
use roger_core::{HotViewRenderRequest, HOT_VIEW_ABI_VERSION};
use roger_text::FontEngine;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::OnceLock;

static FONT_ENGINE: OnceLock<FontEngine> = OnceLock::new();

fn font_engine() -> &'static FontEngine {
    FONT_ENGINE.get_or_init(FontEngine::new)
}

#[no_mangle]
pub extern "C" fn roger_views_abi_version() -> u32 {
    HOT_VIEW_ABI_VERSION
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
        let response = render_request(&req, font_engine()).ok()?;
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
