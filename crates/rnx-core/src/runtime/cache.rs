//! Immutable compiled `wasmi::Module` cache and isolated per-invocation instantiation.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, PoisonError, RwLock};

use wasmi::{Engine, ExternType, Instance, Linker, Module, Store, ValType};

use crate::error::{ErrorCode, RnxError};
use crate::runtime::HOST_IMPORT_MODULE;

const WASM_HEADER_PREFIX: &[u8; 8] = b"\0asm\x01\0\0\0";

/// Cache key uniquely identifying an immutable compiled function module.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ModuleCacheKey {
    /// Owning extension identifier.
    pub extension_id: String,
    /// Declared function name within the extension.
    pub function_name: String,
    /// Lowercase hexadecimal SHA-256 digest of the `.wasm` bytes.
    pub sha256: String,
}

impl ModuleCacheKey {
    /// Creates a new module cache key.
    #[must_use]
    pub fn new(
        extension_id: impl Into<String>,
        function_name: impl Into<String>,
        sha256: impl Into<String>,
    ) -> Self {
        Self {
            extension_id: extension_id.into(),
            function_name: function_name.into(),
            sha256: sha256.into(),
        }
    }
}

/// Immutable compiled WebAssembly module validated against ABI v1 export and import rules.
#[derive(Debug)]
pub struct CompiledModule {
    module: Module,
    function_name: String,
    memory_min_pages: u64,
    memory_max_pages: Option<u64>,
    imported_host_functions: Vec<String>,
    has_abi_version_export: bool,
}

impl CompiledModule {
    /// Validates and compiles raw `.wasm` bytes into an immutable [`CompiledModule`].
    ///
    /// # Errors
    ///
    /// Returns:
    /// - [`ErrorCode::WasmInvalidModule`] if the header or bytecode is invalid or uses `memory64`.
    /// - [`ErrorCode::WasmCompilationFailed`] if translation into `wasmi` IR fails.
    /// - [`ErrorCode::WasmInstantiationFailed`] if required ABI v1 exports are missing/mistyped
    ///   or an import violates the `"rnx_host"` `(i32, i32) -> i64` contract.
    pub fn compile(
        engine: &Engine,
        function_name: impl Into<String>,
        wasm_bytes: &[u8],
    ) -> Result<Self, RnxError> {
        let function_name = function_name.into();
        if wasm_bytes.len() < WASM_HEADER_PREFIX.len()
            || !wasm_bytes.starts_with(WASM_HEADER_PREFIX)
        {
            return Err(RnxError::new(
                ErrorCode::WasmInvalidModule,
                format!("Function '{function_name}' does not have a valid WASM v1 header"),
            )
            .with_detail("function", function_name.as_str())
            .with_detail("reason", "invalid WebAssembly magic or version header"));
        }

        Module::validate(engine, wasm_bytes).map_err(|err| {
            RnxError::new(
                ErrorCode::WasmInvalidModule,
                format!("Function '{function_name}' failed WASM validation: {err}"),
            )
            .with_detail("function", function_name.as_str())
            .with_detail("reason", err.to_string())
        })?;

        let module = Module::new(engine, wasm_bytes).map_err(|err| {
            RnxError::new(
                ErrorCode::WasmCompilationFailed,
                format!("Function '{function_name}' failed compilation: {err}"),
            )
            .with_detail("function", function_name.as_str())
            .with_detail("reason", err.to_string())
        })?;

        let (memory_min_pages, memory_max_pages) = validate_memory_export(&module, &function_name)?;
        validate_func_export(
            &module,
            &function_name,
            "rnx_alloc",
            &[ValType::I32],
            &[ValType::I32],
            true,
        )?;
        validate_func_export(
            &module,
            &function_name,
            "rnx_dealloc",
            &[ValType::I32, ValType::I32],
            &[],
            true,
        )?;
        validate_func_export(
            &module,
            &function_name,
            "rnx_invoke",
            &[ValType::I32, ValType::I32],
            &[ValType::I64],
            true,
        )?;
        let has_abi_version_export = validate_func_export(
            &module,
            &function_name,
            "rnx_abi_version",
            &[],
            &[ValType::I32],
            false,
        )?;

        let imported_host_functions = validate_imports(&module, &function_name)?;

        Ok(Self {
            module,
            function_name,
            memory_min_pages,
            memory_max_pages,
            imported_host_functions,
            has_abi_version_export,
        })
    }

