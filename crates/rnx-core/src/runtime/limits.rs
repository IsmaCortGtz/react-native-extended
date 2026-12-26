//! Resource limits, fuel slicing, cross-platform deadlines, and `wasmi` error mapping.

#[cfg(not(target_arch = "wasm32"))]
use std::time::{Duration, Instant};

use wasmi::errors::LimiterError;
use wasmi::{Error as WasmiError, ResourceLimiter, Store, TrapCode};

use crate::callbacks::AbortHandle;
use crate::config::RuntimeLimits;
use crate::error::{ErrorCode, RnxError};
use crate::runtime::cache::CompiledModule;

/// Standard WebAssembly linear-memory page size (`64 KiB`).
pub const WASM_PAGE_SIZE: usize = 65_536;
/// Default fuel quantum executed before checking wall-clock deadline and abort flags.
pub const DEFAULT_FUEL_SLICE: u64 = 50_000;

/// Per-invocation `wasmi::ResourceLimiter` enforcing memory, table, instance, and count caps.
#[derive(Debug, Clone)]
pub struct RnxResourceLimiter {
    max_memory_bytes: usize,
    max_table_elements: usize,
    memory_limit_exceeded: bool,
    table_limit_exceeded: bool,
}

impl RnxResourceLimiter {
    /// Builds a resource limiter derived from [`RuntimeLimits`].
    #[must_use]
    pub fn from_runtime_limits(limits: &RuntimeLimits) -> Self {
        let max_memory_bytes = (limits.max_memory_pages as usize).saturating_mul(WASM_PAGE_SIZE);
        Self {
            max_memory_bytes,
            max_table_elements: limits.max_table_elements as usize,
            memory_limit_exceeded: false,
            table_limit_exceeded: false,
        }
    }

    /// Returns `true` if `memory.grow` attempted to exceed `maxMemoryPages`.
    #[must_use]
    pub const fn memory_limit_exceeded(&self) -> bool {
        self.memory_limit_exceeded
    }

    /// Returns `true` if `table.grow` attempted to exceed `maxTableElements`.
    #[must_use]
    pub const fn table_limit_exceeded(&self) -> bool {
        self.table_limit_exceeded
    }
}

impl ResourceLimiter for RnxResourceLimiter {
    fn memory_growing(
        &mut self,
        _current: usize,
        desired: usize,
        maximum: Option<usize>,
    ) -> Result<bool, LimiterError> {
        if desired > self.max_memory_bytes {
            self.memory_limit_exceeded = true;
            return Err(LimiterError::ResourceLimiterDeniedAllocation);
        }
        if maximum.is_some_and(|max| desired > max) {
            return Ok(false);
        }
        Ok(true)
    }

    fn table_growing(
        &mut self,
        _current: usize,
        desired: usize,
        maximum: Option<usize>,
    ) -> Result<bool, LimiterError> {
        if desired > self.max_table_elements {
            self.table_limit_exceeded = true;
            return Err(LimiterError::ResourceLimiterDeniedAllocation);
        }
        if maximum.is_some_and(|max| desired > max) {
            return Ok(false);
        }
        Ok(true)
    }

    fn instances(&self) -> usize {
        1
    }

    fn memories(&self) -> usize {
        1
    }

    fn tables(&self) -> usize {
        4
    }
}

/// Validates a compiled module's declared memory bounds against `limits`.
///
/// When `require_declared_max` is `true` (used on Web), modules omitting a memory `max` or
/// declaring a `max` above `limits.max_memory_pages` are rejected before instantiation.
///
/// # Errors
///
/// Returns [`ErrorCode::WasmMemoryLimitExceeded`] when memory limits are missing or exceeded.
pub fn validate_module_memory(
    compiled: &CompiledModule,
    limits: &RuntimeLimits,
    require_declared_max: bool,
) -> Result<(), RnxError> {
    let limit_pages = u64::from(limits.max_memory_pages);
    if compiled.memory_min_pages() > limit_pages {
        return Err(RnxError::new(
            ErrorCode::WasmMemoryLimitExceeded,
            format!(
                "Function '{}' initial memory ({} pages) exceeds limit ({limit_pages} pages)",
                compiled.function_name(),
                compiled.memory_min_pages()
            ),
        )
        .with_detail("function", compiled.function_name())
        .with_detail("limitPages", limit_pages)
        .with_detail("actualPages", compiled.memory_min_pages()));
    }

    if require_declared_max {
        match compiled.memory_max_pages() {
            None => {
                return Err(RnxError::new(
                    ErrorCode::WasmMemoryLimitExceeded,
                    format!(
                        "Function '{}' must declare a maximum linear memory size",
                        compiled.function_name()
                    ),
                )
                .with_detail("function", compiled.function_name())
                .with_detail("limitPages", limit_pages));
            }
            Some(max_pages) if max_pages > limit_pages => {
                return Err(RnxError::new(
                    ErrorCode::WasmMemoryLimitExceeded,
                    format!(
                        "Function '{}' maximum memory ({max_pages} pages) exceeds limit ({limit_pages} pages)",
                        compiled.function_name()
                    ),
                )
                .with_detail("function", compiled.function_name())
                .with_detail("limitPages", limit_pages)
                .with_detail("actualPages", max_pages));
            }
            Some(_) => {}
        }
    }

    Ok(())
}

