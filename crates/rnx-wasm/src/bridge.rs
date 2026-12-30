//! Pure-Rust JSON/bytes bridge wrapping `rnx-core` for both host unit tests and `wasm-bindgen`.

use std::io::{Cursor, Read, Seek};
use std::mem;

use rnx_core::CRATE_VERSION;
use rnx_core::callbacks::{
    AbortHandle, EntryEvent, ProgressEvent, SuspiciousWarning, ValidationCallbacks,
};
use rnx_core::config::{
    Preset, RuntimeLimits, SignaturePolicy, ValidationLimits, ValidationOptions,
};
use rnx_core::error::{ErrorCode, RnxError};
use rnx_core::extract::MemorySink;
use rnx_core::manifest::{Codec, Manifest};
use rnx_core::runtime::cache::ModuleCacheKey;
use rnx_core::runtime::executor::{HostCallResult, InvocationRequest, InvocationStep, WasmRuntime};
use rnx_core::runtime::limits::validate_module_memory;
use rnx_core::runtime::permissions::HostFunctionSpec;
use rnx_core::signature::SignatureVerification;
use rnx_core::validator::validate_and_extract_with_callbacks;
use semver::Version;
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct JsValidationOptions {
    app_version: String,
    library_version: Option<String>,
    preset: Option<Preset>,
    limits: Option<ValidationLimits>,
    signature_policy: Option<SignaturePolicy>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct JsValidationSummary {
    manifest: Manifest,
    signature: SignatureVerification,
    total_uncompressed_bytes: u64,
    processed_entries: usize,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct JsModuleInfo {
    memory_min_pages: u64,
    memory_max_pages: Option<u64>,
    imported_host_functions: Vec<String>,
    has_abi_version_export: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct JsHostFunctionSpec {
    name: String,
    required_permission: Option<String>,
    #[serde(default)]
    default_codec: Codec,
    #[serde(default)]
    is_async: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct JsModuleCacheKey {
    extension_id: String,
    function_name: String,
    sha256: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct JsInvocationRequest {
    extension_id: String,
    #[serde(default)]
    effective_permissions: Vec<String>,
    codec: Codec,
    #[serde(default)]
    limits: RuntimeLimits,
    #[serde(default = "default_true")]
    require_declared_memory_max: bool,
    max_host_calls: Option<u32>,
}

const fn default_true() -> bool {
    true
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct JsOutputMeta {
    codec: Codec,
    fuel_consumed: u64,
    host_calls: u32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct JsHostCallMeta {
    host_function: String,
    codec: Codec,
    required_permission: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct JsErrorInput {
    code: Option<String>,
    message: String,
}

struct BridgeCallbacks<F> {
    on_event: F,
}

impl<F: FnMut(&str) -> bool> ValidationCallbacks for BridgeCallbacks<F> {
    fn on_manifest(
        &mut self,
        manifest: &Manifest,
        signature: &SignatureVerification,
        abort: &AbortHandle,
    ) {
        let payload = serde_json::json!({
            "type": "manifest",
            "manifest": manifest,
            "signature": signature,
        });
        if let Ok(json) = serde_json::to_string(&payload)
            && !(self.on_event)(&json)
        {
            abort.abort();
        }
    }

    fn on_entry(&mut self, entry: &EntryEvent, abort: &AbortHandle) {
        let payload = serde_json::json!({
            "type": "entry",
            "entry": entry,
        });
        if let Ok(json) = serde_json::to_string(&payload)
            && !(self.on_event)(&json)
        {
            abort.abort();
        }
    }

    fn on_progress(&mut self, progress: &ProgressEvent, abort: &AbortHandle) {
        let payload = serde_json::json!({
            "type": "progress",
            "progress": progress,
        });
        if let Ok(json) = serde_json::to_string(&payload)
            && !(self.on_event)(&json)
        {
            abort.abort();
        }
    }

    fn on_suspicious(&mut self, warning: &SuspiciousWarning, abort: &AbortHandle) {
        let payload = serde_json::json!({
            "type": "suspicious",
            "warning": warning,
        });
        if let Ok(json) = serde_json::to_string(&payload)
            && !(self.on_event)(&json)
        {
            abort.abort();
        }
    }
}

/// Tuple returned by [`validate_zip_bytes`]: `(summary_json, extracted_entries)`.
pub type ExtractedZip = (String, Vec<(String, Vec<u8>)>);

/// Validates a `.zip` package from any `Read + Seek` source (e.g., OPFS sync access handle)
/// without buffering the entire archive in memory.
///
/// Returning `false` from `on_event` triggers an immediate abort and cleans up extracted bytes.
///
/// # Errors
///
/// Returns the serialized wire JSON representation of [`RnxError`].
pub fn validate_zip_reader<R, F>(
    reader: R,
    options_json: &str,
    on_event: F,
) -> Result<ExtractedZip, String>
where
    R: Read + Seek,
    F: FnMut(&str) -> bool,
{
    let opts = parse_validation_options(options_json).map_err(|err| error_to_json(&err))?;
    let mut sink = MemorySink::new();
    let mut callbacks = BridgeCallbacks { on_event };
    let abort = AbortHandle::new();

    let validated =
        validate_and_extract_with_callbacks(reader, &mut sink, &opts, &mut callbacks, &abort)
            .map_err(|err| error_to_json(&err))?;

    let summary = JsValidationSummary {
        manifest: validated.manifest,
        signature: validated.signature,
        total_uncompressed_bytes: validated.total_uncompressed_bytes,
        processed_entries: validated.processed_entries,
    };
    let summary_json = serde_json::to_string(&summary).map_err(|err| {
        error_to_json(&RnxError::new(
            ErrorCode::InternalError,
            format!("Failed to serialize validation summary: {err}"),
        ))
    })?;
    let files = sink.into_entries().into_iter().collect();
    Ok((summary_json, files))
}

/// Validates a `.zip` package using `rnx-core` and returns `(summary_json, extracted_files)`.
///
/// Returning `false` from `on_event` triggers an immediate abort and cleans up extracted bytes.
///
/// # Errors
///
/// Returns the serialized wire JSON representation of [`RnxError`].
pub fn validate_zip_bytes<F>(
    zip_bytes: &[u8],
    options_json: &str,
    on_event: F,
) -> Result<ExtractedZip, String>
where
    F: FnMut(&str) -> bool,
{
    validate_zip_reader(Cursor::new(zip_bytes), options_json, on_event)
}

/// Validates a WebAssembly module against ABI v1 rules and memory limits.
///
/// # Errors
///
/// Returns the serialized wire JSON representation of [`RnxError`].
pub fn inspect_wasm_bytes(
    wasm_bytes: &[u8],
    function_name: &str,
    max_memory_pages: u32,
    require_declared_max: bool,
) -> Result<String, String> {
    let engine = rnx_core::runtime::create_engine();
    let compiled =
        rnx_core::runtime::cache::CompiledModule::compile(&engine, function_name, wasm_bytes)
            .map_err(|err| error_to_json(&err))?;

    let limits = RuntimeLimits {
        max_memory_pages,
        ..Default::default()
    };
    validate_module_memory(&compiled, &limits, require_declared_max)
        .map_err(|err| error_to_json(&err))?;

    let info = JsModuleInfo {
        memory_min_pages: compiled.memory_min_pages(),
        memory_max_pages: compiled.memory_max_pages(),
        imported_host_functions: compiled.imported_host_functions().to_vec(),
        has_abi_version_export: compiled.has_abi_version_export(),
    };
    serde_json::to_string(&info).map_err(|err| {
        error_to_json(&RnxError::new(
            ErrorCode::InternalError,
            format!("Failed to serialize module info: {err}"),
        ))
    })
}

/// Stateful resumable `wasmi` fallback wrapper exposed to JS/Web Workers.
pub struct FallbackRuntimeCore {
    runtime: WasmRuntime,
}

impl Default for FallbackRuntimeCore {
    fn default() -> Self {
        Self::new()
    }
}

impl FallbackRuntimeCore {
    /// Creates a new resumable `wasmi` runtime wrapper.
    #[must_use]
    pub fn new() -> Self {
        Self {
            runtime: WasmRuntime::new(),
        }
    }

    /// Registers a host function spec from JSON.
    ///
    /// # Errors
    ///
    /// Returns serialized [`RnxError`] wire JSON if parsing fails.
    pub fn register_host_function(&mut self, spec_json: &str) -> Result<(), String> {
        let parsed: JsHostFunctionSpec = serde_json::from_str(spec_json).map_err(|err| {
            error_to_json(&RnxError::new(
                ErrorCode::ConfigInvalid,
                format!("Invalid host function spec JSON: {err}"),
            ))
        })?;
        let mut spec = HostFunctionSpec::new(parsed.name)
            .with_codec(parsed.default_codec)
            .async_call(parsed.is_async);
        if let Some(perm) = parsed.required_permission {
            spec = spec.with_permission(perm);
        }
        self.runtime.registry_mut().register(spec);
        Ok(())
    }

    /// Compiles and caches a `.wasm` module under the JSON cache key.
    ///
    /// # Errors
    ///
    /// Returns serialized [`RnxError`] wire JSON if key parsing or compilation fails.
    pub fn compile_module(&self, key_json: &str, wasm_bytes: &[u8]) -> Result<(), String> {
        let key = parse_cache_key(key_json).map_err(|err| error_to_json(&err))?;
        self.runtime
            .compile_and_cache(key, wasm_bytes)
            .map(|_| ())
            .map_err(|err| error_to_json(&err))
    }

    /// Evicts every cached module belonging to `extension_id`.
    pub fn invalidate_extension(&self, extension_id: &str) {
        self.runtime.cache().invalidate_extension(extension_id);
    }

    /// Starts an isolated resumable invocation using a previously cached module.
    ///
    /// # Errors
    ///
    /// Returns serialized [`RnxError`] wire JSON on invalid input, missing module, or trap.
    pub fn start_invocation(
        &self,
        key_json: &str,
        request_json: &str,
        payload: Vec<u8>,
    ) -> Result<FallbackStepCore, String> {
        let key = parse_cache_key(key_json).map_err(|err| error_to_json(&err))?;
        let parsed: JsInvocationRequest = serde_json::from_str(request_json).map_err(|err| {
            error_to_json(&RnxError::new(
                ErrorCode::ConfigInvalid,
                format!("Invalid invocation request JSON: {err}"),
            ))
        })?;
        let compiled = self.runtime.cache().get(&key).ok_or_else(|| {
            error_to_json(&RnxError::new(
                ErrorCode::FunctionNotFound,
                format!(
                    "Cached module '{}' not found for extension '{}'",
                    key.function_name, key.extension_id
                ),
            ))
        })?;

        let req = InvocationRequest::new(parsed.extension_id, parsed.codec, payload)
            .with_permissions(parsed.effective_permissions)
            .with_limits(parsed.limits)
            .require_declared_max(parsed.require_declared_memory_max)
            .with_max_host_calls(parsed.max_host_calls);

        let step = self
            .runtime
            .start_invocation(&compiled, req)
            .map_err(|err| error_to_json(&err))?;
        Ok(FallbackStepCore { step: Some(step) })
    }
}

/// Handle representing either a finished invocation or a paused host-call continuation.
pub struct FallbackStepCore {
    step: Option<InvocationStep>,
}

impl FallbackStepCore {
    /// Returns `true` when the invocation finished with a `ResponseOk` envelope.
    #[must_use]
    pub fn is_finished(&self) -> bool {
        matches!(self.step, Some(InvocationStep::Finished(_)))
    }

    /// Returns JSON metadata `{ codec, fuelConsumed, hostCalls }` for a finished invocation.
    ///
    /// # Errors
    ///
    /// Returns serialized [`RnxError`] wire JSON if not finished.
    pub fn output_meta_json(&self) -> Result<String, String> {
        let Some(InvocationStep::Finished(output)) = &self.step else {
            return Err(error_to_json(&RnxError::new(
                ErrorCode::InternalError,
                "Invocation is not finished",
            )));
        };
        let meta = JsOutputMeta {
            codec: output.codec,
            fuel_consumed: output.fuel_consumed,
            host_calls: output.host_calls,
        };
        serde_json::to_string(&meta).map_err(|err| {
            error_to_json(&RnxError::new(
                ErrorCode::InternalError,
                format!("Failed to serialize output metadata: {err}"),
            ))
        })
    }

    /// Takes the output payload bytes from a finished invocation.
    ///
    /// # Errors
    ///
    /// Returns serialized [`RnxError`] wire JSON if not finished.
    pub fn take_output_payload(&mut self) -> Result<Vec<u8>, String> {
        let Some(InvocationStep::Finished(output)) = &mut self.step else {
            return Err(error_to_json(&RnxError::new(
                ErrorCode::InternalError,
                "Invocation is not finished",
            )));
        };
        Ok(mem::take(&mut output.payload))
    }

    /// Returns JSON metadata `{ hostFunction, codec, requiredPermission }` for a paused host call.
    ///
    /// # Errors
    ///
    /// Returns serialized [`RnxError`] wire JSON if not paused on a host call.
    pub fn host_call_meta_json(&self) -> Result<String, String> {
        let Some(InvocationStep::HostCall { request, .. }) = &self.step else {
            return Err(error_to_json(&RnxError::new(
                ErrorCode::InternalError,
                "Invocation is not paused on a host call",
            )));
        };
        let meta = JsHostCallMeta {
            host_function: request.host_function.clone(),
            codec: request.codec,
            required_permission: request.required_permission.clone(),
        };
        serde_json::to_string(&meta).map_err(|err| {
            error_to_json(&RnxError::new(
                ErrorCode::InternalError,
                format!("Failed to serialize host call metadata: {err}"),
            ))
        })
    }

    /// Takes the request payload bytes for a paused host call.
    ///
    /// # Errors
    ///
    /// Returns serialized [`RnxError`] wire JSON if not paused on a host call.
    pub fn take_host_call_payload(&mut self) -> Result<Vec<u8>, String> {
        let Some(InvocationStep::HostCall { request, .. }) = &mut self.step else {
            return Err(error_to_json(&RnxError::new(
                ErrorCode::InternalError,
                "Invocation is not paused on a host call",
            )));
        };
        Ok(mem::take(&mut request.payload))
    }

    /// Resumes a paused invocation with a successful host call payload.
    ///
    /// # Errors
    ///
    /// Returns serialized [`RnxError`] wire JSON if not paused or resumption fails.
    pub fn resume_ok(&mut self, codec_name: &str, payload: Vec<u8>) -> Result<(), String> {
        let codec = parse_codec(codec_name).map_err(|err| error_to_json(&err))?;
        self.resume_with(HostCallResult::Ok { codec, payload })
    }

    /// Resumes a paused invocation with a host call error JSON `{ code?, message }`.
    ///
    /// # Errors
    ///
    /// Returns serialized [`RnxError`] wire JSON if not paused or resumption fails.
    pub fn resume_error(&mut self, error_json: &str) -> Result<(), String> {
        let parsed: JsErrorInput =
            serde_json::from_str(error_json).unwrap_or_else(|_| JsErrorInput {
                code: None,
                message: error_json.to_owned(),
            });
        let code = match parsed.code.as_deref() {
            Some("PERMISSION_DENIED") => ErrorCode::PermissionDenied,
            _ => ErrorCode::HostFunctionError,
        };
        let err = RnxError::new(code, parsed.message);
        self.resume_with(HostCallResult::Err(err))
    }

    fn resume_with(&mut self, response: HostCallResult) -> Result<(), String> {
        let Some(InvocationStep::HostCall { continuation, .. }) = self.step.take() else {
            return Err(error_to_json(&RnxError::new(
                ErrorCode::InternalError,
                "Invocation is not paused on a host call",
            )));
        };
        let next = continuation
            .resume(response)
            .map_err(|err| error_to_json(&err))?;
        self.step = Some(next);
        Ok(())
    }
}

fn parse_validation_options(options_json: &str) -> Result<ValidationOptions, RnxError> {
    let parsed: JsValidationOptions = serde_json::from_str(options_json).map_err(|err| {
        RnxError::new(
            ErrorCode::ConfigInvalid,
            format!("Invalid validation options JSON: {err}"),
        )
        .with_detail("field", "options")
        .with_detail("reason", err.to_string())
    })?;

    let app_version = Version::parse(&parsed.app_version).map_err(|err| {
        RnxError::new(
            ErrorCode::ConfigInvalid,
            format!("Invalid appVersion '{}': {err}", parsed.app_version),
        )
        .with_detail("field", "appVersion")
        .with_detail("reason", err.to_string())
    })?;
    let lib_str = parsed.library_version.as_deref().unwrap_or(CRATE_VERSION);
    let library_version = Version::parse(lib_str).map_err(|err| {
        RnxError::new(
            ErrorCode::ConfigInvalid,
            format!("Invalid libraryVersion '{lib_str}': {err}"),
        )
        .with_detail("field", "libraryVersion")
        .with_detail("reason", err.to_string())
    })?;

    let limits = parsed
        .limits
        .unwrap_or_else(|| ValidationLimits::for_preset(parsed.preset.unwrap_or_default()));
    let signature_policy = parsed.signature_policy.unwrap_or_default();

    Ok(ValidationOptions::new(app_version)
        .with_library_version(library_version)
        .with_limits(limits)
        .with_signature_policy(signature_policy))
}

fn parse_cache_key(key_json: &str) -> Result<ModuleCacheKey, RnxError> {
    let parsed: JsModuleCacheKey = serde_json::from_str(key_json).map_err(|err| {
        RnxError::new(
            ErrorCode::ConfigInvalid,
            format!("Invalid module cache key JSON: {err}"),
        )
    })?;
    Ok(ModuleCacheKey::new(
        parsed.extension_id,
        parsed.function_name,
        parsed.sha256,
    ))
}

fn parse_codec(name: &str) -> Result<Codec, RnxError> {
    match name {
        "raw" => Ok(Codec::Raw),
        "msgpack" => Ok(Codec::Msgpack),
        "json" => Ok(Codec::Json),
        other => Err(
            RnxError::new(ErrorCode::AbiCodecError, format!("Unknown codec '{other}'"))
                .with_detail("codec", other),
        ),
    }
}

fn error_to_json(err: &RnxError) -> String {
    serde_json::to_string(err).unwrap_or_else(|_| {
        format!(
            r#"{{"code":"INTERNAL_ERROR","numericCode":1699,"category":"config","message":"{}"}}"#,
            err.message()
        )
    })
}

#[cfg(test)]
mod tests {
    use rnx_test_utils::extension_builder::ExtensionFixtureBuilder;
    use rnx_test_utils::wasm::{host_call_chain_wasm, minimal_echo_wasm};

    use super::*;

    #[test]
    fn validates_zip_supports_abort_and_inspects_modules() {
        let built = ExtensionFixtureBuilder::new("com.example.wasmbridge", "1.0.0")
            .add_asset("assets/a.txt", b"hello".to_vec(), Some("text/plain"))
            .add_function("echo", "wasm/echo.wasm", minimal_echo_wasm(), Some("json"))
            .build();

        let opts = r#"{"appVersion":"1.0.0","preset":"balanced"}"#;
        let mut events = Vec::new();
        let (summary_json, files) = validate_zip_bytes(&built.zip_bytes, opts, |ev| {
            events.push(ev.to_owned());
            true
        })
        .expect("valid zip");
        assert!(summary_json.contains("com.example.wasmbridge"));
        assert_eq!(files.len(), 3);
        assert!(!events.is_empty());

        let err_json = validate_zip_bytes(&built.zip_bytes, opts, |_| false).unwrap_err();
        let parsed: serde_json::Value = serde_json::from_str(&err_json).unwrap();
        assert_eq!(parsed["code"], "OPERATION_ABORTED");

        let info_json = inspect_wasm_bytes(&minimal_echo_wasm(), "echo", 64, true).unwrap();
        let info: serde_json::Value = serde_json::from_str(&info_json).unwrap();
        assert_eq!(info["memoryMaxPages"], 16);
    }

    #[test]
    fn runs_chained_host_calls_through_fallback_core() {
        let mut rt = FallbackRuntimeCore::new();
        rt.register_host_function(
            r#"{"name":"kv.get","requiredPermission":"kv.read","isAsync":true}"#,
        )
        .unwrap();
        rt.register_host_function(
            r#"{"name":"kv.transform","requiredPermission":"kv.write","isAsync":true}"#,
        )
        .unwrap();

        let key = r#"{"extensionId":"com.example.c","functionName":"chain","sha256":"abc"}"#;
        rt.compile_module(key, &host_call_chain_wasm()).unwrap();

        let req = r#"{"extensionId":"com.example.c","effectivePermissions":["kv.read","kv.write"],"codec":"raw"}"#;
        let mut step = rt.start_invocation(key, req, b"k1".to_vec()).unwrap();
        assert!(!step.is_finished());
        let meta1: serde_json::Value =
            serde_json::from_str(&step.host_call_meta_json().unwrap()).unwrap();
        assert_eq!(meta1["hostFunction"], "kv.get");
        assert_eq!(step.take_host_call_payload().unwrap(), b"k1");

        step.resume_ok("raw", b"v1".to_vec()).unwrap();
        assert!(!step.is_finished());
        let meta2: serde_json::Value =
            serde_json::from_str(&step.host_call_meta_json().unwrap()).unwrap();
        assert_eq!(meta2["hostFunction"], "kv.transform");
        assert_eq!(step.take_host_call_payload().unwrap(), b"v1");

        step.resume_ok("raw", b"V1!".to_vec()).unwrap();
        assert!(step.is_finished());
        assert_eq!(step.take_output_payload().unwrap(), b"V1!");
    }
}
