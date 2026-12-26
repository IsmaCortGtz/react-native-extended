//! Resumable `wasmi` execution engine supporting non-blocking async host calls without
//! `SharedArrayBuffer` (`ADR-002`, `ADR-003`).

use std::fmt;
use std::sync::Arc;

use wasmi::errors::HostError;
use wasmi::{
    Caller, Error as WasmiError, Linker, Memory, Store, TypedFunc, TypedResumableCall, Val,
};

use crate::callbacks::AbortHandle;
use crate::config::RuntimeLimits;
use crate::error::{ErrorCode, RnxError};
use crate::manifest::Codec;
use crate::runtime::HOST_IMPORT_MODULE;
use crate::runtime::abi::{
    ENVELOPE_HEADER_LEN, EnvelopeKind, GuestWriteContext, call_typed_with_fuel, decode_guest_error,
    encode_error_payload, pack_ptr_len, parse_header, read_envelope_from_guest, unpack_ptr_len,
    verify_abi_version, write_envelope_to_guest,
};
use crate::runtime::cache::{CompiledModule, ModuleCache, ModuleCacheKey};
use crate::runtime::create_engine;
use crate::runtime::limits::{
    DEFAULT_FUEL_SLICE, ExecutionDeadline, FuelBudget, RnxResourceLimiter, check_payload_size,
    map_wasmi_error, validate_module_memory,
};
use crate::runtime::permissions::{
    AllowAllPermissions, HostFunctionRegistry, HostFunctionSpec, PermissionChecker,
    check_dynamic_permission,
};

const DEFAULT_MAX_HOST_CALLS: u32 = 64;

/// Host function call surfaced when a guest pauses via `wasmi` resumable execution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostCallRequest {
    /// Target host function name under `"rnx_host"`.
    pub host_function: String,
    /// Envelope codec chosen by the guest.
    pub codec: Codec,
    /// Raw payload bytes sent by the guest.
    pub payload: Vec<u8>,
    /// Required permission associated with this host function, if any.
    pub required_permission: Option<String>,
}

/// Result delivered back into a [`SuspendedInvocation`] after host execution completes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostCallResult {
    /// Successful response payload encoded using `codec`.
    Ok {
        /// Codec identifying `payload` format.
        codec: Codec,
        /// Raw response payload bytes.
        payload: Vec<u8>,
    },
    /// Host error encoded as a JSON `ResponseError` envelope.
    Err(RnxError),
}

/// Parameters describing a single isolated WASM function invocation.
#[derive(Debug, Clone)]
pub struct InvocationRequest {
    /// Calling extension identifier.
    pub extension_id: String,
    /// Effective permission slice computed from the manifest.
    pub effective_permissions: Vec<String>,
    /// Request envelope codec.
    pub codec: Codec,
    /// Raw request payload bytes.
    pub payload: Vec<u8>,
    /// Runtime resource limits and timeouts.
    pub limits: RuntimeLimits,
    /// When `true` (used on Web), rejects modules lacking an explicit memory `max`.
    pub require_declared_memory_max: bool,
    /// Optional cap on host function calls per invocation (defaults to `Some(64)`).
    pub max_host_calls: Option<u32>,
    /// Cooperative cancellation flag.
    pub abort: AbortHandle,
}

impl InvocationRequest {
    /// Creates an invocation request with balanced runtime defaults and no permissions.
    #[must_use]
    pub fn new(extension_id: impl Into<String>, codec: Codec, payload: impl Into<Vec<u8>>) -> Self {
        Self {
            extension_id: extension_id.into(),
            effective_permissions: Vec::new(),
            codec,
            payload: payload.into(),
            limits: RuntimeLimits::default(),
            require_declared_memory_max: false,
            max_host_calls: Some(DEFAULT_MAX_HOST_CALLS),
            abort: AbortHandle::new(),
        }
    }

    /// Sets the effective permissions granted to this module.
    #[must_use]
    pub fn with_permissions<I, S>(mut self, perms: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.effective_permissions = perms.into_iter().map(Into::into).collect();
        self
    }