/// Cross-platform execution deadline and cooperative cancellation checker.
///
/// Uses `std::time::Instant` on non-`wasm32` targets and avoids panicking wall-clock APIs on
/// `wasm32-unknown-unknown`.
pub struct ExecutionDeadline {
    timeout_ms: u64,
    abort: AbortHandle,
    #[cfg(not(target_arch = "wasm32"))]
    deadline: Instant,
    custom_expired: Option<Box<dyn Fn() -> bool + Send>>,
}

impl ExecutionDeadline {
    /// Creates a deadline expiring after `timeout_ms` (native) or on `abort`.
    #[must_use]
    pub fn new(timeout_ms: u64, abort: AbortHandle) -> Self {
        Self {
            timeout_ms,
            abort,
            #[cfg(not(target_arch = "wasm32"))]
            deadline: Instant::now() + Duration::from_millis(timeout_ms),
            custom_expired: None,
        }
    }

    /// Creates a deadline driven by a caller-supplied predicate (portable to `wasm32` and useful
    /// for deterministic timeout tests).
    #[must_use]
    pub fn with_custom_check(
        timeout_ms: u64,
        abort: AbortHandle,
        is_expired: impl Fn() -> bool + Send + 'static,
    ) -> Self {
        Self {
            timeout_ms,
            abort,
            #[cfg(not(target_arch = "wasm32"))]
            deadline: Instant::now() + Duration::from_millis(timeout_ms),
            custom_expired: Some(Box::new(is_expired)),
        }
    }

    /// Verifies neither cancellation nor timeout has triggered.
    ///
    /// # Errors
    ///
    /// Returns [`ErrorCode::OperationAborted`] if cancelled or [`ErrorCode::WasmTimeout`] if
    /// expired.
    pub fn check(&self, function_name: &str) -> Result<(), RnxError> {
        if self.abort.is_aborted() {
            return Err(RnxError::new(
                ErrorCode::OperationAborted,
                format!("WASM execution of '{function_name}' aborted"),
            )
            .with_detail("stage", "wasm-execution"));
        }

        let expired = self.custom_expired.as_ref().is_some_and(|pred| pred());
        #[cfg(not(target_arch = "wasm32"))]
        let expired = expired || Instant::now() >= self.deadline;

        if expired {
            return Err(RnxError::new(
                ErrorCode::WasmTimeout,
                format!(
                    "Function '{function_name}' exceeded timeout of {} ms",
                    self.timeout_ms
                ),
            )
            .with_detail("function", function_name)
            .with_detail("timeoutMs", self.timeout_ms));
        }

        Ok(())
    }
}

/// Tracks total fuel budget across resumable execution slices without leaking unused fuel.
#[derive(Debug, Clone)]
pub struct FuelBudget {
    total_limit: u64,
    remaining_reserve: u64,
    slice_size: u64,
    consumed_before_current: u64,
    current_slice_granted: u64,
}

impl FuelBudget {
    /// Creates a new fuel budget enforcing `total_limit` in slices of `slice_size`.
    #[must_use]
    pub fn new(total_limit: u64, slice_size: u64) -> Self {
        Self {
            total_limit,
            remaining_reserve: total_limit,
            slice_size: slice_size.max(1),
            consumed_before_current: 0,
            current_slice_granted: 0,
        }
    }

    /// Returns the total configured fuel limit.
    #[must_use]
    pub const fn total_limit(&self) -> u64 {
        self.total_limit
    }

