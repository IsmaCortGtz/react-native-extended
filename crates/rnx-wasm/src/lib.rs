//! WebAssembly target exposing `rnx-core` validation and resumable `wasmi` fallback for Web.

pub mod bridge;

use js_sys::{Array, Function, Object, Reflect, Uint8Array};
use wasm_bindgen::prelude::*;

use crate::bridge::{FallbackRuntimeCore, FallbackStepCore};

/// Returns the underlying `rnx-core` crate version.
#[wasm_bindgen(js_name = coreVersion)]
#[must_use]
pub fn core_version() -> String {
    rnx_core::CRATE_VERSION.to_owned()
}

/// Validates a `.zip` extension archive with exact parity against native `rnx-core`.
///
/// Returns `{ summaryJson: string, files: Array<{ path: string, bytes: Uint8Array }> }`.
/// Throws a JSON string matching `docs/spec/errors.md` on failure or abort.
///
/// # Errors
///
/// Throws a wire-JSON [`rnx_core::error::RnxError`] string when validation fails or aborts.
#[wasm_bindgen(js_name = validateExtensionZip)]
pub fn validate_extension_zip(
    zip_bytes: &[u8],
    options_json: &str,
    on_event: Option<Function>,
) -> Result<JsValue, JsValue> {
    let (summary_json, files) = bridge::validate_zip_bytes(zip_bytes, options_json, |event_json| {
        let Some(callback) = &on_event else {
            return true;
        };
        callback
            .call1(&JsValue::NULL, &JsValue::from_str(event_json))
            .ok()
            .and_then(|val| val.as_bool())
            .unwrap_or(false)
    })
    .map_err(|err_json| JsValue::from_str(&err_json))?;

    let result = Object::new();
    Reflect::set(
        &result,
        &JsValue::from_str("summaryJson"),
        &JsValue::from_str(&summary_json),
    )?;

    let js_files = Array::new_with_length(files.len() as u32);
    for (idx, (path, bytes)) in files.into_iter().enumerate() {
        let entry = Object::new();
        Reflect::set(
            &entry,
            &JsValue::from_str("path"),
            &JsValue::from_str(&path),
        )?;
        let typed = Uint8Array::from(bytes.as_slice());
        Reflect::set(&entry, &JsValue::from_str("bytes"), &typed)?;
        js_files.set(idx as u32, entry.into());
    }
    Reflect::set(&result, &JsValue::from_str("files"), &js_files)?;
    Ok(result.into())
}

/// Validates and inspects a `.wasm` module against ABI v1 rules and memory page limits.
///
/// # Errors
///
/// Throws a wire-JSON [`rnx_core::error::RnxError`] string if validation fails.
#[wasm_bindgen(js_name = inspectWasmModule)]
pub fn inspect_wasm_module(
    wasm_bytes: &[u8],
    function_name: &str,
    max_memory_pages: u32,
    require_declared_max: bool,
) -> Result<String, JsValue> {
    bridge::inspect_wasm_bytes(
        wasm_bytes,
        function_name,
        max_memory_pages,
        require_declared_max,
    )
    .map_err(|err_json| JsValue::from_str(&err_json))
}

/// Resumable `wasmi` fallback runtime used inside Web Workers when JSPI is unavailable.
#[wasm_bindgen]
pub struct ResumableWasmRuntime {
    inner: FallbackRuntimeCore,
}

impl Default for ResumableWasmRuntime {
    fn default() -> Self {
        Self::new()
    }
}

#[wasm_bindgen]
impl ResumableWasmRuntime {
    /// Creates a new resumable fallback runtime instance.
    #[wasm_bindgen(constructor)]
    #[must_use]
    pub fn new() -> Self {
        Self {
            inner: FallbackRuntimeCore::new(),
        }
    }

    /// Registers a host function spec from JSON.
    ///
    /// # Errors
    ///
    /// Throws wire-JSON error string on malformed spec.
    #[wasm_bindgen(js_name = registerHostFunction)]
    pub fn register_host_function(&mut self, spec_json: &str) -> Result<(), JsValue> {
        self.inner
            .register_host_function(spec_json)
            .map_err(|err| JsValue::from_str(&err))
    }

    /// Compiles and caches a `.wasm` module.
    ///
    /// # Errors
    ///
    /// Throws wire-JSON error string on invalid module or key.
    #[wasm_bindgen(js_name = compileModule)]
    pub fn compile_module(&self, key_json: &str, wasm_bytes: &[u8]) -> Result<(), JsValue> {
        self.inner
            .compile_module(key_json, wasm_bytes)
            .map_err(|err| JsValue::from_str(&err))
    }