    /// Borrows the underlying immutable `wasmi::Module`.
    #[must_use]
    pub const fn module(&self) -> &Module {
        &self.module
    }

    /// Returns the declared function name.
    #[must_use]
    pub fn function_name(&self) -> &str {
        &self.function_name
    }

    /// Returns the declared initial linear-memory size in 64 KiB pages.
    #[must_use]
    pub const fn memory_min_pages(&self) -> u64 {
        self.memory_min_pages
    }

    /// Returns the declared maximum linear-memory size in 64 KiB pages, if specified.
    #[must_use]
    pub const fn memory_max_pages(&self) -> Option<u64> {
        self.memory_max_pages
    }

    /// Returns the deduplicated list of imported `"rnx_host"` function names.
    #[must_use]
    pub fn imported_host_functions(&self) -> &[String] {
        &self.imported_host_functions
    }

    /// Returns `true` when the module exports optional `rnx_abi_version() -> i32`.
    #[must_use]
    pub const fn has_abi_version_export(&self) -> bool {
        self.has_abi_version_export
    }
}

/// Thread-safe cache of immutable [`CompiledModule`] instances keyed by extension, function, and
/// SHA-256 digest.
pub struct ModuleCache {
    engine: Engine,
    modules: RwLock<HashMap<ModuleCacheKey, Arc<CompiledModule>>>,
}

impl ModuleCache {
    /// Creates an empty cache bound to `engine`.
    #[must_use]
    pub fn new(engine: Engine) -> Self {
        Self {
            engine,
            modules: RwLock::new(HashMap::new()),
        }
    }

    /// Borrows the shared `wasmi::Engine`.
    #[must_use]
    pub const fn engine(&self) -> &Engine {
        &self.engine
    }

    /// Returns a cached module if present, otherwise validates, compiles, and caches `wasm_bytes`.
    ///
    /// # Errors
    ///
    /// Returns any validation or compilation error produced by [`CompiledModule::compile`].
    pub fn get_or_compile(
        &self,
        key: ModuleCacheKey,
        wasm_bytes: &[u8],
    ) -> Result<Arc<CompiledModule>, RnxError> {
        if let Some(existing) = self.get(&key) {
            return Ok(existing);
        }

        let compiled = Arc::new(CompiledModule::compile(
            &self.engine,
            key.function_name.clone(),
            wasm_bytes,
        )?);

        let mut guard = self.modules.write().unwrap_or_else(PoisonError::into_inner);
        let entry = guard.entry(key).or_insert_with(|| Arc::clone(&compiled));
        Ok(Arc::clone(entry))
    }

    /// Looks up a previously compiled module by cache key.
    #[must_use]
    pub fn get(&self, key: &ModuleCacheKey) -> Option<Arc<CompiledModule>> {
        let guard = self.modules.read().unwrap_or_else(PoisonError::into_inner);
        guard.get(key).map(Arc::clone)
    }

    /// Evicts every cached module belonging to `extension_id`.
    pub fn invalidate_extension(&self, extension_id: &str) {
        let mut guard = self.modules.write().unwrap_or_else(PoisonError::into_inner);
        guard.retain(|key, _| key.extension_id != extension_id);
    }

    /// Removes all cached modules.
    pub fn clear(&self) {
        let mut guard = self.modules.write().unwrap_or_else(PoisonError::into_inner);
        guard.clear();
    }

    /// Returns the number of cached compiled modules.
    #[must_use]
    pub fn len(&self) -> usize {
        let guard = self.modules.read().unwrap_or_else(PoisonError::into_inner);
        guard.len()
    }