    /// Reclaims unused fuel from `store` and grants the next slice (at least `min_required`).
    ///
    /// # Errors
    ///
    /// Returns [`ErrorCode::WasmOutOfFuel`] when remaining fuel cannot satisfy `min_required`.
    pub fn grant_slice<T>(
        &mut self,
        store: &mut Store<T>,
        min_required: u64,
        function_name: &str,
    ) -> Result<(), RnxError> {
        self.reclaim(store);
        let needed = min_required.max(1);
        if self.remaining_reserve < needed {
            return Err(RnxError::new(
                ErrorCode::WasmOutOfFuel,
                format!(
                    "Function '{function_name}' exhausted fuel limit of {}",
                    self.total_limit
                ),
            )
            .with_detail("function", function_name)
            .with_detail("fuelLimit", self.total_limit));
        }

        let grant = self.remaining_reserve.min(self.slice_size.max(needed));
        self.remaining_reserve -= grant;
        self.current_slice_granted = grant;
        store.set_fuel(grant).map_err(|err| {
            RnxError::new(
                ErrorCode::InternalError,
                format!("Failed to set fuel slice on store: {err}"),
            )
            .with_detail("reason", err.to_string())
        })
    }

    /// Returns the total fuel consumed so far across completed and active slices.
    #[must_use]
    pub fn consumed<T>(&self, store: &Store<T>) -> u64 {
        let leftover = if self.current_slice_granted > 0 {
            store.get_fuel().unwrap_or(0)
        } else {
            0
        };
        let active_spent = self.current_slice_granted.saturating_sub(leftover);
        self.consumed_before_current.saturating_add(active_spent)
    }

    fn reclaim<T>(&mut self, store: &Store<T>) {
        if self.current_slice_granted == 0 {
            return;
        }
        let leftover = store.get_fuel().unwrap_or(0);
        let spent = self.current_slice_granted.saturating_sub(leftover);
        self.consumed_before_current = self.consumed_before_current.saturating_add(spent);
        self.remaining_reserve = self.remaining_reserve.saturating_add(leftover);
        self.current_slice_granted = 0;
    }
}

/// Validates that an ABI payload byte length does not exceed `max_payload_bytes`.
///
/// # Errors
///
/// Returns [`ErrorCode::AbiPayloadTooLarge`] when `actual > max_payload_bytes`.
pub fn check_payload_size(actual: usize, max_payload_bytes: u64) -> Result<(), RnxError> {
    let actual_u64 = actual as u64;
    if actual_u64 > max_payload_bytes {
        return Err(RnxError::new(
            ErrorCode::AbiPayloadTooLarge,
            format!("Payload size {actual_u64} exceeds maxPayloadBytes ({max_payload_bytes})"),
        )
        .with_detail("limit", max_payload_bytes)
        .with_detail("actual", actual_u64));
    }
    Ok(())
}

