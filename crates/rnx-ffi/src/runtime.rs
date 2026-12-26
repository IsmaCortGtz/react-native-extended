//! Thread-safe `wasmi` runtime wrapper running invocations on dedicated Rust worker threads
//! with non-blocking bidirectional host-call resolution.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError, RwLock};
use std::thread;
use std::time::{Duration, Instant};

use rnx_core::callbacks::AbortHandle;
use rnx_core::error::{ErrorCode, RnxError};
use rnx_core::manifest::Codec;
use rnx_core::runtime::executor::{
    HostCallResult, InvocationOutput, InvocationRequest, InvocationStep, WasmRuntime,
};
use rnx_core::runtime::permissions::HostFunctionSpec;

use crate::types::{
    FfiHostCallMeta, FfiHostFunctionSpec, FfiInvocationRequest, FfiOutputMeta, parse_cache_key,
    parse_error_json,
};

const HOST_CALL_POLL_SLICE: Duration = Duration::from_millis(10);

struct PendingHostCall {
    result: Mutex<Option<HostCallResult>>,
    condvar: Condvar,
}

impl PendingHostCall {
    fn new() -> Self {
        Self {
            result: Mutex::new(None),
            condvar: Condvar::new(),
        }
    }

    fn complete(&self, res: HostCallResult) -> bool {
        let mut guard = self.result.lock().unwrap_or_else(PoisonError::into_inner);
        if guard.is_some() {
            return false;
        }
        *guard = Some(res);
        self.condvar.notify_one();
        true
    }

    fn wait_until(
        &self,
        abort: &AbortHandle,
        deadline: Instant,
        function_name: &str,
        timeout_ms: u64,
    ) -> Result<HostCallResult, RnxError> {
        let mut guard = self.result.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if let Some(res) = guard.take() {
                return Ok(res);
            }
            if abort.is_aborted() {
                return Err(RnxError::new(
                    ErrorCode::OperationAborted,
                    format!("Invocation of '{function_name}' aborted while awaiting host call"),
                )
                .with_detail("stage", "host-call-wait"));
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(RnxError::new(
                    ErrorCode::WasmTimeout,
                    format!("Function '{function_name}' exceeded timeout of {timeout_ms} ms"),
                )
                .with_detail("function", function_name)
                .with_detail("timeoutMs", timeout_ms));
            }
            let wait = deadline
                .saturating_duration_since(now)
                .min(HOST_CALL_POLL_SLICE);
            let (next_guard, _) = self
                .condvar
                .wait_timeout(guard, wait)
                .unwrap_or_else(PoisonError::into_inner);
            guard = next_guard;
        }
    }
}

/// Shared runtime state safely referenced by FFI handles and active worker threads.
pub struct RuntimeState {
    runtime: RwLock<WasmRuntime>,
    next_call_id: AtomicU64,
    pending_calls: Mutex<HashMap<u64, Arc<PendingHostCall>>>,
}

impl Default for RuntimeState {
    fn default() -> Self {
        Self::new()
    }
}

impl RuntimeState {
    /// Creates a new shared runtime state.
    #[must_use]
    pub fn new() -> Self {
        Self {
            runtime: RwLock::new(WasmRuntime::new()),
            next_call_id: AtomicU64::new(1),
            pending_calls: Mutex::new(HashMap::new()),
        }
    }

    /// Registers a host function specification from JSON.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorCode::ConfigInvalid`] if `spec_json` is malformed.
    pub fn register_host_function(&self, spec_json: &str) -> Result<(), RnxError> {
        let parsed: FfiHostFunctionSpec = serde_json::from_str(spec_json).map_err(|err| {
            RnxError::new(
                ErrorCode::ConfigInvalid,
                format!("Invalid host function spec JSON: {err}"),
            )
            .with_detail("field", "specJson")
            .with_detail("reason", err.to_string())
        })?;
        let mut spec = HostFunctionSpec::new(parsed.name)
            .with_codec(parsed.default_codec)
            .async_call(parsed.is_async);
        if let Some(perm) = parsed.required_permission {
            spec = spec.with_permission(perm);
        }
        let mut guard = self.runtime.write().unwrap_or_else(PoisonError::into_inner);
        guard.registry_mut().register(spec);
        Ok(())
    }

    /// Validates, compiles, and caches a `.wasm` module under `key_json`.
    ///
    /// # Errors
    ///
    /// Returns any key-parsing, validation, or compilation [`RnxError`].
    pub fn compile_module(&self, key_json: &str, wasm_bytes: &[u8]) -> Result<(), RnxError> {
        let key = parse_cache_key(key_json)?;
        let guard = self.runtime.read().unwrap_or_else(PoisonError::into_inner);
        guard.compile_and_cache(key, wasm_bytes).map(|_| ())
    }

    /// Evicts every cached compiled module belonging to `extension_id`.
    pub fn invalidate_extension(&self, extension_id: &str) {
        let guard = self.runtime.read().unwrap_or_else(PoisonError::into_inner);
        guard.cache().invalidate_extension(extension_id);
    }

    /// Returns `true` when `key` is already compiled in the runtime cache.
    #[must_use]
    pub fn has_cached_module(&self, key: &rnx_core::runtime::cache::ModuleCacheKey) -> bool {
        let guard = self.runtime.read().unwrap_or_else(PoisonError::into_inner);
        guard.cache().get(key).is_some()
    }

