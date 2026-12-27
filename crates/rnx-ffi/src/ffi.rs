//! C ABI boundary exposing `rnx-ffi` safely with null checks, unwind guards, and explicit
//! ownership rules matching `include/rnx_ffi.h`.

#![allow(unsafe_code)]

use std::ffi::{CStr, CString, c_char, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;
use std::slice;
use std::sync::Arc;
use std::thread;

use rnx_core::CRATE_VERSION;
use rnx_core::callbacks::AbortHandle;
use rnx_core::error::{ErrorCode, RnxError};

use crate::runtime::RuntimeState;
use crate::storage::{
    cleanup_staged, commit_staged, get_asset_uri, get_extension, install_from_file,
    invoke_installed_on_thread, list_extensions, parse_verify_on_load, read_extension_file,
    set_extension_enabled, uninstall_extension, verify_extension,
};
use crate::types::{codec_from_u8, codec_to_u8, error_to_json};
use crate::validate::{
    validate_and_extract_bytes_sync, validate_and_extract_file_sync, verify_file_sha256,
};

/// Opaque runtime handle exposed to C/C++.
pub struct RnxRuntimeHandle(Arc<RuntimeState>);

/// Opaque abort handle exposed to C/C++.
pub struct RnxAbortHandle(AbortHandle);

/// Heap-allocated byte buffer owned by Rust; free with [`rnx_buffer_free`].
#[repr(C)]
pub struct RnxByteBuffer {
    /// Pointer to buffer bytes, or NULL when empty.
    pub ptr: *mut u8,
    /// Number of initialized bytes.
    pub len: usize,
    /// Allocated capacity in bytes.
    pub cap: usize,
}

impl RnxByteBuffer {
    /// Returns an empty buffer.
    #[must_use]
    pub const fn empty() -> Self {
        Self {
            ptr: ptr::null_mut(),
            len: 0,
            cap: 0,
        }
    }

    /// Transfers ownership of a `Vec<u8>` to C.
    #[must_use]
    pub fn from_vec(mut data: Vec<u8>) -> Self {
        if data.capacity() == 0 {
            return Self::empty();
        }
        let buf = Self {
            ptr: data.as_mut_ptr(),
            len: data.len(),
            cap: data.capacity(),
        };
        std::mem::forget(data);
        buf
    }
}

/// JSON result pair owned by Rust; free with [`rnx_json_result_free`].
#[repr(C)]
pub struct RnxJsonResult {
    /// `true` when `json` holds a success payload; `false` when it holds wire error JSON.
    pub ok: bool,
    /// Heap-allocated NUL-terminated JSON string.
    pub json: *mut c_char,
}

/// Binary result with optional wire error JSON; free with [`rnx_bytes_result_free`].
#[repr(C)]
pub struct RnxBytesResult {
    /// `true` when `data` holds bytes; `false` when `error_json` holds wire error JSON.
    pub ok: bool,
    /// Output bytes when `ok` is `true`.
    pub data: RnxByteBuffer,
    /// Heap-allocated NUL-terminated wire error JSON when `ok` is `false`.
    pub error_json: *mut c_char,
}

/// Streaming validation event callback. Returning `false` aborts validation immediately.
pub type RnxValidationEventCallback =
    Option<unsafe extern "C" fn(event_json: *const c_char, user_data: *mut c_void) -> bool>;

/// Completion callback for asynchronous JSON operations.
pub type RnxJsonCompletionCallback =
    Option<unsafe extern "C" fn(user_data: *mut c_void, ok: bool, json: *const c_char)>;

/// Host call callback invoked on the Rust WASM worker thread.
pub type RnxHostCallCallback = Option<
    unsafe extern "C" fn(
        user_data: *mut c_void,
        call_id: u64,
        meta_json: *const c_char,
        payload_ptr: *const u8,
        payload_len: usize,
    ),
>;

/// Invocation completion callback invoked on the Rust WASM worker thread.
pub type RnxInvokeCompletionCallback = Option<
    unsafe extern "C" fn(
        user_data: *mut c_void,
        ok: bool,
        codec: u8,
        payload_ptr: *const u8,
        payload_len: usize,
        meta_json: *const c_char,
        error_json: *const c_char,
    ),
>;

#[derive(Clone, Copy)]
struct SendPtr(*mut c_void);

impl SendPtr {
    const fn as_ptr(self) -> *mut c_void {
        self.0
    }
}

// SAFETY: The C/C++ caller guarantees `user_data` remains valid and synchronized across threads
// for the lifetime of the asynchronous operation until `on_complete` finishes.
unsafe impl Send for SendPtr {}

fn to_c_string(s: String) -> *mut c_char {
    match CString::new(s) {
        Ok(cstr) => cstr.into_raw(),
        Err(_) => CString::new(error_to_json(&RnxError::new(
            ErrorCode::InternalError,
            "Output string contained interior NUL byte",
        )))
        .expect("fallback error JSON has no NUL")
        .into_raw(),
    }
}

fn json_ok(json: String) -> RnxJsonResult {
    RnxJsonResult {
        ok: true,
        json: to_c_string(json),
    }
}

fn json_err(err: &RnxError) -> RnxJsonResult {
    RnxJsonResult {
        ok: false,
        json: to_c_string(error_to_json(err)),
    }
}

fn json_panic() -> RnxJsonResult {
    json_err(&RnxError::new(
        ErrorCode::InternalError,
        "Unexpected panic caught at rnx-ffi boundary",
    ))
}

unsafe fn read_c_str(ptr: *const c_char, field: &'static str) -> Result<String, RnxError> {
    if ptr.is_null() {
        return Err(RnxError::new(
            ErrorCode::ConfigInvalid,
            format!("Required C string argument '{field}' is NULL"),
        )
        .with_detail("field", field)
        .with_detail("reason", "null pointer"));
    }
    // SAFETY: Caller guarantees `ptr` points to a valid NUL-terminated C string.
    let cstr = unsafe { CStr::from_ptr(ptr) };
    cstr.to_str().map(str::to_owned).map_err(|err| {
        RnxError::new(
            ErrorCode::ConfigInvalid,
            format!("Argument '{field}' is not valid UTF-8: {err}"),
        )
        .with_detail("field", field)
        .with_detail("reason", "invalid UTF-8")
    })
}

unsafe fn read_optional_bytes(
    ptr: *const u8,
    len: usize,
    field: &'static str,
) -> Result<Vec<u8>, RnxError> {
    if len == 0 {
        return Ok(Vec::new());
    }
    if ptr.is_null() {
        return Err(RnxError::new(
            ErrorCode::ConfigInvalid,
            format!("Buffer '{field}' has non-zero length {len} but NULL pointer"),
        )
        .with_detail("field", field)
        .with_detail("reason", "null buffer pointer"));
    }
    // SAFETY: Caller guarantees `ptr` is valid for reads of `len` bytes.
    Ok(unsafe { slice::from_raw_parts(ptr, len) }.to_vec())
}

fn clone_abort_handle(abort_handle: *const RnxAbortHandle) -> AbortHandle {
    if abort_handle.is_null() {
        AbortHandle::new()
    } else {
        // SAFETY: Caller guarantees non-null `abort_handle` is a live `RnxAbortHandle`.
        unsafe { (*abort_handle).0.clone() }
    }
}

fn invoke_json_completion(
    on_complete: RnxJsonCompletionCallback,
    user_data: SendPtr,
    res: Result<String, RnxError>,
) {
    let Some(cb) = on_complete else {
        return;
    };
    let (ok, payload) = match res {
        Ok(json) => (true, json),
        Err(err) => (false, error_to_json(&err)),
    };
    let c_payload = CString::new(payload).unwrap_or_else(|_| {
        CString::new(
            r#"{"code":"INTERNAL_ERROR","numericCode":1699,"category":"config","message":"interior NUL"}"#,
        )
        .expect("static JSON")
    });
    // SAFETY: `cb` and `user_data` are provided by the caller for completion delivery.
    unsafe { cb(user_data.as_ptr(), ok, c_payload.as_ptr()) };
}

/// Returns a heap-allocated NUL-terminated version string; free with [`rnx_string_free`].
#[unsafe(no_mangle)]
pub extern "C" fn rnx_core_version() -> *mut c_char {
    to_c_string(CRATE_VERSION.to_owned())
}

/// Releases a string allocated by this library. Safe to call with NULL.
///
/// # Safety
///
/// `ptr` must be NULL or a pointer previously returned by `rnx_*` string APIs, freed at most once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rnx_string_free(ptr: *mut c_char) {
    if !ptr.is_null() {
        // SAFETY: Pointer was allocated via `CString::into_raw`.
        unsafe {
            let _ = CString::from_raw(ptr);
        }
    }
}

