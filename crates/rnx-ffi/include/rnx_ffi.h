#ifndef RNX_FFI_H
#define RNX_FFI_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/** Envelope codec identifiers matching docs/spec/abi.md. */
#define RNX_CODEC_RAW 0
#define RNX_CODEC_MSGPACK 1
#define RNX_CODEC_JSON 2

/** Opaque handle owning a shared wasmi runtime and pending host-call table. */
typedef struct RnxRuntimeHandle RnxRuntimeHandle;

/** Opaque cooperative cancellation token shared across validation and WASM execution. */
typedef struct RnxAbortHandle RnxAbortHandle;

/** Heap-allocated byte buffer owned by Rust; release with rnx_buffer_free. */
typedef struct RnxByteBuffer {
  uint8_t* ptr;
  size_t len;
  size_t cap;
} RnxByteBuffer;

/** JSON result pair owned by Rust; release with rnx_json_result_free. */
typedef struct RnxJsonResult {
  bool ok;
  char* json;
} RnxJsonResult;

/** Binary result with optional wire error JSON; release with rnx_bytes_result_free. */
typedef struct RnxBytesResult {
  bool ok;
  RnxByteBuffer data;
  char* error_json;
} RnxBytesResult;

/**
 * Streaming validation event callback.
 * Borrowed pointer `event_json` is valid only for the duration of the callback.
 * Returning `false` triggers immediate cooperative abort and full staging cleanup.
 */
typedef bool (*RnxValidationEventCallback)(const char* event_json, void* user_data);

/**
 * Completion callback invoked for asynchronous JSON operations.
 * Borrowed pointer `json` is valid only for the duration of the callback.
 */
typedef void (*RnxJsonCompletionCallback)(void* user_data, bool ok, const char* json);

/**
 * Host function call callback invoked on the Rust WASM worker thread.
 * Borrowed pointers `meta_json` and `payload_ptr` are valid only for the duration
 * of the callback; copy them before returning if dispatching onto another thread.
 * Complete the call via rnx_runtime_resolve_host_call or rnx_runtime_reject_host_call.
 */
typedef void (*RnxHostCallCallback)(
    void* user_data,
    uint64_t call_id,
    const char* meta_json,
    const uint8_t* payload_ptr,
    size_t payload_len);

/**
 * Invocation completion callback invoked on the Rust WASM worker thread.
 * Borrowed pointers are valid only for the duration of the callback.
 */
typedef void (*RnxInvokeCompletionCallback)(
    void* user_data,
    bool ok,
    uint8_t codec,
    const uint8_t* payload_ptr,
    size_t payload_len,
    const char* meta_json,
    const char* error_json);

/** Returns a heap-allocated NUL-terminated version string; free with rnx_string_free. */
char* rnx_core_version(void);

/** Releases a string returned by this library. Safe to call with NULL. */
void rnx_string_free(char* ptr);

/** Releases a byte buffer returned by this library. Safe to call with empty buffers. */
void rnx_buffer_free(RnxByteBuffer buf);

/** Releases the string owned by an RnxJsonResult. Safe to call with NULL. */
void rnx_json_result_free(RnxJsonResult* res);

/** Releases the buffer and error string owned by an RnxBytesResult. Safe to call with NULL. */
void rnx_bytes_result_free(RnxBytesResult* res);

/** Allocates a new abort handle initialized to non-aborted. */
RnxAbortHandle* rnx_abort_new(void);

/** Sets the abort flag atomically. Safe to call from any thread; safe with NULL. */
void rnx_abort_trigger(const RnxAbortHandle* handle);

/** Returns true if the handle has been aborted. Returns false for NULL. */
bool rnx_abort_is_aborted(const RnxAbortHandle* handle);

/** Releases an abort handle allocated by rnx_abort_new. Safe to call with NULL. */
void rnx_abort_free(RnxAbortHandle* handle);

/** Allocates a new thread-safe runtime handle. */
RnxRuntimeHandle* rnx_runtime_new(void);

/** Releases the caller's reference to a runtime handle. Active worker threads finish safely. */
void rnx_runtime_free(RnxRuntimeHandle* handle);

/** Registers a host function spec from JSON. */
RnxJsonResult rnx_runtime_register_host_function(
    RnxRuntimeHandle* runtime,
    const char* spec_json);

/** Validates, compiles, and caches a .wasm module under key_json. */
RnxJsonResult rnx_runtime_compile_module(
    RnxRuntimeHandle* runtime,
    const char* key_json,
    const uint8_t* wasm_ptr,
    size_t wasm_len);

/** Evicts every cached compiled module belonging to extension_id. */
void rnx_runtime_invalidate_extension(RnxRuntimeHandle* runtime, const char* extension_id);

/**
 * Streams, validates, verifies SHA-256/Ed25519, and atomically extracts a .zip file
 * from a filesystem path or `file://` URI into `dest_dir` via `staging_root`.
 */
RnxJsonResult rnx_validate_and_extract_file(
    const char* zip_path,
    const char* staging_root,
    const char* dest_dir,
    const char* options_json,
    const RnxAbortHandle* abort_handle,
    RnxValidationEventCallback on_event,
    void* user_data);

/**
 * Runs rnx_validate_and_extract_file on a dedicated Rust worker thread.
 * Returns false only if required arguments are NULL or thread spawn fails.
 */
bool rnx_validate_and_extract_file_async(
    const char* zip_path,
    const char* staging_root,
    const char* dest_dir,
    const char* options_json,
    const RnxAbortHandle* abort_handle,
    RnxValidationEventCallback on_event,
    RnxJsonCompletionCallback on_complete,
    void* user_data);