    /// Delivers a successful host-call payload to a suspended invocation.
    ///
    /// Returns `false` if `call_id` does not match an active pending call.
    #[must_use]
    pub fn resolve_host_call(&self, call_id: u64, codec: Codec, payload: Vec<u8>) -> bool {
        let pending = self
            .pending_calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&call_id);
        match pending {
            Some(entry) => entry.complete(HostCallResult::Ok { codec, payload }),
            None => false,
        }
    }

    /// Delivers a wire error JSON payload to a suspended invocation.
    ///
    /// Returns `false` if `call_id` does not match an active pending call.
    #[must_use]
    pub fn reject_host_call(&self, call_id: u64, error_json: &str) -> bool {
        let pending = self
            .pending_calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&call_id);
        match pending {
            Some(entry) => entry.complete(HostCallResult::Err(parse_error_json(error_json))),
            None => false,
        }
    }

    /// Spawns a dedicated Rust worker thread to execute a WASM function without blocking the
    /// caller thread.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorCode::InternalError`] if spawning the OS thread fails.
    #[allow(clippy::too_many_arguments)]
    pub fn invoke_bytes_on_thread<H, C>(
        self: &Arc<Self>,
        key_json: String,
        wasm_bytes: Option<Vec<u8>>,
        request_json: String,
        payload: Vec<u8>,
        abort: AbortHandle,
        on_host_call: H,
        on_complete: C,
    ) -> Result<(), RnxError>
    where
        H: Fn(u64, &str, &[u8]) + Send + 'static,
        C: FnOnce(Result<(InvocationOutput, String), RnxError>) + Send + 'static,
    {
        let state = Arc::clone(self);
        thread::Builder::new()
            .name("rnx-wasm-worker".to_owned())
            .spawn(move || {
                let result = run_invocation(
                    &state,
                    &key_json,
                    wasm_bytes.as_deref(),
                    &request_json,
                    payload,
                    &abort,
                    &on_host_call,
                );
                on_complete(result);
            })
            .map(|_| ())
            .map_err(|err| {
                RnxError::new(
                    ErrorCode::InternalError,
                    format!("Failed to spawn WASM worker thread: {err}"),
                )
                .with_detail("reason", err.to_string())
            })
    }
}

fn run_invocation<H>(
    state: &Arc<RuntimeState>,
    key_json: &str,
    wasm_bytes: Option<&[u8]>,
    request_json: &str,
    payload: Vec<u8>,
    abort: &AbortHandle,
    on_host_call: &H,
) -> Result<(InvocationOutput, String), RnxError>
where
    H: Fn(u64, &str, &[u8]),
{
    let key = parse_cache_key(key_json)?;
    let parsed: FfiInvocationRequest = serde_json::from_str(request_json).map_err(|err| {
        RnxError::new(
            ErrorCode::ConfigInvalid,
            format!("Invalid invocation request JSON: {err}"),
        )
        .with_detail("field", "requestJson")
        .with_detail("reason", err.to_string())
    })?;
    parsed.limits.validate()?;

    let timeout_ms = parsed.limits.timeout_ms;
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let extension_id = parsed.extension_id.clone();
    let function_name = key.function_name.clone();

    let (compiled, mut step) = {
        let guard = state.runtime.read().unwrap_or_else(PoisonError::into_inner);
        let compiled = match wasm_bytes {
            Some(bytes) if !bytes.is_empty() => guard.compile_and_cache(key.clone(), bytes)?,
            _ => guard.cache().get(&key).ok_or_else(|| {
                RnxError::new(
                    ErrorCode::FunctionNotFound,
                    format!(
                        "Compiled module '{}' not found for extension '{}'",
                        key.function_name, key.extension_id
                    ),
                )
                .with_detail("extensionId", key.extension_id.as_str())
                .with_detail("function", key.function_name.as_str())
            })?,
        };
        let req = InvocationRequest::new(parsed.extension_id, parsed.codec, payload)
            .with_permissions(parsed.effective_permissions)
            .with_limits(parsed.limits)
            .require_declared_max(parsed.require_declared_memory_max)
            .with_max_host_calls(parsed.max_host_calls)
            .with_abort(abort.clone());
        let step = guard.start_invocation(&compiled, req)?;
        (compiled, step)
    };
    let _ = compiled;

    loop {
        match step {
            InvocationStep::Finished(output) => {
                let meta = FfiOutputMeta {
                    codec: output.codec,
                    fuel_consumed: output.fuel_consumed,
                    host_calls: output.host_calls,
                };
                let meta_json = serde_json::to_string(&meta).map_err(|err| {
                    RnxError::new(
                        ErrorCode::InternalError,
                        format!("Failed to serialize invocation metadata: {err}"),
                    )
                    .with_detail("reason", err.to_string())
                })?;
                return Ok((output, meta_json));
            }
            InvocationStep::HostCall {
                request,
                continuation,
            } => {
                let call_id = state.next_call_id.fetch_add(1, Ordering::Relaxed);
                let pending = Arc::new(PendingHostCall::new());
                state
                    .pending_calls
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(call_id, Arc::clone(&pending));

                let meta = FfiHostCallMeta {
                    extension_id: extension_id.clone(),
                    function_name: function_name.clone(),
                    host_function: request.host_function,
                    codec: request.codec,
                    required_permission: request.required_permission,
                };
                let meta_json = serde_json::to_string(&meta).unwrap_or_else(|_| "{}".to_owned());
                on_host_call(call_id, &meta_json, &request.payload);

                let waited = pending.wait_until(abort, deadline, &function_name, timeout_ms);
                let response = match waited {
                    Ok(res) => res,
                    Err(err) => {
                        state
                            .pending_calls
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .remove(&call_id);
                        return Err(err);
                    }
                };
                step = continuation.resume(response)?;
            }
        }
    }
}