/// Releases a byte buffer allocated by this library. Safe to call with empty buffers.
///
/// # Safety
///
/// `buf` must have been produced by this library and freed at most once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rnx_buffer_free(buf: RnxByteBuffer) {
    if !buf.ptr.is_null() && buf.cap > 0 {
        // SAFETY: Buffer originated from `Vec::from_raw_parts` via `RnxByteBuffer::from_vec`.
        unsafe {
            let _ = Vec::from_raw_parts(buf.ptr, buf.len, buf.cap);
        }
    }
}

/// Releases the string owned by an [`RnxJsonResult`]. Safe to call with NULL.
///
/// # Safety
///
/// `res` must be NULL or point to a valid [`RnxJsonResult`] freed at most once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rnx_json_result_free(res: *mut RnxJsonResult) {
    if let Some(target) = unsafe { res.as_mut() } {
        // SAFETY: `target.json` was returned by `to_c_string`.
        unsafe { rnx_string_free(target.json) };
        target.json = ptr::null_mut();
    }
}

/// Releases the buffer and error string owned by an [`RnxBytesResult`]. Safe to call with NULL.
///
/// # Safety
///
/// `res` must be NULL or point to a valid [`RnxBytesResult`] freed at most once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rnx_bytes_result_free(res: *mut RnxBytesResult) {
    if let Some(target) = unsafe { res.as_mut() } {
        // SAFETY: Both fields are owned by Rust allocations.
        unsafe {
            rnx_buffer_free(RnxByteBuffer {
                ptr: target.data.ptr,
                len: target.data.len,
                cap: target.data.cap,
            });
            rnx_string_free(target.error_json);
        }
        target.data = RnxByteBuffer::empty();
        target.error_json = ptr::null_mut();
    }
}

/// Allocates a new cooperative abort handle.
#[unsafe(no_mangle)]
pub extern "C" fn rnx_abort_new() -> *mut RnxAbortHandle {
    Box::into_raw(Box::new(RnxAbortHandle(AbortHandle::new())))
}

/// Atomically triggers cancellation on `handle`. Safe to call from any thread or with NULL.
///
/// # Safety
///
/// `handle` must be NULL or point to a live [`RnxAbortHandle`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rnx_abort_trigger(handle: *const RnxAbortHandle) {
    if !handle.is_null() {
        // SAFETY: Caller guarantees `handle` is live during this call.
        unsafe { (*handle).0.abort() };
    }
}

/// Returns `true` if `handle` has been aborted. Returns `false` for NULL.
///
/// # Safety
///
/// `handle` must be NULL or point to a live [`RnxAbortHandle`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rnx_abort_is_aborted(handle: *const RnxAbortHandle) -> bool {
    if handle.is_null() {
        false
    } else {
        // SAFETY: Caller guarantees `handle` is live during this call.
        unsafe { (*handle).0.is_aborted() }
    }
}

/// Releases an abort handle allocated by [`rnx_abort_new`]. Safe to call with NULL.
///
/// # Safety
///
/// `handle` must be NULL or a live pointer returned by [`rnx_abort_new`], freed at most once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rnx_abort_free(handle: *mut RnxAbortHandle) {
    if !handle.is_null() {
        // SAFETY: Handle originated from `Box::into_raw`.
        unsafe {
            let _ = Box::from_raw(handle);
        }
    }
}