/// Translates a `wasmi` execution error into a typed [`RnxError`].
#[must_use]
pub fn map_wasmi_error(
    err: WasmiError,
    function_name: &str,
    limiter: &RnxResourceLimiter,
    limits: &RuntimeLimits,
) -> RnxError {
    if limiter.memory_limit_exceeded() {
        return RnxError::new(
            ErrorCode::WasmMemoryLimitExceeded,
            format!(
                "Function '{function_name}' exceeded maxMemoryPages ({})",
                limits.max_memory_pages
            ),
        )
        .with_detail("function", function_name)
        .with_detail("limitPages", limits.max_memory_pages);
    }
    if limiter.table_limit_exceeded() {
        return RnxError::new(
            ErrorCode::WasmMemoryLimitExceeded,
            format!(
                "Function '{function_name}' exceeded maxTableElements ({})",
                limits.max_table_elements
            ),
        )
        .with_detail("function", function_name)
        .with_detail("limitPages", limits.max_memory_pages);
    }
    if let Some(TrapCode::OutOfFuel) = err.as_trap_code() {
        return RnxError::new(
            ErrorCode::WasmOutOfFuel,
            format!(
                "Function '{function_name}' exhausted fuel limit of {}",
                limits.fuel_limit
            ),
        )
        .with_detail("function", function_name)
        .with_detail("fuelLimit", limits.fuel_limit);
    }
    RnxError::new(
        ErrorCode::WasmTrap,
        format!("Function '{function_name}' trapped: {err}"),
    )
    .with_detail("function", function_name)
    .with_detail("reason", err.to_string())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use rnx_test_utils::wasm::{infinite_loop_wasm, oom_memory_grow_wasm};
    use wasmi::{Linker, TypedResumableCall};

    use crate::runtime::create_engine;

    use super::*;

    struct LimiterState {
        limiter: RnxResourceLimiter,
    }

    fn run_with_limits(
        wasm: &[u8],
        limits: &RuntimeLimits,
        deadline: ExecutionDeadline,
    ) -> Result<(), RnxError> {
        let engine = create_engine();
        let compiled = CompiledModule::compile(&engine, "test_fn", wasm)?;
        let mut store = Store::new(
            &engine,
            LimiterState {
                limiter: RnxResourceLimiter::from_runtime_limits(limits),
            },
        );
        store.limiter(|state| &mut state.limiter);

        let mut budget = FuelBudget::new(limits.fuel_limit, DEFAULT_FUEL_SLICE);
        budget.grant_slice(&mut store, 1, "test_fn")?;

        let linker = Linker::<LimiterState>::new(&engine);
        let instance = linker
            .instantiate_and_start(&mut store, compiled.module())
            .map_err(|err| map_wasmi_error(err, "test_fn", &store.data().limiter, limits))?;
        let invoke = instance
            .get_typed_func::<(i32, i32), i64>(&store, "rnx_invoke")
            .unwrap();

        let mut call = invoke
            .call_resumable(&mut store, (0, 0))
            .map_err(|err| map_wasmi_error(err, "test_fn", &store.data().limiter, limits))?;
        loop {
            match call {
                TypedResumableCall::Finished(_) => return Ok(()),
                TypedResumableCall::OutOfFuel(paused) => {
                    deadline.check("test_fn")?;
                    budget.grant_slice(&mut store, paused.required_fuel(), "test_fn")?;
                    call = paused.resume(&mut store).map_err(|err| {
                        map_wasmi_error(err, "test_fn", &store.data().limiter, limits)
                    })?;
                }
                TypedResumableCall::HostTrap(paused) => {
                    return Err(RnxError::new(
                        ErrorCode::WasmTrap,
                        format!("Unexpected host trap: {}", paused.host_error()),
                    ));
                }
            }
        }
    }

    #[test]
    fn terminates_infinite_loop_on_fuel_timeout_and_abort() {
        let loop_wasm = infinite_loop_wasm();

        let fuel_limits = RuntimeLimits {
            fuel_limit: 20_000,
            ..Default::default()
        };
        let err = run_with_limits(
            &loop_wasm,
            &fuel_limits,
            ExecutionDeadline::new(5_000, AbortHandle::new()),
        )
        .unwrap_err();
        assert_eq!(err.code(), ErrorCode::WasmOutOfFuel);

        let timeout_limits = RuntimeLimits {
            fuel_limit: u64::MAX / 2,
            timeout_ms: 20,
            ..Default::default()
        };
        let err = run_with_limits(
            &loop_wasm,
            &timeout_limits,
            ExecutionDeadline::new(20, AbortHandle::new()),
        )
        .unwrap_err();
        assert_eq!(err.code(), ErrorCode::WasmTimeout);

        let flag = Arc::new(AtomicBool::new(true));
        let flag_clone = Arc::clone(&flag);
        let err = run_with_limits(
            &loop_wasm,
            &timeout_limits,
            ExecutionDeadline::with_custom_check(5_000, AbortHandle::new(), move || {
                flag_clone.load(Ordering::Relaxed)
            }),
        )
        .unwrap_err();
        assert_eq!(err.code(), ErrorCode::WasmTimeout);

        let abort = AbortHandle::new();
        abort.abort();
        let err = run_with_limits(
            &loop_wasm,
            &timeout_limits,
            ExecutionDeadline::new(5_000, abort),
        )
        .unwrap_err();
        assert_eq!(err.code(), ErrorCode::OperationAborted);
    }

    #[test]
    fn enforces_memory_grow_declared_max_and_payload_limits() {
        let oom_wasm = oom_memory_grow_wasm();
        let limits = RuntimeLimits {
            max_memory_pages: 16,
            ..Default::default()
        };
        let err = run_with_limits(
            &oom_wasm,
            &limits,
            ExecutionDeadline::new(5_000, AbortHandle::new()),
        )
        .unwrap_err();
        assert_eq!(err.code(), ErrorCode::WasmMemoryLimitExceeded);

        let engine = create_engine();
        let compiled = CompiledModule::compile(&engine, "oom", &oom_wasm).unwrap();
        assert_eq!(
            validate_module_memory(&compiled, &limits, true)
                .unwrap_err()
                .code(),
            ErrorCode::WasmMemoryLimitExceeded
        );
        assert_eq!(
            check_payload_size(1025, 1024).unwrap_err().code(),
            ErrorCode::AbiPayloadTooLarge
        );
    }
}