    /// Returns `true` when the cache contains no compiled modules.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Creates a brand-new isolated `Store` and `Instance` for a single function invocation.
///
/// # Errors
///
/// Returns [`ErrorCode::WasmInstantiationFailed`] if linking or start-function execution fails.
pub fn instantiate_isolated<T>(
    engine: &Engine,
    compiled: &CompiledModule,
    linker: &Linker<T>,
    state: T,
    initial_fuel: u64,
) -> Result<(Store<T>, Instance), RnxError> {
    let mut store = Store::new(engine, state);
    store.set_fuel(initial_fuel).map_err(|err| {
        RnxError::new(
            ErrorCode::InternalError,
            format!("Failed to initialize fuel on store: {err}"),
        )
        .with_detail("reason", err.to_string())
    })?;

    let instance = linker
        .instantiate_and_start(&mut store, compiled.module())
        .map_err(|err| {
            RnxError::new(
                ErrorCode::WasmInstantiationFailed,
                format!(
                    "Failed to instantiate function '{}': {err}",
                    compiled.function_name()
                ),
            )
            .with_detail("function", compiled.function_name())
            .with_detail("reason", err.to_string())
        })?;

    Ok((store, instance))
}

fn validate_memory_export(
    module: &Module,
    function_name: &str,
) -> Result<(u64, Option<u64>), RnxError> {
    match module.get_export("memory") {
        Some(ExternType::Memory(mem_ty)) => {
            if mem_ty.is_64() {
                return Err(RnxError::new(
                    ErrorCode::WasmInvalidModule,
                    format!("Function '{function_name}' uses unsupported 64-bit linear memory"),
                )
                .with_detail("function", function_name)
                .with_detail("reason", "memory64 is not supported"));
            }
            Ok((mem_ty.minimum(), mem_ty.maximum()))
        }
        Some(_) => Err(instantiation_error(
            function_name,
            "export 'memory' must be a linear memory",
        )),
        None => Err(instantiation_error(
            function_name,
            "missing required export 'memory'",
        )),
    }
}

fn validate_func_export(
    module: &Module,
    function_name: &str,
    export_name: &str,
    expected_params: &[ValType],
    expected_results: &[ValType],
    required: bool,
) -> Result<bool, RnxError> {
    match module.get_export(export_name) {
        Some(ExternType::Func(func_ty)) => {
            if func_ty.params() != expected_params || func_ty.results() != expected_results {
                return Err(instantiation_error(
                    function_name,
                    &format!("export '{export_name}' has an incompatible ABI v1 signature"),
                ));
            }
            Ok(true)
        }
        Some(_) => Err(instantiation_error(
            function_name,
            &format!("export '{export_name}' must be a function"),
        )),
        None if required => Err(instantiation_error(
            function_name,
            &format!("missing required export '{export_name}'"),
        )),
        None => Ok(false),
    }
}

fn validate_imports(module: &Module, function_name: &str) -> Result<Vec<String>, RnxError> {
    let mut seen = HashSet::new();
    let mut imports = Vec::new();
    for import in module.imports() {
        if import.module() != HOST_IMPORT_MODULE {
            return Err(instantiation_error(
                function_name,
                &format!(
                    "disallowed import module '{}' (only '{HOST_IMPORT_MODULE}' is permitted)",
                    import.module()
                ),
            ));
        }
        let ExternType::Func(func_ty) = import.ty() else {
            return Err(instantiation_error(
                function_name,
                &format!("host import '{}' must be a function", import.name()),
            ));
        };
        if func_ty.params() != [ValType::I32, ValType::I32] || func_ty.results() != [ValType::I64] {
            return Err(instantiation_error(
                function_name,
                &format!(
                    "host import '{}' must have signature (i32, i32) -> i64",
                    import.name()
                ),
            ));
        }
        if seen.insert(import.name().to_owned()) {
            imports.push(import.name().to_owned());
        }
    }
    Ok(imports)
}

fn instantiation_error(function_name: &str, reason: &str) -> RnxError {
    RnxError::new(
        ErrorCode::WasmInstantiationFailed,
        format!("ABI validation failed for function '{function_name}': {reason}"),
    )
    .with_detail("function", function_name)
    .with_detail("reason", reason)
}

#[cfg(test)]
mod tests {
    use rnx_test_utils::wasm::{minimal_echo_wasm, stateful_counter_wasm};