/// Allocates a new thread-safe runtime handle.
#[unsafe(no_mangle)]
pub extern "C" fn rnx_runtime_new() -> *mut RnxRuntimeHandle {
    Box::into_raw(Box::new(RnxRuntimeHandle(Arc::new(RuntimeState::new()))))
}

/// Releases the caller's reference to a runtime handle. Active worker threads finish safely.
///
/// # Safety
///
/// `handle` must be NULL or a live pointer returned by [`rnx_runtime_new`], freed at most once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rnx_runtime_free(handle: *mut RnxRuntimeHandle) {
    if !handle.is_null() {
        // SAFETY: Handle originated from `Box::into_raw`.
        unsafe {
            let _ = Box::from_raw(handle);
        }
    }
}

/// Registers a host function spec from JSON.
///
/// # Safety
///
/// `runtime` must be a live handle and `spec_json` must be a valid UTF-8 C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rnx_runtime_register_host_function(
    runtime: *mut RnxRuntimeHandle,
    spec_json: *const c_char,
) -> RnxJsonResult {
    catch_unwind(AssertUnwindSafe(|| {
        if runtime.is_null() {
            return json_err(&RnxError::new(
                ErrorCode::ConfigInvalid,
                "runtime handle must not be NULL",
            ));
        }
        // SAFETY: Caller guarantees valid pointers.
        let spec = match unsafe { read_c_str(spec_json, "spec_json") } {
            Ok(s) => s,
            Err(err) => return json_err(&err),
        };
        let state = unsafe { &(*runtime).0 };
        match state.register_host_function(&spec) {
            Ok(()) => json_ok("{}".to_owned()),
            Err(err) => json_err(&err),
        }
    }))
    .unwrap_or_else(|_| json_panic())
}

/// Validates, compiles, and caches a `.wasm` module under `key_json`.
///
/// # Safety
///
/// Pointers must remain valid for the duration of the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rnx_runtime_compile_module(
    runtime: *mut RnxRuntimeHandle,
    key_json: *const c_char,
    wasm_ptr: *const u8,
    wasm_len: usize,
) -> RnxJsonResult {
    catch_unwind(AssertUnwindSafe(|| {
        if runtime.is_null() {
            return json_err(&RnxError::new(
                ErrorCode::ConfigInvalid,
                "runtime handle must not be NULL",
            ));
        }
        // SAFETY: Caller guarantees valid pointers.
        let key = match unsafe { read_c_str(key_json, "key_json") } {
            Ok(s) => s,
            Err(err) => return json_err(&err),
        };
        let bytes = match unsafe { read_optional_bytes(wasm_ptr, wasm_len, "wasm_ptr") } {
            Ok(b) => b,
            Err(err) => return json_err(&err),
        };
        let state = unsafe { &(*runtime).0 };
        match state.compile_module(&key, &bytes) {
            Ok(()) => json_ok("{}".to_owned()),
            Err(err) => json_err(&err),
        }
    }))
    .unwrap_or_else(|_| json_panic())
}

/// Evicts every cached compiled module belonging to `extension_id`.
///
/// # Safety
///
/// `runtime` and `extension_id` must be valid when non-null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rnx_runtime_invalidate_extension(
    runtime: *mut RnxRuntimeHandle,
    extension_id: *const c_char,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if runtime.is_null() || extension_id.is_null() {
            return;
        }
        // SAFETY: Caller guarantees valid pointers.
        if let Ok(ext_id) = unsafe { read_c_str(extension_id, "extension_id") } {
            unsafe { &(*runtime).0 }.invalidate_extension(&ext_id);
        }
    }));
}

/// Streams, validates, verifies integrity/signatures, and atomically extracts a `.zip` file.
///
/// # Safety
///
/// All non-null string pointers must be valid NUL-terminated UTF-8 strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rnx_validate_and_extract_file(
    zip_path: *const c_char,
    staging_root: *const c_char,
    dest_dir: *const c_char,
    options_json: *const c_char,
    abort_handle: *const RnxAbortHandle,
    on_event: RnxValidationEventCallback,
    user_data: *mut c_void,
) -> RnxJsonResult {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Caller guarantees valid pointers for the duration of the call.
        let zip = match unsafe { read_c_str(zip_path, "zip_path") } {
            Ok(s) => s,
            Err(err) => return json_err(&err),
        };
        let staging = match unsafe { read_c_str(staging_root, "staging_root") } {
            Ok(s) => s,
            Err(err) => return json_err(&err),
        };
        let dest = match unsafe { read_c_str(dest_dir, "dest_dir") } {
            Ok(s) => s,
            Err(err) => return json_err(&err),
        };
        let opts = match unsafe { read_c_str(options_json, "options_json") } {
            Ok(s) => s,
            Err(err) => return json_err(&err),
        };
        let abort = clone_abort_handle(abort_handle);
        let ud = SendPtr(user_data);

        let res = validate_and_extract_file_sync(&zip, &staging, &dest, &opts, &abort, |json| {
            let Some(cb) = on_event else {
                return true;
            };
            let Ok(cstr) = CString::new(json) else {
                return true;
            };
            // SAFETY: Callback and `user_data` remain valid for the duration of this call.
            unsafe { cb(cstr.as_ptr(), ud.as_ptr()) }
        });
        match res {
            Ok(summary_json) => json_ok(summary_json),
            Err(err) => json_err(&err),
        }
    }))
    .unwrap_or_else(|_| json_panic())
}

