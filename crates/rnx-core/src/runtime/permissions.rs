//! Two-layer host function permission engine and host function registry.
//!
//! 1. **Static linking**: Only host functions authorized by a module's effective permissions are
//!    resolved and linked into `"rnx_host"`.
//! 2. **Dynamic guard**: Every host call passes through [`PermissionChecker`] before dispatch.

use std::collections::BTreeMap;

use crate::error::{ErrorCode, RnxError};
use crate::manifest::Codec;
use crate::runtime::cache::CompiledModule;

/// Context passed to dynamic permission hooks (`onPermissionCheck`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionRequest {
    /// Calling extension identifier.
    pub extension_id: String,
    /// Calling WASM function name.
    pub function_name: String,
    /// Target host function name under `"rnx_host"`.
    pub host_function: String,
    /// Required permission identifier, if the host function requires one.
    pub permission: Option<String>,
}

/// Dynamic runtime permission hook invoked before dispatching any host function call.
pub trait PermissionChecker: Send + Sync {
    /// Returns `true` if the host call is allowed to execute.
    fn check(&self, request: &PermissionRequest) -> bool;
}

/// Default [`PermissionChecker`] that approves all statically authorized host calls.
#[derive(Debug, Default, Clone, Copy)]
pub struct AllowAllPermissions;

impl PermissionChecker for AllowAllPermissions {
    fn check(&self, _request: &PermissionRequest) -> bool {
        true
    }
}

/// Adapter wrapping a thread-safe closure as a [`PermissionChecker`].
pub struct FnPermissionChecker<F>(F);

impl<F> FnPermissionChecker<F>
where
    F: Fn(&PermissionRequest) -> bool + Send + Sync,
{
    /// Wraps `checker` closure into a [`PermissionChecker`].
    #[must_use]
    pub const fn new(checker: F) -> Self {
        Self(checker)
    }
}

impl<F> PermissionChecker for FnPermissionChecker<F>
where
    F: Fn(&PermissionRequest) -> bool + Send + Sync,
{
    fn check(&self, request: &PermissionRequest) -> bool {
        (self.0)(request)
    }
}

/// Metadata describing a registered host function importable under `"rnx_host"`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostFunctionSpec {
    /// Import field name under module `"rnx_host"`.
    pub name: String,
    /// Optional permission required to link and invoke this function.
    pub required_permission: Option<String>,
    /// Default codec advertised for callers.
    pub default_codec: Codec,
    /// Whether this host function may resolve asynchronously (used by Web fallback selection).
    pub is_async: bool,
}

impl HostFunctionSpec {
    /// Creates a new permissionless synchronous host function specification with `json` default
    /// codec.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            required_permission: None,
            default_codec: Codec::Json,
            is_async: false,
        }
    }

    /// Requires `permission` for both static linking and dynamic checks.
    #[must_use]
    pub fn with_permission(mut self, permission: impl Into<String>) -> Self {
        self.required_permission = Some(permission.into());
        self
    }

    /// Sets the default payload codec.
    #[must_use]
    pub const fn with_codec(mut self, codec: Codec) -> Self {
        self.default_codec = codec;
        self
    }

    /// Marks whether this host function resolves asynchronously.
    #[must_use]
    pub const fn async_call(mut self, is_async: bool) -> Self {
        self.is_async = is_async;
        self
    }
}

/// Registry of host functions exposed to authorized extension `.wasm` modules.
#[derive(Debug, Clone, Default)]
pub struct HostFunctionRegistry {
    specs: BTreeMap<String, HostFunctionSpec>,
}

impl HostFunctionRegistry {
    /// Creates an empty host function registry.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers or replaces a host function specification.
    pub fn register(&mut self, spec: HostFunctionSpec) -> &mut Self {
        self.specs.insert(spec.name.clone(), spec);
        self
    }