    /// Evicts cached modules belonging to `extension_id`.
    #[wasm_bindgen(js_name = invalidateExtension)]
    pub fn invalidate_extension(&self, extension_id: &str) {
        self.inner.invalidate_extension(extension_id);
    }

    /// Starts an isolated resumable invocation on a previously compiled module.
    ///
    /// # Errors
    ///
    /// Throws wire-JSON error string on failure.
    #[wasm_bindgen(js_name = startInvocation)]
    pub fn start_invocation(
        &self,
        key_json: &str,
        request_json: &str,
        payload: &[u8],
    ) -> Result<ResumableStepHandle, JsValue> {
        let step = self
            .inner
            .start_invocation(key_json, request_json, payload.to_vec())
            .map_err(|err| JsValue::from_str(&err))?;
        Ok(ResumableStepHandle { inner: step })
    }
}

/// Handle representing a finished or suspended resumable `wasmi` invocation.
#[wasm_bindgen]
pub struct ResumableStepHandle {
    inner: FallbackStepCore,
}

#[wasm_bindgen]
impl ResumableStepHandle {
    /// Returns `true` when execution finished with a `ResponseOk` envelope.
    #[wasm_bindgen(js_name = isFinished)]
    #[must_use]
    pub fn is_finished(&self) -> bool {
        self.inner.is_finished()
    }

    /// Returns JSON metadata `{ codec, fuelConsumed, hostCalls }` for a finished call.
    ///
    /// # Errors
    ///
    /// Throws wire-JSON error string if not finished.
    #[wasm_bindgen(js_name = outputMetaJson)]
    pub fn output_meta_json(&self) -> Result<String, JsValue> {
        self.inner
            .output_meta_json()
            .map_err(|err| JsValue::from_str(&err))
    }

    /// Takes the output payload bytes as a `Uint8Array`.
    ///
    /// # Errors
    ///
    /// Throws wire-JSON error string if not finished.
    #[wasm_bindgen(js_name = takeOutputPayload)]
    pub fn take_output_payload(&mut self) -> Result<Uint8Array, JsValue> {
        let bytes = self
            .inner
            .take_output_payload()
            .map_err(|err| JsValue::from_str(&err))?;
        Ok(Uint8Array::from(bytes.as_slice()))
    }

    /// Returns JSON metadata `{ hostFunction, codec, requiredPermission }` for a host call.
    ///
    /// # Errors
    ///
    /// Throws wire-JSON error string if not paused on a host call.
    #[wasm_bindgen(js_name = hostCallMetaJson)]
    pub fn host_call_meta_json(&self) -> Result<String, JsValue> {
        self.inner
            .host_call_meta_json()
            .map_err(|err| JsValue::from_str(&err))
    }

    /// Takes the host call request payload bytes as a `Uint8Array`.
    ///
    /// # Errors
    ///
    /// Throws wire-JSON error string if not paused on a host call.
    #[wasm_bindgen(js_name = takeHostCallPayload)]
    pub fn take_host_call_payload(&mut self) -> Result<Uint8Array, JsValue> {
        let bytes = self
            .inner
            .take_host_call_payload()
            .map_err(|err| JsValue::from_str(&err))?;
        Ok(Uint8Array::from(bytes.as_slice()))
    }

    /// Resumes execution after a successful host call.
    ///
    /// # Errors
    ///
    /// Throws wire-JSON error string if resumption fails.
    #[wasm_bindgen(js_name = resumeOk)]
    pub fn resume_ok(&mut self, codec: &str, payload: &[u8]) -> Result<(), JsValue> {
        self.inner
            .resume_ok(codec, payload.to_vec())
            .map_err(|err| JsValue::from_str(&err))
    }

    /// Resumes execution after a failed or denied host call.
    ///
    /// # Errors
    ///
    /// Throws wire-JSON error string if resumption fails.
    #[wasm_bindgen(js_name = resumeError)]
    pub fn resume_error(&mut self, error_json: &str) -> Result<(), JsValue> {
        self.inner
            .resume_error(error_json)
            .map_err(|err| JsValue::from_str(&err))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_core_version() {
        assert_eq!(core_version(), rnx_core::CRATE_VERSION);
    }
}