    /// Overrides the runtime limits.
    #[must_use]
    pub const fn with_limits(mut self, limits: RuntimeLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Requires the module to declare an explicit maximum memory size when `true`.
    #[must_use]
    pub const fn require_declared_max(mut self, require: bool) -> Self {
        self.require_declared_memory_max = require;
        self
    }

    /// Sets the maximum number of host calls allowed in one invocation.
    #[must_use]
    pub const fn with_max_host_calls(mut self, cap: Option<u32>) -> Self {
        self.max_host_calls = cap;
        self
    }

    /// Attaches a cooperative [`AbortHandle`].
    #[must_use]
    pub fn with_abort(mut self, abort: AbortHandle) -> Self {
        self.abort = abort;
        self
    }
}

/// Successful completion result of an isolated function invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvocationOutput {
    /// Response envelope codec.
    pub codec: Codec,
    /// Raw response payload bytes.
    pub payload: Vec<u8>,
    /// Total fuel consumed across the invocation.
    pub fuel_consumed: u64,
    /// Number of host calls dispatched to host handlers.
    pub host_calls: u32,
}

/// Step returned by starting or resuming a WASM invocation.
#[derive(Debug)]
pub enum InvocationStep {
    /// Execution finished cleanly with a `ResponseOk` envelope.
    Finished(InvocationOutput),
    /// Execution paused waiting for the host to resolve `request` and call
    /// [`SuspendedInvocation::resume`].
    HostCall {
        /// Request payload sent by the guest.
        request: HostCallRequest,
        /// Resumable execution continuation owning the ephemeral `Store`.
        continuation: Box<SuspendedInvocation>,
    },
}

#[derive(Debug)]
struct HostCallSuspend {
    spec: HostFunctionSpec,
    codec: Codec,
    payload: Vec<u8>,
}

impl fmt::Display for HostCallSuspend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "suspended on host call '{}'", self.spec.name)
    }
}

impl HostError for HostCallSuspend {}

#[derive(Debug)]
struct HostBoundaryError(RnxError);

impl fmt::Display for HostBoundaryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl HostError for HostBoundaryError {}

struct StoreState {
    limiter: RnxResourceLimiter,
    memory: Option<Memory>,
    max_payload_bytes: u64,
}

/// Paused resumable `wasmi` invocation awaiting a [`HostCallResult`].
pub struct SuspendedInvocation {
    store: Store<StoreState>,
    memory: Memory,
    alloc_fn: TypedFunc<i32, i32>,
    dealloc_fn: TypedFunc<(i32, i32), ()>,
    paused: wasmi::TypedResumableCallHostTrap<i64>,
    fuel_budget: FuelBudget,
    deadline: ExecutionDeadline,
    limits: RuntimeLimits,
    fn_name: String,
    extension_id: String,
    req_ptr: u32,
    req_len: u32,
    host_calls: u32,
    max_host_calls: Option<u32>,
    permission_checker: Arc<dyn PermissionChecker>,
}

impl fmt::Debug for SuspendedInvocation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SuspendedInvocation")
            .field("extension_id", &self.extension_id)
            .field("function", &self.fn_name)
            .field("host_calls", &self.host_calls)
            .finish_non_exhaustive()
    }
}

impl SuspendedInvocation {
    /// Writes `response` into guest linear memory and resumes execution where it paused.
    ///
    /// # Errors
    ///
    /// Returns an [`RnxError`] if deadline/abort checks trigger, payload limits are exceeded,
    /// allocation fails, or the guest traps/errors.
    pub fn resume(mut self, response: HostCallResult) -> Result<InvocationStep, RnxError> {
        self.deadline.check(&self.fn_name)?;
        let packed = write_host_response(
            &mut self.store,
            &self.memory,
            &self.alloc_fn,
            GuestWriteContext {
                function_name: &self.fn_name,
                max_payload_bytes: self.limits.max_payload_bytes,
                fuel_budget: &mut self.fuel_budget,
                deadline: &self.deadline,
            },
            response,
        )?;
        self.fuel_budget
            .grant_slice(&mut self.store, 1, &self.fn_name)?;

        let next = self
            .paused
            .resume(&mut self.store, &[Val::I64(packed.cast_signed())])
            .map_err(|err| {
                map_runtime_error(err, &self.fn_name, &self.store.data().limiter, &self.limits)
            })?;

        let ctx = DriveContext {
            store: self.store,
            memory: self.memory,
            alloc_fn: self.alloc_fn,
            dealloc_fn: self.dealloc_fn,
            fuel_budget: self.fuel_budget,
            deadline: self.deadline,
            limits: self.limits,
            fn_name: self.fn_name,
            extension_id: self.extension_id,
            req_ptr: self.req_ptr,
            req_len: self.req_len,
            host_calls: self.host_calls,
            max_host_calls: self.max_host_calls,
            permission_checker: self.permission_checker,
        };
        drive_call(ctx, next)
    }
}