/// Runs [`rnx_validate_and_extract_file`] on a dedicated Rust worker thread.
///
/// # Safety
///
/// Input strings are copied immediately before returning; `user_data` must remain valid until
/// `on_complete` finishes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rnx_validate_and_extract_file_async(
    zip_path: *const c_char,
    staging_root: *const c_char,
    dest_dir: *const c_char,
    options_json: *const c_char,
    abort_handle: *const RnxAbortHandle,
    on_event: RnxValidationEventCallback,
    on_complete: RnxJsonCompletionCallback,
    user_data: *mut c_void,
) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        let ud = SendPtr(user_data);
        // SAFETY: Caller guarantees valid string pointers for the call duration.
        let zip = match unsafe { read_c_str(zip_path, "zip_path") } {
            Ok(s) => s,
            Err(err) => {
                invoke_json_completion(on_complete, ud, Err(err));
                return false;
            }
        };
        let staging = match unsafe { read_c_str(staging_root, "staging_root") } {
            Ok(s) => s,
            Err(err) => {
                invoke_json_completion(on_complete, ud, Err(err));
                return false;
            }
        };
        let dest = match unsafe { read_c_str(dest_dir, "dest_dir") } {
            Ok(s) => s,
            Err(err) => {
                invoke_json_completion(on_complete, ud, Err(err));
                return false;
            }
        };
        let opts = match unsafe { read_c_str(options_json, "options_json") } {
            Ok(s) => s,
            Err(err) => {
                invoke_json_completion(on_complete, ud, Err(err));
                return false;
            }
        };
        let abort = clone_abort_handle(abort_handle);

        let spawned = thread::Builder::new()
            .name("rnx-validate-worker".to_owned())
            .spawn(move || {
                let res = catch_unwind(AssertUnwindSafe(|| {
                    validate_and_extract_file_sync(&zip, &staging, &dest, &opts, &abort, |json| {
                        let Some(cb) = on_event else {
                            return true;
                        };
                        let Ok(cstr) = CString::new(json) else {
                            return true;
                        };
                        // SAFETY: Callback and `user_data` remain valid until `on_complete`.
                        unsafe { cb(cstr.as_ptr(), ud.as_ptr()) }
                    })
                }))
                .unwrap_or_else(|_| {
                    Err(RnxError::new(
                        ErrorCode::InternalError,
                        "Unexpected panic in validation worker thread",
                    ))
                });
                invoke_json_completion(on_complete, ud, res);
            });
        match spawned {
            Ok(_) => true,
            Err(err) => {
                invoke_json_completion(
                    on_complete,
                    ud,
                    Err(RnxError::new(
                        ErrorCode::InternalError,
                        format!("Failed to spawn validation worker thread: {err}"),
                    )),
                );
                false
            }
        }
    }))
    .unwrap_or(false)
}

/// Validates an in-memory `.zip` byte slice and extracts it to `dest_dir` on a dedicated Rust
/// worker thread.
///
/// # Safety
///
/// Input bytes and strings are copied before returning. `user_data` must remain valid until
/// `on_complete` finishes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rnx_validate_and_extract_bytes_async(
    zip_ptr: *const u8,
    zip_len: usize,
    staging_root: *const c_char,
    dest_dir: *const c_char,
    options_json: *const c_char,
    abort_handle: *const RnxAbortHandle,
    on_event: RnxValidationEventCallback,
    on_complete: RnxJsonCompletionCallback,
    user_data: *mut c_void,
) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        let ud = SendPtr(user_data);
        // SAFETY: Caller guarantees valid pointers for copying before return.
        let zip_bytes = match unsafe { read_optional_bytes(zip_ptr, zip_len, "zip_ptr") } {
            Ok(b) => b,
            Err(err) => {
                invoke_json_completion(on_complete, ud, Err(err));
                return false;
            }
        };
        let staging = match unsafe { read_c_str(staging_root, "staging_root") } {
            Ok(s) => s,
            Err(err) => {
                invoke_json_completion(on_complete, ud, Err(err));
                return false;
            }
        };
        let dest = match unsafe { read_c_str(dest_dir, "dest_dir") } {
            Ok(s) => s,
            Err(err) => {
                invoke_json_completion(on_complete, ud, Err(err));
                return false;
            }
        };
        let opts = match unsafe { read_c_str(options_json, "options_json") } {
            Ok(s) => s,
            Err(err) => {
                invoke_json_completion(on_complete, ud, Err(err));
                return false;
            }
        };
        let abort = clone_abort_handle(abort_handle);

        let spawned = thread::Builder::new()
            .name("rnx-validate-worker".to_owned())
            .spawn(move || {
                let res = catch_unwind(AssertUnwindSafe(|| {
                    validate_and_extract_bytes_sync(
                        &zip_bytes,
                        &staging,
                        &dest,
                        &opts,
                        &abort,
                        |json| {
                            let Some(cb) = on_event else {
                                return true;
                            };
                            let Ok(cstr) = CString::new(json) else {
                                return true;
                            };
                            // SAFETY: Callback and `user_data` remain valid until `on_complete`.
                            unsafe { cb(cstr.as_ptr(), ud.as_ptr()) }
                        },
                    )
                }))
                .unwrap_or_else(|_| {
                    Err(RnxError::new(
                        ErrorCode::InternalError,
                        "Unexpected panic in validation worker thread",
                    ))
                });
                invoke_json_completion(on_complete, ud, res);
            });
        match spawned {
            Ok(_) => true,
            Err(err) => {
                invoke_json_completion(
                    on_complete,
                    ud,
                    Err(RnxError::new(
                        ErrorCode::InternalError,
                        format!("Failed to spawn validation worker thread: {err}"),
                    )),
                );
                false
            }
        }
    }))
    .unwrap_or(false)
}

/// Promotes a previously staged directory strictly inside `<sandbox_root>/staging` into an
/// active immutable extension slot and atomically updates `registry.json`.
///
/// # Safety
///
/// All non-null pointers must remain valid for the duration of this call. `runtime` and `source`
/// may be NULL.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rnx_storage_commit_staged(
    sandbox_root: *const c_char,
    runtime: *mut RnxRuntimeHandle,
    staged_dir: *const c_char,
    summary_json: *const c_char,
    source: *const c_char,
) -> RnxJsonResult {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Caller guarantees valid string pointers.
        let root = match unsafe { read_c_str(sandbox_root, "sandbox_root") } {
            Ok(s) => s,
            Err(err) => return json_err(&err),
        };
        let staged = match unsafe { read_c_str(staged_dir, "staged_dir") } {
            Ok(s) => s,
            Err(err) => return json_err(&err),
        };
        let summary = match unsafe { read_c_str(summary_json, "summary_json") } {
            Ok(s) => s,
            Err(err) => return json_err(&err),
        };
        let src = if source.is_null() {
            None
        } else {
            // SAFETY: Caller guarantees valid string when non-null.
            match unsafe { read_c_str(source, "source") } {
                Ok(s) => Some(s),
                Err(err) => return json_err(&err),
            }
        };
        let rt_ref = if runtime.is_null() {
            None
        } else {
            // SAFETY: Caller guarantees non-null `runtime` is live.
            Some(unsafe { (*runtime).0.as_ref() })
        };
        match commit_staged(&root, rt_ref, &staged, &summary, src.as_deref()) {
            Ok(json) => json_ok(json),
            Err(err) => json_err(&err),
        }
    }))
    .unwrap_or_else(|_| json_panic())
}