/**
 * Runs in-memory .zip validation and extraction on a dedicated Rust worker thread.
 * Returns false only if required arguments are invalid or thread spawn fails.
 */
bool rnx_validate_and_extract_bytes_async(
    const uint8_t* zip_ptr,
    size_t zip_len,
    const char* staging_root,
    const char* dest_dir,
    const char* options_json,
    const RnxAbortHandle* abort_handle,
    RnxValidationEventCallback on_event,
    RnxJsonCompletionCallback on_complete,
    void* user_data);

/**
 * Promotes a previously staged directory strictly inside <sandbox_root>/staging into an
 * immutable extension slot and atomically updates registry.json. `runtime` and `source` may be NULL.
 */
RnxJsonResult rnx_storage_commit_staged(
    const char* sandbox_root,
    RnxRuntimeHandle* runtime,
    const char* staged_dir,
    const char* summary_json,
    const char* source);

/**
 * Deletes a staged directory strictly inside <sandbox_root>/staging. Idempotent when absent.
 */
RnxJsonResult rnx_storage_cleanup_staged(
    const char* sandbox_root,
    const char* staged_dir);

/**
 * Streams a file from disk and verifies its lowercase hex SHA-256 digest and optional
 * exact byte length (pass negative expected_size to skip size matching).
 */
RnxJsonResult rnx_verify_file_sha256(
    const char* file_path,
    const char* expected_sha256,
    int64_t expected_size);

/**
 * Executes a WASM function on a dedicated Rust worker thread using resumable `wasmi`.
 * Returns immediately without blocking the calling thread.
 * If wasm_ptr is non-NULL and wasm_len > 0, the module is compiled/cached on demand.
 */
bool rnx_runtime_invoke_bytes_async(
    RnxRuntimeHandle* runtime,
    const char* key_json,
    const uint8_t* wasm_ptr,
    size_t wasm_len,
    const char* request_json,
    const uint8_t* payload_ptr,
    size_t payload_len,
    const RnxAbortHandle* abort_handle,
    RnxHostCallCallback on_host_call,
    RnxInvokeCompletionCallback on_complete,
    void* user_data);

/**
 * Resumes a suspended host call identified by `call_id` with a successful payload.
 * Returns false if the call_id is unknown, expired, or arguments are invalid.
 */
bool rnx_runtime_resolve_host_call(
    RnxRuntimeHandle* runtime,
    uint64_t call_id,
    uint8_t codec,
    const uint8_t* payload_ptr,
    size_t payload_len);

/**
 * Resumes a suspended host call identified by `call_id` with a wire error JSON payload.
 * Returns false if the call_id is unknown or already completed.
 */
bool rnx_runtime_reject_host_call(
    RnxRuntimeHandle* runtime,
    uint64_t call_id,
    const char* error_json);

/**
 * Validates, extracts into an immutable sandbox slot, and atomically updates registry.json
 * on a dedicated Rust worker thread. `source` may be NULL.
 */
bool rnx_storage_install_from_file_async(
    const char* sandbox_root,
    const char* zip_path,
    const char* options_json,
    const char* source,
    const RnxAbortHandle* abort_handle,
    RnxValidationEventCallback on_event,
    RnxJsonCompletionCallback on_complete,
    void* user_data);

/** Lists all installed extension records in sandbox_root as a JSON array. */
RnxJsonResult rnx_storage_list(const char* sandbox_root);

/** Returns the installed record JSON for extension_id, or "null" if absent. */
RnxJsonResult rnx_storage_get(const char* sandbox_root, const char* extension_id);

/** Enables or disables an installed extension in sandbox_root. */
RnxJsonResult rnx_storage_set_enabled(
    const char* sandbox_root,
    const char* extension_id,
    bool enabled);

/** Verifies stored files according to verify_on_load ("wasm-only", "all", or "none"). */
RnxJsonResult rnx_storage_verify_extension(
    const char* sandbox_root,
    const char* extension_id,
    const char* verify_on_load);

/** Returns {"uri":"file://..."} for a declared asset path in an installed extension. */
RnxJsonResult rnx_storage_get_asset_uri(
    const char* sandbox_root,
    const char* extension_id,
    const char* rel_path,
    const char* verify_on_load);

/** Reads an asset (kind="asset") or module (kind="wasm") from sandbox storage. */
RnxBytesResult rnx_storage_read_file(
    const char* sandbox_root,
    const char* extension_id,
    const char* rel_path,
    const char* kind,
    const char* verify_on_load);

/** Removes an installed extension from sandbox storage and invalidates cached modules. */
RnxJsonResult rnx_storage_uninstall(
    const char* sandbox_root,
    RnxRuntimeHandle* runtime,
    const char* extension_id);

/**
 * Invokes an installed extension function on a dedicated Rust worker thread,
 * enforcing verifyOnLoad SHA-256 verification before serving cached modules.
 */
bool rnx_runtime_invoke_installed_async(
    RnxRuntimeHandle* runtime,
    const char* sandbox_root,
    const char* extension_id,
    const char* function_name,
    const char* request_json,
    const uint8_t* payload_ptr,
    size_t payload_len,
    const RnxAbortHandle* abort_handle,
    RnxHostCallCallback on_host_call,
    RnxInvokeCompletionCallback on_complete,
    void* user_data);

#ifdef __cplusplus
}
#endif

#endif /* RNX_FFI_H */