struct DriveContext {
    store: Store<StoreState>,
    memory: Memory,
    alloc_fn: TypedFunc<i32, i32>,
    dealloc_fn: TypedFunc<(i32, i32), ()>,
    fuel_budget: FuelBudget,
    deadline: ExecutionDeadline,
    limits: RuntimeLimits,
    fn_name: String,
    extension_id: String,
    req_ptr: u32,
    req_len: u32,
    host_calls: u32,
    max_host_calls: Option<u32>,
    permission_checker: Arc<dyn PermissionChecker>,
}

/// High-level `wasmi` runtime owning a module cache, host function registry, and dynamic
/// permission checker.
pub struct WasmRuntime {
    cache: ModuleCache,
    registry: HostFunctionRegistry,
    permission_checker: Arc<dyn PermissionChecker>,
}

impl Default for WasmRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl WasmRuntime {
    /// Creates a new runtime with a hardened `wasmi::Engine`, empty registry, and permissive
    /// dynamic permission checker.
    #[must_use]
    pub fn new() -> Self {
        Self {
            cache: ModuleCache::new(create_engine()),
            registry: HostFunctionRegistry::new(),
            permission_checker: Arc::new(AllowAllPermissions),
        }
    }

    /// Creates a new runtime pre-populated with `registry`.
    #[must_use]
    pub fn with_registry(registry: HostFunctionRegistry) -> Self {
        Self {
            cache: ModuleCache::new(create_engine()),
            registry,
            permission_checker: Arc::new(AllowAllPermissions),
        }
    }

    /// Installs a dynamic [`PermissionChecker`] hook (`onPermissionCheck`).
    pub fn set_permission_checker(&mut self, checker: Arc<dyn PermissionChecker>) {
        self.permission_checker = checker;
    }

    /// Borrows the immutable compiled module cache.
    #[must_use]
    pub const fn cache(&self) -> &ModuleCache {
        &self.cache
    }

    /// Borrows the host function registry.
    #[must_use]
    pub const fn registry(&self) -> &HostFunctionRegistry {
        &self.registry
    }

    /// Mutably borrows the host function registry.
    pub fn registry_mut(&mut self) -> &mut HostFunctionRegistry {
        &mut self.registry
    }

    /// Validates, compiles, and caches a `.wasm` function module.
    ///
    /// # Errors
    ///
    /// Returns any validation or compilation error from [`ModuleCache::get_or_compile`].
    pub fn compile_and_cache(
        &self,
        key: ModuleCacheKey,
        wasm_bytes: &[u8],
    ) -> Result<Arc<CompiledModule>, RnxError> {
        self.cache.get_or_compile(key, wasm_bytes)
    }