/// Removes a staged directory strictly inside `<sandbox_root>/staging`. Idempotent when absent.
///
/// # Safety
///
/// Both string pointers must be valid NUL-terminated UTF-8 strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rnx_storage_cleanup_staged(
    sandbox_root: *const c_char,
    staged_dir: *const c_char,
) -> RnxJsonResult {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Caller guarantees valid string pointers.
        let root = match unsafe { read_c_str(sandbox_root, "sandbox_root") } {
            Ok(s) => s,
            Err(err) => return json_err(&err),
        };
        let staged = match unsafe { read_c_str(staged_dir, "staged_dir") } {
            Ok(s) => s,
            Err(err) => return json_err(&err),
        };
        match cleanup_staged(&root, &staged) {
            Ok(()) => json_ok("{}".to_owned()),
            Err(err) => json_err(&err),
        }
    }))
    .unwrap_or_else(|_| json_panic())
}

/// Streams a file from disk and verifies its SHA-256 digest and optional exact byte length.
///
/// # Safety
///
/// `file_path` and `expected_sha256` must be valid NUL-terminated UTF-8 strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rnx_verify_file_sha256(
    file_path: *const c_char,
    expected_sha256: *const c_char,
    expected_size: i64,
) -> RnxJsonResult {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Caller guarantees valid string pointers.
        let path = match unsafe { read_c_str(file_path, "file_path") } {
            Ok(s) => s,
            Err(err) => return json_err(&err),
        };
        let sha = match unsafe { read_c_str(expected_sha256, "expected_sha256") } {
            Ok(s) => s,
            Err(err) => return json_err(&err),
        };
        let expected_len = if expected_size >= 0 {
            Some(expected_size.cast_unsigned())
        } else {
            None
        };
        match verify_file_sha256(&path, &sha, expected_len) {
            Ok(()) => json_ok("{}".to_owned()),
            Err(err) => json_err(&err),
        }
    }))
    .unwrap_or_else(|_| json_panic())
}

/// Executes a WASM function asynchronously on a dedicated Rust worker thread.
///
/// # Safety
///
/// Input strings and buffers are copied before returning. `user_data` must remain valid until
/// `on_complete` finishes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rnx_runtime_invoke_bytes_async(
    runtime: *mut RnxRuntimeHandle,
    key_json: *const c_char,
    wasm_ptr: *const u8,
    wasm_len: usize,
    request_json: *const c_char,
    payload_ptr: *const u8,
    payload_len: usize,
    abort_handle: *const RnxAbortHandle,
    on_host_call: RnxHostCallCallback,
    on_complete: RnxInvokeCompletionCallback,
    user_data: *mut c_void,
) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        let ud = SendPtr(user_data);
        if runtime.is_null() {
            invoke_error_completion(
                on_complete,
                ud,
                &RnxError::new(ErrorCode::ConfigInvalid, "runtime handle must not be NULL"),
            );
            return false;
        }
        // SAFETY: Caller guarantees valid pointers for copying before return.
        let key = match unsafe { read_c_str(key_json, "key_json") } {
            Ok(s) => s,
            Err(err) => {
                invoke_error_completion(on_complete, ud, &err);
                return false;
            }
        };
        let request = match unsafe { read_c_str(request_json, "request_json") } {
            Ok(s) => s,
            Err(err) => {
                invoke_error_completion(on_complete, ud, &err);
                return false;
            }
        };
        let wasm_bytes = match unsafe { read_optional_bytes(wasm_ptr, wasm_len, "wasm_ptr") } {
            Ok(b) if b.is_empty() => None,
            Ok(b) => Some(b),
            Err(err) => {
                invoke_error_completion(on_complete, ud, &err);
                return false;
            }
        };
        let payload = match unsafe { read_optional_bytes(payload_ptr, payload_len, "payload_ptr") }
        {
            Ok(b) => b,
            Err(err) => {
                invoke_error_completion(on_complete, ud, &err);
                return false;
            }
        };
        let abort = clone_abort_handle(abort_handle);
        let state = Arc::clone(unsafe { &(*runtime).0 });

        let spawned = state.invoke_bytes_on_thread(
            key,
            wasm_bytes,
            request,
            payload,
            abort,
            move |call_id, meta_json, bytes| {
                let Some(cb) = on_host_call else {
                    return;
                };
                let c_meta = CString::new(meta_json)
                    .unwrap_or_else(|_| CString::new("{}").expect("static JSON"));
                let ptr = if bytes.is_empty() {
                    ptr::null()
                } else {
                    bytes.as_ptr()
                };
                // SAFETY: `cb` and `user_data` remain valid until `on_complete` finishes.
                unsafe { cb(ud.as_ptr(), call_id, c_meta.as_ptr(), ptr, bytes.len()) };
            },
            move |result| {
                let Some(cb) = on_complete else {
                    return;
                };
                match result {
                    Ok((output, meta_json)) => {
                        let c_meta = CString::new(meta_json)
                            .unwrap_or_else(|_| CString::new("{}").expect("static JSON"));
                        let ptr = if output.payload.is_empty() {
                            ptr::null()
                        } else {
                            output.payload.as_ptr()
                        };
                        // SAFETY: Borrowed pointers stay valid for the callback duration.
                        unsafe {
                            cb(
                                ud.as_ptr(),
                                true,
                                codec_to_u8(output.codec),
                                ptr,
                                output.payload.len(),
                                c_meta.as_ptr(),
                                ptr::null(),
                            );
                        }
                    }
                    Err(err) => invoke_error_completion(Some(cb), ud, &err),
                }
            },
        );

        match spawned {
            Ok(()) => true,
            Err(err) => {
                invoke_error_completion(on_complete, ud, &err);
                false
            }
        }
    }))
    .unwrap_or(false)
}