    use crate::runtime::create_engine;

    use super::*;

    #[test]
    fn caches_compiled_module_and_invalidates_by_extension() {
        let cache = ModuleCache::new(create_engine());
        let key = ModuleCacheKey::new("com.example.ext", "echo", "abc");
        let wasm = minimal_echo_wasm();

        let first = cache.get_or_compile(key.clone(), &wasm).expect("compile");
        let second = cache
            .get_or_compile(key.clone(), b"ignored-on-hit")
            .expect("cache hit");
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(cache.len(), 1);
        assert!(first.has_abi_version_export());
        assert_eq!(first.memory_min_pages(), 1);
        assert_eq!(first.memory_max_pages(), Some(16));

        cache.invalidate_extension("com.example.other");
        assert_eq!(cache.len(), 1);
        cache.invalidate_extension("com.example.ext");
        assert!(cache.is_empty());
    }

    #[test]
    fn rejects_missing_exports_and_disallowed_import_modules() {
        let engine = create_engine();
        let bad_header = CompiledModule::compile(&engine, "bad", b"not wasm").unwrap_err();
        assert_eq!(bad_header.code(), ErrorCode::WasmInvalidModule);

        let missing_invoke = rnx_test_utils::wasm::minimal_echo_wasm();
        assert!(CompiledModule::compile(&engine, "ok", &missing_invoke).is_ok());

        let missing_exports = wat::parse_str(r#"(module (memory (export "memory") 1 2))"#).unwrap();
        assert_eq!(
            CompiledModule::compile(&engine, "miss", &missing_exports)
                .unwrap_err()
                .code(),
            ErrorCode::WasmInstantiationFailed
        );

        let bad_import = wat::parse_str(
            r#"
            (module
              (import "env" "leak" (func (param i32 i32) (result i64)))
              (memory (export "memory") 1 2)
              (func (export "rnx_alloc") (param i32) (result i32) (i32.const 0))
              (func (export "rnx_dealloc") (param i32 i32))
              (func (export "rnx_invoke") (param i32 i32) (result i64) (i64.const 0))
            )
            "#,
        )
        .unwrap();
        assert_eq!(
            CompiledModule::compile(&engine, "bad_imp", &bad_import)
                .unwrap_err()
                .code(),
            ErrorCode::WasmInstantiationFailed
        );
    }

    #[test]
    fn isolated_stores_reset_global_and_linear_memory_between_calls() {
        let engine = create_engine();
        let compiled =
            CompiledModule::compile(&engine, "counter", &stateful_counter_wasm()).expect("compile");
        let linker = Linker::<()>::new(&engine);

        for _ in 0..3 {
            let (mut store, instance) =
                instantiate_isolated(&engine, &compiled, &linker, (), 100_000)
                    .expect("instantiate");
            let invoke = instance
                .get_typed_func::<(i32, i32), i64>(&store, "rnx_invoke")
                .expect("rnx_invoke");
            let packed = invoke
                .call(&mut store, (0, 0))
                .expect("invoke")
                .cast_unsigned();
            let ptr = (packed >> 32) as usize;
            let len = (packed & 0xFFFF_FFFF) as usize;
            assert_eq!(len, 16);
            let mem = instance.get_memory(&store, "memory").expect("memory");
            let data = mem.data(&store);
            let global_count = u32::from_le_bytes(data[ptr + 8..ptr + 12].try_into().unwrap());
            let mem_count = u32::from_le_bytes(data[ptr + 12..ptr + 16].try_into().unwrap());
            assert_eq!(global_count, 1);
            assert_eq!(mem_count, 1);
        }
    }
}