    /// Starts an isolated resumable invocation on a fresh `Store` and `Instance`.
    ///
    /// # Errors
    ///
    /// Returns an [`RnxError`] on invalid limits, unauthorized imports, memory caps, payload
    /// limits, ABI errors, fuel/timeout exhaustion, or guest traps.
    pub fn start_invocation(
        &self,
        compiled: &CompiledModule,
        request: InvocationRequest,
    ) -> Result<InvocationStep, RnxError> {
        request.limits.validate()?;
        validate_module_memory(
            compiled,
            &request.limits,
            request.require_declared_memory_max,
        )?;
        check_payload_size(request.payload.len(), request.limits.max_payload_bytes)?;

        let authorized_imports = self.registry.resolve_authorized_imports(
            compiled,
            &request.extension_id,
            &request.effective_permissions,
        )?;

        let engine = self.cache.engine();
        let mut store = Store::new(
            engine,
            StoreState {
                limiter: RnxResourceLimiter::from_runtime_limits(&request.limits),
                memory: None,
                max_payload_bytes: request.limits.max_payload_bytes,
            },
        );
        store.limiter(|state| &mut state.limiter);

        let mut linker = Linker::<StoreState>::new(engine);
        for spec in authorized_imports {
            let import_name = spec.name.clone();
            linker
                .func_wrap(
                    HOST_IMPORT_MODULE,
                    &import_name,
                    move |caller: Caller<'_, StoreState>,
                          req_ptr: i32,
                          req_len: i32|
                          -> Result<i64, WasmiError> {
                        let Some(memory) = caller.data().memory else {
                            return Err(WasmiError::host(HostBoundaryError(RnxError::new(
                                ErrorCode::WasmInstantiationFailed,
                                "Guest invoked host function before memory initialization",
                            ))));
                        };
                        let data = memory.data(&caller);
                        let ptr = req_ptr.cast_unsigned();
                        let len = req_len.cast_unsigned();
                        let end = ptr.checked_add(len).ok_or_else(|| {
                            WasmiError::host(HostBoundaryError(RnxError::new(
                                ErrorCode::AbiMalformedEnvelope,
                                "host call pointer + length overflowed u32",
                            )))
                        })?;
                        if (end as usize) > data.len() {
                            return Err(WasmiError::host(HostBoundaryError(RnxError::new(
                                ErrorCode::AbiMalformedEnvelope,
                                "host call envelope range out of bounds",
                            ))));
                        }
                        let slice = &data[ptr as usize..end as usize];
                        let (kind, codec, payload_len) =
                            parse_header(slice, slice.len(), caller.data().max_payload_bytes)
                                .map_err(|err| WasmiError::host(HostBoundaryError(err)))?;
                        if kind != EnvelopeKind::Request {
                            return Err(WasmiError::host(HostBoundaryError(RnxError::new(
                                ErrorCode::AbiMalformedEnvelope,
                                "host call envelope must have kind Request (0x00)",
                            ))));
                        }
                        let payload =
                            slice[ENVELOPE_HEADER_LEN..ENVELOPE_HEADER_LEN + payload_len].to_vec();
                        Err(WasmiError::host(HostCallSuspend {
                            spec: spec.clone(),
                            codec,
                            payload,
                        }))
                    },
                )
                .map_err(|err| {
                    RnxError::new(
                        ErrorCode::WasmInstantiationFailed,
                        format!("Failed to bind host import '{import_name}': {err}"),
                    )
                    .with_detail("function", compiled.function_name())
                    .with_detail("reason", err.to_string())
                })?;
        }

        let fn_name = compiled.function_name().to_owned();
        let deadline = ExecutionDeadline::new(request.limits.timeout_ms, request.abort);
        let mut fuel_budget = FuelBudget::new(request.limits.fuel_limit, DEFAULT_FUEL_SLICE);
        fuel_budget.grant_slice(&mut store, 1, &fn_name)?;

        let instance = linker
            .instantiate_and_start(&mut store, compiled.module())
            .map_err(|err| {
                map_runtime_error(err, &fn_name, &store.data().limiter, &request.limits)
            })?;

        let memory = instance.get_memory(&store, "memory").ok_or_else(|| {
            RnxError::new(
                ErrorCode::WasmInstantiationFailed,
                format!("Function '{fn_name}' is missing required export 'memory'"),
            )
            .with_detail("function", fn_name.as_str())
        })?;
        store.data_mut().memory = Some(memory);

        verify_abi_version(&mut store, &instance, &mut fuel_budget, &deadline, &fn_name)?;

        let alloc_fn = instance
            .get_typed_func::<i32, i32>(&store, "rnx_alloc")
            .map_err(|err| {
                RnxError::new(
                    ErrorCode::WasmInstantiationFailed,
                    format!("Missing rnx_alloc in '{fn_name}': {err}"),
                )
                .with_detail("function", fn_name.as_str())
            })?;
        let dealloc_fn = instance
            .get_typed_func::<(i32, i32), ()>(&store, "rnx_dealloc")
            .map_err(|err| {
                RnxError::new(
                    ErrorCode::WasmInstantiationFailed,
                    format!("Missing rnx_dealloc in '{fn_name}': {err}"),
                )
                .with_detail("function", fn_name.as_str())
            })?;
        let invoke_fn = instance
            .get_typed_func::<(i32, i32), i64>(&store, "rnx_invoke")
            .map_err(|err| {
                RnxError::new(
                    ErrorCode::WasmInstantiationFailed,
                    format!("Missing rnx_invoke in '{fn_name}': {err}"),
                )
                .with_detail("function", fn_name.as_str())
            })?;

        let (req_ptr, req_len) = write_envelope_to_guest(
            &mut store,
            &memory,
            &alloc_fn,
            GuestWriteContext {
                function_name: &fn_name,
                max_payload_bytes: request.limits.max_payload_bytes,
                fuel_budget: &mut fuel_budget,
                deadline: &deadline,
            },
            EnvelopeKind::Request,
            request.codec,
            &request.payload,
            |state| state.limiter.memory_limit_exceeded(),
        )?;

        fuel_budget.grant_slice(&mut store, 1, &fn_name)?;
        let initial = invoke_fn
            .call_resumable(&mut store, (req_ptr.cast_signed(), req_len.cast_signed()))
            .map_err(|err| {
                map_runtime_error(err, &fn_name, &store.data().limiter, &request.limits)
            })?;

        let ctx = DriveContext {
            store,
            memory,
            alloc_fn,
            dealloc_fn,
            fuel_budget,
            deadline,
            limits: request.limits,
            fn_name,
            extension_id: request.extension_id,
            req_ptr,
            req_len,
            host_calls: 0,
            max_host_calls: request.max_host_calls,
            permission_checker: Arc::clone(&self.permission_checker),
        };
        drive_call(ctx, initial)
    }