fn invoke_error_completion(on_complete: RnxInvokeCompletionCallback, ud: SendPtr, err: &RnxError) {
    let Some(cb) = on_complete else {
        return;
    };
    let c_err = CString::new(error_to_json(err)).unwrap_or_else(|_| {
        CString::new(
            r#"{"code":"INTERNAL_ERROR","numericCode":1699,"category":"config","message":"error serialization failed"}"#,
        )
        .expect("static JSON")
    });
    // SAFETY: Borrowed pointers stay valid for the callback duration.
    unsafe {
        cb(
            ud.as_ptr(),
            false,
            0,
            ptr::null(),
            0,
            ptr::null(),
            c_err.as_ptr(),
        )
    };
}

/// Resumes a suspended host call identified by `call_id` with a successful payload.
///
/// # Safety
///
/// `runtime` must be a valid handle; `payload_ptr` must be valid for `payload_len` bytes when
/// `payload_len > 0`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rnx_runtime_resolve_host_call(
    runtime: *mut RnxRuntimeHandle,
    call_id: u64,
    codec: u8,
    payload_ptr: *const u8,
    payload_len: usize,
) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        if runtime.is_null() {
            return false;
        }
        let Ok(parsed_codec) = codec_from_u8(codec) else {
            return false;
        };
        // SAFETY: Caller guarantees valid pointer for `payload_len` bytes.
        let Ok(payload) = (unsafe { read_optional_bytes(payload_ptr, payload_len, "payload_ptr") })
        else {
            return false;
        };
        unsafe { &(*runtime).0 }.resolve_host_call(call_id, parsed_codec, payload)
    }))
    .unwrap_or(false)
}

/// Resumes a suspended host call identified by `call_id` with a wire error JSON payload.
///
/// # Safety
///
/// `runtime` and `error_json` must be valid when non-null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rnx_runtime_reject_host_call(
    runtime: *mut RnxRuntimeHandle,
    call_id: u64,
    error_json: *const c_char,
) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        if runtime.is_null() {
            return false;
        }
        let msg = if error_json.is_null() {
            String::new()
        } else {
            // SAFETY: Caller guarantees valid NUL-terminated UTF-8 string.
            match unsafe { read_c_str(error_json, "error_json") } {
                Ok(s) => s,
                Err(_) => return false,
            }
        };
        unsafe { &(*runtime).0 }.reject_host_call(call_id, &msg)
    }))
    .unwrap_or(false)
}

/// Validates, extracts into an immutable slot, and commits `zip_path` into sandbox storage on a
/// dedicated Rust worker thread.
///
/// # Safety
///
/// Input strings are copied before returning. `user_data` must remain valid until `on_complete`
/// finishes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rnx_storage_install_from_file_async(
    sandbox_root: *const c_char,
    zip_path: *const c_char,
    options_json: *const c_char,
    source: *const c_char,
    abort_handle: *const RnxAbortHandle,
    on_event: RnxValidationEventCallback,
    on_complete: RnxJsonCompletionCallback,
    user_data: *mut c_void,
) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        let ud = SendPtr(user_data);
        // SAFETY: Caller guarantees valid NUL-terminated UTF-8 strings for copying.
        let root = match unsafe { read_c_str(sandbox_root, "sandbox_root") } {
            Ok(s) => s,
            Err(err) => {
                invoke_json_completion(on_complete, ud, Err(err));
                return false;
            }
        };
        let zip = match unsafe { read_c_str(zip_path, "zip_path") } {
            Ok(s) => s,
            Err(err) => {
                invoke_json_completion(on_complete, ud, Err(err));
                return false;
            }
        };
        let opts = match unsafe { read_c_str(options_json, "options_json") } {
            Ok(s) => s,
            Err(err) => {
                invoke_json_completion(on_complete, ud, Err(err));
                return false;
            }
        };
        let src = if source.is_null() {
            None
        } else {
            // SAFETY: Caller guarantees valid string when non-null.
            match unsafe { read_c_str(source, "source") } {
                Ok(s) => Some(s),
                Err(err) => {
                    invoke_json_completion(on_complete, ud, Err(err));
                    return false;
                }
            }
        };
        let abort = clone_abort_handle(abort_handle);

        let spawned = thread::Builder::new()
            .name("rnx-install-worker".to_owned())
            .spawn(move || {
                let res = catch_unwind(AssertUnwindSafe(|| {
                    install_from_file(&root, &zip, &opts, src.as_deref(), &abort, |json| {
                        let Some(cb) = on_event else {
                            return true;
                        };
                        let Ok(cstr) = CString::new(json) else {
                            return true;
                        };
                        // SAFETY: Callback and `user_data` stay valid until `on_complete`.
                        unsafe { cb(cstr.as_ptr(), ud.as_ptr()) }
                    })
                }))
                .unwrap_or_else(|_| {
                    Err(RnxError::new(
                        ErrorCode::InternalError,
                        "Unexpected panic in install worker thread",
                    ))
                });
                invoke_json_completion(on_complete, ud, res);
            });
        match spawned {
            Ok(_) => true,
            Err(err) => {
                invoke_json_completion(
                    on_complete,
                    ud,
                    Err(RnxError::new(
                        ErrorCode::InternalError,
                        format!("Failed to spawn install worker thread: {err}"),
                    )),
                );
                false
            }
        }
    }))
    .unwrap_or(false)
}

/// Lists all installed extensions as a JSON array.
///
/// # Safety
///
/// `sandbox_root` must be a valid NUL-terminated UTF-8 string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rnx_storage_list(sandbox_root: *const c_char) -> RnxJsonResult {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Caller guarantees valid string pointer.
        let root = match unsafe { read_c_str(sandbox_root, "sandbox_root") } {
            Ok(s) => s,
            Err(err) => return json_err(&err),
        };
        match list_extensions(&root) {
            Ok(json) => json_ok(json),
            Err(err) => json_err(&err),
        }
    }))
    .unwrap_or_else(|_| json_panic())
}