    /// Looks up a registered host function by exact name.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&HostFunctionSpec> {
        self.specs.get(name)
    }

    /// Returns `true` if a host function with `name` is registered.
    #[must_use]
    pub fn contains(&self, name: &str) -> bool {
        self.specs.contains_key(name)
    }

    /// Iterates over all registered host function specifications.
    pub fn iter(&self) -> impl Iterator<Item = &HostFunctionSpec> {
        self.specs.values()
    }

    /// Statically resolves and authorizes every `"rnx_host"` import declared by `module`.
    ///
    /// Only the returned specifications are linked into the ephemeral `wasmi::Linker`.
    ///
    /// # Errors
    ///
    /// Returns:
    /// - [`ErrorCode::WasmInstantiationFailed`] if an import is not registered.
    /// - [`ErrorCode::PermissionDenied`] if the module lacks a required permission.
    pub fn resolve_authorized_imports(
        &self,
        module: &CompiledModule,
        extension_id: &str,
        effective_permissions: &[String],
    ) -> Result<Vec<HostFunctionSpec>, RnxError> {
        let mut authorized = Vec::with_capacity(module.imported_host_functions().len());
        for import_name in module.imported_host_functions() {
            let Some(spec) = self.specs.get(import_name) else {
                return Err(RnxError::new(
                    ErrorCode::WasmInstantiationFailed,
                    format!(
                        "Function '{}' imports unknown host function '{import_name}'",
                        module.function_name()
                    ),
                )
                .with_detail("function", module.function_name())
                .with_detail("reason", format!("unknown host import '{import_name}'")));
            };

            if let Some(required) = &spec.required_permission
                && !effective_permissions.iter().any(|perm| perm == required)
            {
                return Err(RnxError::new(
                    ErrorCode::PermissionDenied,
                    format!(
                        "Extension '{extension_id}' function '{}' lacks permission '{required}' for host import '{import_name}'",
                        module.function_name()
                    ),
                )
                .with_detail("extensionId", extension_id)
                .with_detail("function", module.function_name())
                .with_detail("permission", required.as_str()));
            }

            authorized.push(spec.clone());
        }
        Ok(authorized)
    }
}

/// Evaluates the dynamic [`PermissionChecker`] hook before invoking a host function handler.
///
/// # Errors
///
/// Returns [`ErrorCode::PermissionDenied`] when `checker` denies the request.
pub fn check_dynamic_permission(
    checker: &dyn PermissionChecker,
    extension_id: &str,
    function_name: &str,
    spec: &HostFunctionSpec,
) -> Result<(), RnxError> {
    let request = PermissionRequest {
        extension_id: extension_id.to_owned(),
        function_name: function_name.to_owned(),
        host_function: spec.name.clone(),
        permission: spec.required_permission.clone(),
    };
    if checker.check(&request) {
        return Ok(());
    }
    let permission = spec
        .required_permission
        .as_deref()
        .unwrap_or(spec.name.as_str());
    Err(RnxError::new(
        ErrorCode::PermissionDenied,
        format!(
            "Dynamic permission check denied '{permission}' for '{extension_id}::{function_name}'"
        ),
    )
    .with_detail("extensionId", extension_id)
    .with_detail("function", function_name)
    .with_detail("permission", permission))
}

#[cfg(test)]
mod tests {
    use crate::runtime::create_engine;

    use super::*;

    fn module_importing(names: &[&str]) -> CompiledModule {
        let mut imports = String::new();
        for name in names {
            imports.push_str(&format!(
                r#"(import "rnx_host" "{name}" (func (param i32 i32) (result i64)))"#
            ));
        }
        let wat = format!(
            r#"
            (module
              {imports}
              (memory (export "memory") 1 2)
              (func (export "rnx_alloc") (param i32) (result i32) (i32.const 0))
              (func (export "rnx_dealloc") (param i32 i32))
              (func (export "rnx_invoke") (param i32 i32) (result i64) (i64.const 0))
            )
            "#
        );
        let wasm = wat::parse_str(wat).expect("valid wat");
        CompiledModule::compile(&create_engine(), "worker", &wasm).expect("compile")
    }

    #[test]
    fn enforces_static_permission_linking_and_empty_override() {
        let mut registry = HostFunctionRegistry::new();
        registry
            .register(HostFunctionSpec::new("log.info"))
            .register(HostFunctionSpec::new("storage.get").with_permission("storage.read"));

        let compiled = module_importing(&["log.info", "storage.get"]);
        let ok = registry
            .resolve_authorized_imports(&compiled, "com.example.a", &["storage.read".to_owned()])
            .expect("authorized");
        assert_eq!(ok.len(), 2);

        let err = registry
            .resolve_authorized_imports(&compiled, "com.example.a", &[])
            .unwrap_err();
        assert_eq!(err.code(), ErrorCode::PermissionDenied);
        assert_eq!(err.details()["permission"], "storage.read");

        let unknown = module_importing(&["missing.fn"]);
        assert_eq!(
            registry
                .resolve_authorized_imports(&unknown, "com.example.a", &[])
                .unwrap_err()
                .code(),
            ErrorCode::WasmInstantiationFailed
        );

        let pure_log = module_importing(&["log.info"]);
        assert!(
            registry
                .resolve_authorized_imports(&pure_log, "com.example.a", &[])
                .is_ok()
        );
    }

    #[test]
    fn enforces_dynamic_permission_checker() {
        let spec = HostFunctionSpec::new("net.fetch").with_permission("network.fetch");
        assert!(check_dynamic_permission(&AllowAllPermissions, "ext", "f", &spec).is_ok());

        let deny =
            FnPermissionChecker::new(|req| req.permission.as_deref() != Some("network.fetch"));
        let err = check_dynamic_permission(&deny, "ext", "f", &spec).unwrap_err();
        assert_eq!(err.code(), ErrorCode::PermissionDenied);
        assert_eq!(err.details()["permission"], "network.fetch");
    }
}