    /// Convenience helper driving a resumable invocation synchronously using `handler`.
    ///
    /// # Errors
    ///
    /// Returns any error returned by [`Self::start_invocation`] or [`SuspendedInvocation::resume`].
    pub fn invoke_sync<F>(
        &self,
        compiled: &CompiledModule,
        request: InvocationRequest,
        mut handler: F,
    ) -> Result<InvocationOutput, RnxError>
    where
        F: FnMut(&HostCallRequest) -> HostCallResult,
    {
        let mut step = self.start_invocation(compiled, request)?;
        loop {
            match step {
                InvocationStep::Finished(output) => return Ok(output),
                InvocationStep::HostCall {
                    request,
                    continuation,
                } => {
                    let result = handler(&request);
                    step = continuation.resume(result)?;
                }
            }
        }
    }
}

fn drive_call(
    mut ctx: DriveContext,
    mut call: wasmi::TypedResumableCall<i64>,
) -> Result<InvocationStep, RnxError> {
    loop {
        match call {
            TypedResumableCall::Finished(raw_packed) => {
                let packed = raw_packed.cast_unsigned();
                if packed == 0 {
                    return Err(RnxError::new(
                        ErrorCode::AbiMalformedEnvelope,
                        format!("Function '{}' returned null (0, 0) envelope", ctx.fn_name),
                    )
                    .with_detail("reason", "rnx_invoke returned packed 0"));
                }
                let (res_ptr, res_len) = unpack_ptr_len(packed);
                let envelope = read_envelope_from_guest(
                    &ctx.store,
                    &ctx.memory,
                    res_ptr,
                    res_len,
                    ctx.limits.max_payload_bytes,
                )?;
                let _ = call_typed_with_fuel(
                    &mut ctx.store,
                    &ctx.dealloc_fn,
                    (ctx.req_ptr.cast_signed(), ctx.req_len.cast_signed()),
                    &mut ctx.fuel_budget,
                    &ctx.deadline,
                    &ctx.fn_name,
                );
                let _ = call_typed_with_fuel(
                    &mut ctx.store,
                    &ctx.dealloc_fn,
                    (res_ptr.cast_signed(), res_len.cast_signed()),
                    &mut ctx.fuel_budget,
                    &ctx.deadline,
                    &ctx.fn_name,
                );
                match envelope.kind {
                    EnvelopeKind::ResponseOk => {
                        let fuel_consumed = ctx.fuel_budget.consumed(&ctx.store);
                        return Ok(InvocationStep::Finished(InvocationOutput {
                            codec: envelope.codec,
                            payload: envelope.payload,
                            fuel_consumed,
                            host_calls: ctx.host_calls,
                        }));
                    }
                    EnvelopeKind::ResponseError => {
                        return Err(decode_guest_error(&envelope, &ctx.fn_name));
                    }
                    EnvelopeKind::Request => {
                        return Err(RnxError::new(
                            ErrorCode::AbiMalformedEnvelope,
                            format!(
                                "Function '{}' returned Request kind instead of Response",
                                ctx.fn_name
                            ),
                        )
                        .with_detail("reason", "unexpected Request envelope kind"));
                    }
                }
            }
            TypedResumableCall::OutOfFuel(paused) => {
                ctx.deadline.check(&ctx.fn_name)?;
                ctx.fuel_budget.grant_slice(
                    &mut ctx.store,
                    paused.required_fuel(),
                    &ctx.fn_name,
                )?;
                call = paused.resume(&mut ctx.store).map_err(|err| {
                    map_runtime_error(err, &ctx.fn_name, &ctx.store.data().limiter, &ctx.limits)
                })?;
            }
            TypedResumableCall::HostTrap(paused) => {
                if let Some(boundary) = paused.host_error().downcast_ref::<HostBoundaryError>() {
                    return Err(boundary.0.clone());
                }
                let Some(suspend) = paused.host_error().downcast_ref::<HostCallSuspend>() else {
                    return Err(map_runtime_error_ref(
                        paused.host_error(),
                        &ctx.fn_name,
                        &ctx.store.data().limiter,
                        &ctx.limits,
                    ));
                };

                ctx.host_calls = ctx.host_calls.saturating_add(1);
                if let Some(cap) = ctx.max_host_calls
                    && ctx.host_calls > cap
                {
                    return Err(RnxError::new(
                        ErrorCode::WasmTrap,
                        format!(
                            "Function '{}' exceeded maxHostCalls limit ({cap})",
                            ctx.fn_name
                        ),
                    )
                    .with_detail("function", ctx.fn_name.as_str())
                    .with_detail("reason", format!("exceeded maxHostCalls ({cap})")));
                }

                let spec = suspend.spec.clone();
                let codec = suspend.codec;
                let payload = suspend.payload.clone();

                if let Err(denied) = check_dynamic_permission(
                    &*ctx.permission_checker,
                    &ctx.extension_id,
                    &ctx.fn_name,
                    &spec,
                ) {
                    let packed = write_host_response(
                        &mut ctx.store,
                        &ctx.memory,
                        &ctx.alloc_fn,
                        GuestWriteContext {
                            function_name: &ctx.fn_name,
                            max_payload_bytes: ctx.limits.max_payload_bytes,
                            fuel_budget: &mut ctx.fuel_budget,
                            deadline: &ctx.deadline,
                        },
                        HostCallResult::Err(denied),
                    )?;
                    ctx.fuel_budget
                        .grant_slice(&mut ctx.store, 1, &ctx.fn_name)?;
                    call = paused
                        .resume(&mut ctx.store, &[Val::I64(packed.cast_signed())])
                        .map_err(|err| {
                            map_runtime_error(
                                err,
                                &ctx.fn_name,
                                &ctx.store.data().limiter,
                                &ctx.limits,
                            )
                        })?;
                    continue;
                }

                let request = HostCallRequest {
                    host_function: spec.name,
                    codec,
                    payload,
                    required_permission: spec.required_permission,
                };
                return Ok(InvocationStep::HostCall {
                    request,
                    continuation: Box::new(SuspendedInvocation {
                        store: ctx.store,
                        memory: ctx.memory,
                        alloc_fn: ctx.alloc_fn,
                        dealloc_fn: ctx.dealloc_fn,
                        paused,
                        fuel_budget: ctx.fuel_budget,
                        deadline: ctx.deadline,
                        limits: ctx.limits,
                        fn_name: ctx.fn_name,
                        extension_id: ctx.extension_id,
                        req_ptr: ctx.req_ptr,
                        req_len: ctx.req_len,
                        host_calls: ctx.host_calls,
                        max_host_calls: ctx.max_host_calls,
                        permission_checker: ctx.permission_checker,
                    }),
                });
            }
        }
    }
}