/// Fetches a single installed extension record JSON (or `"null"` if absent).
///
/// # Safety
///
/// Both string pointers must be valid NUL-terminated UTF-8 strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rnx_storage_get(
    sandbox_root: *const c_char,
    extension_id: *const c_char,
) -> RnxJsonResult {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Caller guarantees valid string pointers.
        let root = match unsafe { read_c_str(sandbox_root, "sandbox_root") } {
            Ok(s) => s,
            Err(err) => return json_err(&err),
        };
        let ext_id = match unsafe { read_c_str(extension_id, "extension_id") } {
            Ok(s) => s,
            Err(err) => return json_err(&err),
        };
        match get_extension(&root, &ext_id) {
            Ok(json) => json_ok(json),
            Err(err) => json_err(&err),
        }
    }))
    .unwrap_or_else(|_| json_panic())
}

/// Enables or disables an installed extension in sandbox storage.
///
/// # Safety
///
/// Both string pointers must be valid NUL-terminated UTF-8 strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rnx_storage_set_enabled(
    sandbox_root: *const c_char,
    extension_id: *const c_char,
    enabled: bool,
) -> RnxJsonResult {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Caller guarantees valid string pointers.
        let root = match unsafe { read_c_str(sandbox_root, "sandbox_root") } {
            Ok(s) => s,
            Err(err) => return json_err(&err),
        };
        let ext_id = match unsafe { read_c_str(extension_id, "extension_id") } {
            Ok(s) => s,
            Err(err) => return json_err(&err),
        };
        match set_extension_enabled(&root, &ext_id, enabled) {
            Ok(json) => json_ok(json),
            Err(err) => json_err(&err),
        }
    }))
    .unwrap_or_else(|_| json_panic())
}

/// Verifies stored files for an extension under `verify_on_load` (`"wasm-only"`, `"all"`,
/// `"none"`).
///
/// # Safety
///
/// All string pointers must be valid NUL-terminated UTF-8 strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rnx_storage_verify_extension(
    sandbox_root: *const c_char,
    extension_id: *const c_char,
    verify_on_load: *const c_char,
) -> RnxJsonResult {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Caller guarantees valid string pointers.
        let root = match unsafe { read_c_str(sandbox_root, "sandbox_root") } {
            Ok(s) => s,
            Err(err) => return json_err(&err),
        };
        let ext_id = match unsafe { read_c_str(extension_id, "extension_id") } {
            Ok(s) => s,
            Err(err) => return json_err(&err),
        };
        let mode_str = if verify_on_load.is_null() {
            "wasm-only".to_owned()
        } else {
            match unsafe { read_c_str(verify_on_load, "verify_on_load") } {
                Ok(s) => s,
                Err(err) => return json_err(&err),
            }
        };
        let mode = match parse_verify_on_load(&mode_str) {
            Ok(m) => m,
            Err(err) => return json_err(&err),
        };
        match verify_extension(&root, &ext_id, mode) {
            Ok(()) => json_ok("{}".to_owned()),
            Err(err) => json_err(&err),
        }
    }))
    .unwrap_or_else(|_| json_panic())
}

/// Returns a percent-encoded `file://` URI for a declared asset in an installed extension.
///
/// # Safety
///
/// All non-null string pointers must be valid NUL-terminated UTF-8 strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rnx_storage_get_asset_uri(
    sandbox_root: *const c_char,
    extension_id: *const c_char,
    rel_path: *const c_char,
    verify_on_load: *const c_char,
) -> RnxJsonResult {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Caller guarantees valid string pointers.
        let root = match unsafe { read_c_str(sandbox_root, "sandbox_root") } {
            Ok(s) => s,
            Err(err) => return json_err(&err),
        };
        let ext_id = match unsafe { read_c_str(extension_id, "extension_id") } {
            Ok(s) => s,
            Err(err) => return json_err(&err),
        };
        let rel = match unsafe { read_c_str(rel_path, "rel_path") } {
            Ok(s) => s,
            Err(err) => return json_err(&err),
        };
        let mode_str = if verify_on_load.is_null() {
            "wasm-only".to_owned()
        } else {
            match unsafe { read_c_str(verify_on_load, "verify_on_load") } {
                Ok(s) => s,
                Err(err) => return json_err(&err),
            }
        };
        let mode = match parse_verify_on_load(&mode_str) {
            Ok(m) => m,
            Err(err) => return json_err(&err),
        };
        match get_asset_uri(&root, &ext_id, &rel, mode) {
            Ok(uri) => json_ok(serde_json::json!({ "uri": uri }).to_string()),
            Err(err) => json_err(&err),
        }
    }))
    .unwrap_or_else(|_| json_panic())
}

/// Reads an asset (`"asset"`) or WASM module (`"wasm"`) directly from sandbox storage.
///
/// # Safety
///
/// All non-null string pointers must be valid NUL-terminated UTF-8 strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rnx_storage_read_file(
    sandbox_root: *const c_char,
    extension_id: *const c_char,
    rel_path: *const c_char,
    kind: *const c_char,
    verify_on_load: *const c_char,
) -> RnxBytesResult {
    let fail = |err: &RnxError| RnxBytesResult {
        ok: false,
        data: RnxByteBuffer::empty(),
        error_json: to_c_string(error_to_json(err)),
    };
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Caller guarantees valid string pointers.
        let root = match unsafe { read_c_str(sandbox_root, "sandbox_root") } {
            Ok(s) => s,
            Err(err) => return fail(&err),
        };
        let ext_id = match unsafe { read_c_str(extension_id, "extension_id") } {
            Ok(s) => s,
            Err(err) => return fail(&err),
        };
        let rel = match unsafe { read_c_str(rel_path, "rel_path") } {
            Ok(s) => s,
            Err(err) => return fail(&err),
        };
        let kind_s = match unsafe { read_c_str(kind, "kind") } {
            Ok(s) => s,
            Err(err) => return fail(&err),
        };
        let mode_str = if verify_on_load.is_null() {
            "wasm-only".to_owned()
        } else {
            match unsafe { read_c_str(verify_on_load, "verify_on_load") } {
                Ok(s) => s,
                Err(err) => return fail(&err),
            }
        };
        let mode = match parse_verify_on_load(&mode_str) {
            Ok(m) => m,
            Err(err) => return fail(&err),
        };
        match read_extension_file(&root, &ext_id, &rel, &kind_s, mode) {
            Ok(bytes) => RnxBytesResult {
                ok: true,
                data: RnxByteBuffer::from_vec(bytes),
                error_json: ptr::null_mut(),
            },
            Err(err) => fail(&err),
        }
    }))
    .unwrap_or_else(|_| {
        fail(&RnxError::new(
            ErrorCode::InternalError,
            "Unexpected panic caught at rnx_storage_read_file",
        ))
    })
}