fn write_host_response(
    store: &mut Store<StoreState>,
    memory: &Memory,
    alloc_fn: &TypedFunc<i32, i32>,
    ctx: GuestWriteContext<'_>,
    response: HostCallResult,
) -> Result<u64, RnxError> {
    let (kind, codec, payload) = match response {
        HostCallResult::Ok { codec, payload } => (EnvelopeKind::ResponseOk, codec, payload),
        HostCallResult::Err(err) => (
            EnvelopeKind::ResponseError,
            Codec::Json,
            encode_error_payload(&err),
        ),
    };
    let (ptr, len) = write_envelope_to_guest(
        store,
        memory,
        alloc_fn,
        ctx,
        kind,
        codec,
        &payload,
        |state| state.limiter.memory_limit_exceeded(),
    )?;
    Ok(pack_ptr_len(ptr, len))
}

fn map_runtime_error(
    err: WasmiError,
    fn_name: &str,
    limiter: &RnxResourceLimiter,
    limits: &RuntimeLimits,
) -> RnxError {
    if let Some(boundary) = err.downcast_ref::<HostBoundaryError>() {
        return boundary.0.clone();
    }
    map_wasmi_error(err, fn_name, limiter, limits)
}

fn map_runtime_error_ref(
    err: &WasmiError,
    fn_name: &str,
    limiter: &RnxResourceLimiter,
    limits: &RuntimeLimits,
) -> RnxError {
    if let Some(boundary) = err.downcast_ref::<HostBoundaryError>() {
        return boundary.0.clone();
    }
    if limiter.memory_limit_exceeded() || limiter.table_limit_exceeded() {
        return RnxError::new(
            ErrorCode::WasmMemoryLimitExceeded,
            format!("Function '{fn_name}' exceeded runtime memory/table limits"),
        )
        .with_detail("function", fn_name)
        .with_detail("limitPages", limits.max_memory_pages);
    }
    RnxError::new(
        ErrorCode::WasmTrap,
        format!("Function '{fn_name}' trapped: {err}"),
    )
    .with_detail("function", fn_name)
    .with_detail("reason", err.to_string())
}

#[cfg(test)]
mod tests {
    use rnx_test_utils::wasm::host_call_chain_wasm;

    use crate::runtime::permissions::FnPermissionChecker;

    use super::*;

    fn chain_runtime() -> WasmRuntime {
        let mut registry = HostFunctionRegistry::new();
        registry
            .register(
                HostFunctionSpec::new("kv.get")
                    .with_permission("kv.read")
                    .async_call(true),
            )
            .register(
                HostFunctionSpec::new("kv.transform")
                    .with_permission("kv.write")
                    .async_call(true),
            );
        WasmRuntime::with_registry(registry)
    }

    #[test]
    fn drives_chained_resumable_host_calls_step_by_step() {
        let runtime = chain_runtime();
        let compiled = runtime
            .compile_and_cache(
                ModuleCacheKey::new("com.example.chain", "chain", "h1"),
                &host_call_chain_wasm(),
            )
            .expect("compile chain");

        let step1 = runtime
            .start_invocation(
                &compiled,
                InvocationRequest::new("com.example.chain", Codec::Raw, b"my-key".to_vec())
                    .with_permissions(["kv.read", "kv.write"]),
            )
            .expect("start chain");
        let InvocationStep::HostCall {
            request: req1,
            continuation: cont1,
        } = step1
        else {
            panic!("expected first host call");
        };
        assert_eq!(req1.host_function, "kv.get");
        assert_eq!(req1.payload, b"my-key");

        let step2 = cont1
            .resume(HostCallResult::Ok {
                codec: Codec::Raw,
                payload: b"hello".to_vec(),
            })
            .expect("resume after kv.get");
        let InvocationStep::HostCall {
            request: req2,
            continuation: cont2,
        } = step2
        else {
            panic!("expected second host call");
        };
        assert_eq!(req2.host_function, "kv.transform");
        assert_eq!(req2.payload, b"hello");

        let step3 = cont2
            .resume(HostCallResult::Ok {
                codec: Codec::Raw,
                payload: b"HELLO!".to_vec(),
            })
            .expect("resume after kv.transform");
        let InvocationStep::Finished(out) = step3 else {
            panic!("expected Finished");
        };
        assert_eq!(out.payload, b"HELLO!");
        assert_eq!(out.host_calls, 2);
        assert!(out.fuel_consumed > 0);
    }

    #[test]
    fn dynamic_permission_checker_blocks_second_call_without_invoking_handler() {
        let mut runtime = chain_runtime();
        runtime.set_permission_checker(Arc::new(FnPermissionChecker::new(|req| {
            req.permission.as_deref() != Some("kv.write")
        })));
        let compiled = runtime
            .compile_and_cache(
                ModuleCacheKey::new("com.example.chain", "chain", "h2"),
                &host_call_chain_wasm(),
            )
            .expect("compile chain");

        let mut called = Vec::new();
        let err = runtime
            .invoke_sync(
                &compiled,
                InvocationRequest::new("com.example.chain", Codec::Raw, b"k".to_vec())
                    .with_permissions(["kv.read", "kv.write"]),
                |req| {
                    called.push(req.host_function.clone());
                    HostCallResult::Ok {
                        codec: Codec::Raw,
                        payload: b"v".to_vec(),
                    }
                },
            )
            .unwrap_err();
        assert_eq!(called, vec!["kv.get"]);
        assert_eq!(err.code(), ErrorCode::WasmGuestError);
        assert_eq!(err.details()["guestCode"], "PERMISSION_DENIED");
    }
}