/// Removes an installed extension from sandbox storage and evicts its compiled modules from
/// `runtime` when non-null.
///
/// # Safety
///
/// All non-null pointers must remain valid for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rnx_storage_uninstall(
    sandbox_root: *const c_char,
    runtime: *mut RnxRuntimeHandle,
    extension_id: *const c_char,
) -> RnxJsonResult {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Caller guarantees valid string pointers.
        let root = match unsafe { read_c_str(sandbox_root, "sandbox_root") } {
            Ok(s) => s,
            Err(err) => return json_err(&err),
        };
        let ext_id = match unsafe { read_c_str(extension_id, "extension_id") } {
            Ok(s) => s,
            Err(err) => return json_err(&err),
        };
        let rt_ref = if runtime.is_null() {
            None
        } else {
            // SAFETY: Caller guarantees non-null `runtime` is live.
            Some(unsafe { (*runtime).0.as_ref() })
        };
        match uninstall_extension(&root, rt_ref, &ext_id) {
            Ok(()) => json_ok("{}".to_owned()),
            Err(err) => json_err(&err),
        }
    }))
    .unwrap_or_else(|_| json_panic())
}

/// Invokes a function from an installed extension in sandbox storage on a Rust worker thread,
/// verifying disk SHA-256 according to `limits.verifyOnLoad` before serving cached modules.
///
/// # Safety
///
/// Inputs are copied before returning. `user_data` must remain valid until `on_complete` finishes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rnx_runtime_invoke_installed_async(
    runtime: *mut RnxRuntimeHandle,
    sandbox_root: *const c_char,
    extension_id: *const c_char,
    function_name: *const c_char,
    request_json: *const c_char,
    payload_ptr: *const u8,
    payload_len: usize,
    abort_handle: *const RnxAbortHandle,
    on_host_call: RnxHostCallCallback,
    on_complete: RnxInvokeCompletionCallback,
    user_data: *mut c_void,
) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        let ud = SendPtr(user_data);
        if runtime.is_null() {
            invoke_error_completion(
                on_complete,
                ud,
                &RnxError::new(ErrorCode::ConfigInvalid, "runtime handle must not be NULL"),
            );
            return false;
        }
        // SAFETY: Caller guarantees valid pointers for copying before return.
        let root = match unsafe { read_c_str(sandbox_root, "sandbox_root") } {
            Ok(s) => s,
            Err(err) => {
                invoke_error_completion(on_complete, ud, &err);
                return false;
            }
        };
        let ext_id = match unsafe { read_c_str(extension_id, "extension_id") } {
            Ok(s) => s,
            Err(err) => {
                invoke_error_completion(on_complete, ud, &err);
                return false;
            }
        };
        let fn_name = match unsafe { read_c_str(function_name, "function_name") } {
            Ok(s) => s,
            Err(err) => {
                invoke_error_completion(on_complete, ud, &err);
                return false;
            }
        };
        let request = match unsafe { read_c_str(request_json, "request_json") } {
            Ok(s) => s,
            Err(err) => {
                invoke_error_completion(on_complete, ud, &err);
                return false;
            }
        };
        let payload = match unsafe { read_optional_bytes(payload_ptr, payload_len, "payload_ptr") }
        {
            Ok(b) => b,
            Err(err) => {
                invoke_error_completion(on_complete, ud, &err);
                return false;
            }
        };
        let abort = clone_abort_handle(abort_handle);
        let state = Arc::clone(unsafe { &(*runtime).0 });

        let spawned = invoke_installed_on_thread(
            &state,
            root,
            ext_id,
            fn_name,
            request,
            payload,
            abort,
            move |call_id, meta_json, bytes| {
                let Some(cb) = on_host_call else {
                    return;
                };
                let c_meta = CString::new(meta_json)
                    .unwrap_or_else(|_| CString::new("{}").expect("static JSON"));
                let ptr = if bytes.is_empty() {
                    ptr::null()
                } else {
                    bytes.as_ptr()
                };
                // SAFETY: `cb` and `user_data` stay valid until `on_complete` finishes.
                unsafe { cb(ud.as_ptr(), call_id, c_meta.as_ptr(), ptr, bytes.len()) };
            },
            move |result| {
                let Some(cb) = on_complete else {
                    return;
                };
                match result {
                    Ok((output, meta_json)) => {
                        let c_meta = CString::new(meta_json)
                            .unwrap_or_else(|_| CString::new("{}").expect("static JSON"));
                        let ptr = if output.payload.is_empty() {
                            ptr::null()
                        } else {
                            output.payload.as_ptr()
                        };
                        // SAFETY: Borrowed pointers stay valid for the callback duration.
                        unsafe {
                            cb(
                                ud.as_ptr(),
                                true,
                                codec_to_u8(output.codec),
                                ptr,
                                output.payload.len(),
                                c_meta.as_ptr(),
                                ptr::null(),
                            );
                        }
                    }
                    Err(err) => invoke_error_completion(Some(cb), ud, &err),
                }
            },
        );
        match spawned {
            Ok(()) => true,
            Err(err) => {
                invoke_error_completion(on_complete, ud, &err);
                false
            }
        }
    }))
    .unwrap_or(false)
}
