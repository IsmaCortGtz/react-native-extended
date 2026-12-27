//! High-level builder for valid, deterministic extension `.zip` fixtures.

use serde::{Deserialize, Serialize};

use crate::signing::{TestKeyPair, sha256_hex};
use crate::zip_builder::{CompressionMethod, ZipEntrySpec, ZipFixtureBuilder};

/// Asset entry serialized into `manifest.json` fixtures.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestAssetFixture {
    /// Relative POSIX path inside the archive.
    pub path: String,
    /// Lowercase hexadecimal SHA-256 digest of the raw asset bytes.
    pub sha256: String,
    /// Exact uncompressed byte length.
    pub size: u64,
    /// Optional MIME type hint.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
}

/// Function entry serialized into `manifest.json` fixtures.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestFunctionFixture {
    /// Unique function name.
    pub name: String,
    /// Relative POSIX path ending in `.wasm`.
    pub path: String,
    /// Lowercase hexadecimal SHA-256 digest of the `.wasm` bytes.
    pub sha256: String,
    /// Exact uncompressed byte length.
    pub size: u64,
    /// Default payload codec (`"raw"`, `"msgpack"`, or `"json"`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub codec: Option<String>,
    /// Optional per-function permission list.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub permissions: Option<Vec<String>>,
    /// Whether the module invokes async host functions.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uses_async_host_calls: Option<bool>,
}

/// Manifest structure matching `docs/spec/manifest.schema.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestFixture {
    /// Schema version (always `1`).
    pub manifest_version: u32,
    /// Unique extension ID.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Strict SemVer 2.0.0 version.
    pub version: String,
    /// Author or organization name.
    pub author: String,
    /// SemVer requirement for `react-native-extended`.
    pub required_library_version: String,
    /// SemVer requirement for the host app.
    pub required_app_version: String,
    /// Optional icon asset path.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Top-level permissions declared by the extension.
    pub permissions: Vec<String>,
    /// Declared static assets.
    pub assets: Vec<ManifestAssetFixture>,
    /// Declared WASM functions.
    pub functions: Vec<ManifestFunctionFixture>,
}

/// Output produced by [`ExtensionFixtureBuilder::build`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuiltExtensionFixture {
    /// Complete deterministic `.zip` archive bytes.
    pub zip_bytes: Vec<u8>,
    /// Lowercase hexadecimal SHA-256 digest of `zip_bytes`.
    pub zip_sha256_hex: String,
    /// Exact serialized `manifest.json` bytes written inside the archive.
    pub manifest_bytes: Vec<u8>,
    /// Serialized `manifest.sig` bytes when signed.
    pub signature_bytes: Option<Vec<u8>>,
}

#[derive(Debug, Clone)]
struct AssetInput {
    path: String,
    bytes: Vec<u8>,
    mime_type: Option<String>,
}

#[derive(Debug, Clone)]
struct FunctionInput {
    name: String,
    path: String,
    bytes: Vec<u8>,
    codec: Option<String>,
    permissions: Option<Vec<String>>,
    uses_async_host_calls: Option<bool>,
}

/// Fluent builder producing reproducible extension `.zip` packages with valid manifests and
/// optional Ed25519 signatures.
#[derive(Debug, Clone)]
pub struct ExtensionFixtureBuilder {
    id: String,
    name: String,
    version: String,
    author: String,
    required_library_version: String,
    required_app_version: String,
    icon: Option<String>,
    permissions: Vec<String>,
    assets: Vec<AssetInput>,
    functions: Vec<FunctionInput>,
    extra_entries: Vec<ZipEntrySpec>,
    compression: CompressionMethod,
    signing_key: Option<TestKeyPair>,
}

impl ExtensionFixtureBuilder {
    /// Creates a new fixture builder with default metadata targeting library `>=0.1.0` and app `^1.0.0`.
    #[must_use]
    pub fn new(id: impl Into<String>, version: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: "Test Extension".to_owned(),
            version: version.into(),
            author: "rnx-test-utils".to_owned(),
            required_library_version: ">=0.1.0".to_owned(),
            required_app_version: "^1.0.0".to_owned(),
            icon: None,
            permissions: Vec::new(),
            assets: Vec::new(),
            functions: Vec::new(),
            extra_entries: Vec::new(),
            compression: CompressionMethod::Deflate,
            signing_key: None,
        }
    }

    /// Sets the manifest `name`.
    #[must_use]
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }

    /// Sets the manifest `author`.
    #[must_use]
    pub fn author(mut self, author: impl Into<String>) -> Self {
        self.author = author.into();
        self
    }

    /// Sets `requiredLibraryVersion`.
    #[must_use]
    pub fn required_library_version(mut self, req: impl Into<String>) -> Self {
        self.required_library_version = req.into();
        self
    }

    /// Sets `requiredAppVersion`.
    #[must_use]
    pub fn required_app_version(mut self, req: impl Into<String>) -> Self {
        self.required_app_version = req.into();
        self
    }

    /// Sets the manifest `icon` asset path.
    #[must_use]
    pub fn icon(mut self, path: impl Into<String>) -> Self {
        self.icon = Some(path.into());
        self
    }

    /// Sets top-level manifest `permissions`.
    #[must_use]
    pub fn permissions<I, S>(mut self, perms: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.permissions = perms.into_iter().map(Into::into).collect();
        self
    }

    /// Selects the ZIP compression method for manifest, signature, asset, and function entries.
    #[must_use]
    pub const fn compression(mut self, method: CompressionMethod) -> Self {
        self.compression = method;
        self
    }

    /// Adds a declared asset file and computes its exact size and SHA-256 digest.
    #[must_use]
    pub fn add_asset(
        mut self,
        path: impl Into<String>,
        bytes: impl Into<Vec<u8>>,
        mime_type: Option<&str>,
    ) -> Self {
        self.assets.push(AssetInput {
            path: path.into(),
            bytes: bytes.into(),
            mime_type: mime_type.map(ToOwned::to_owned),
        });
        self
    }

    /// Adds a declared `.wasm` function module and computes its exact size and SHA-256 digest.
    #[must_use]
    pub fn add_function(
        mut self,
        name: impl Into<String>,
        path: impl Into<String>,
        bytes: impl Into<Vec<u8>>,
        codec: Option<&str>,
    ) -> Self {
        self.functions.push(FunctionInput {
            name: name.into(),
            path: path.into(),
            bytes: bytes.into(),
            codec: codec.map(ToOwned::to_owned),
            permissions: None,
            uses_async_host_calls: None,
        });
        self
    }

    /// Adds a declared `.wasm` function module with explicit per-function permissions.
    #[must_use]
    pub fn add_function_with_permissions<I, S>(
        mut self,
        name: impl Into<String>,
        path: impl Into<String>,
        bytes: impl Into<Vec<u8>>,
        codec: Option<&str>,
        permissions: I,
    ) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.functions.push(FunctionInput {
            name: name.into(),
            path: path.into(),
            bytes: bytes.into(),
            codec: codec.map(ToOwned::to_owned),
            permissions: Some(permissions.into_iter().map(Into::into).collect()),
            uses_async_host_calls: None,
        });
        self
    }

    /// Appends an undeclared raw ZIP entry (useful for orphan-file or adversarial tests).
    #[must_use]
    pub fn add_extra_entry(mut self, entry: ZipEntrySpec) -> Self {
        self.extra_entries.push(entry);
        self
    }

    /// Signs the generated `manifest.json` bytes with `key_pair` and includes `manifest.sig`.
    #[must_use]
    pub fn sign(mut self, key_pair: &TestKeyPair) -> Self {
        self.signing_key = Some(key_pair.clone());
        self
    }

    /// Builds a pre-populated [`ZipFixtureBuilder`] together with serialized manifest and signature bytes.
    ///
    /// # Panics
    ///
    /// Panics if manifest serialization fails unexpectedly.
    #[must_use]
    pub fn build_zip_builder(&self) -> (ZipFixtureBuilder, Vec<u8>, Option<Vec<u8>>) {
        let assets = self
            .assets
            .iter()
            .map(|asset| ManifestAssetFixture {
                path: asset.path.clone(),
                sha256: sha256_hex(&asset.bytes),
                size: asset.bytes.len() as u64,
                mime_type: asset.mime_type.clone(),
            })
            .collect();

        let functions = self
            .functions
            .iter()
            .map(|func| ManifestFunctionFixture {
                name: func.name.clone(),
                path: func.path.clone(),
                sha256: sha256_hex(&func.bytes),
                size: func.bytes.len() as u64,
                codec: func.codec.clone(),
                permissions: func.permissions.clone(),
                uses_async_host_calls: func.uses_async_host_calls,
            })
            .collect();

        let manifest = ManifestFixture {
            manifest_version: 1,
            id: self.id.clone(),
            name: self.name.clone(),
            version: self.version.clone(),
            author: self.author.clone(),
            required_library_version: self.required_library_version.clone(),
            required_app_version: self.required_app_version.clone(),
            icon: self.icon.clone(),
            permissions: self.permissions.clone(),
            assets,
            functions,
        };

        let manifest_bytes =
            serde_json::to_vec_pretty(&manifest).expect("serializing ManifestFixture cannot fail");
        let signature_bytes = self
            .signing_key
            .as_ref()
            .map(|kp| kp.sign_manifest_bytes(&manifest_bytes));

        let mut zip = ZipFixtureBuilder::new();
        zip.add_entry(ZipEntrySpec::with_method(
            "manifest.json",
            manifest_bytes.clone(),
            self.compression,
        ));
        if let Some(sig) = &signature_bytes {
            zip.add_entry(ZipEntrySpec::with_method(
                "manifest.sig",
                sig.clone(),
                self.compression,
            ));
        }
        for asset in &self.assets {
            zip.add_entry(ZipEntrySpec::with_method(
                asset.path.clone(),
                asset.bytes.clone(),
                self.compression,
            ));
        }
        for func in &self.functions {
            zip.add_entry(ZipEntrySpec::with_method(
                func.path.clone(),
                func.bytes.clone(),
                self.compression,
            ));
        }
        for extra in &self.extra_entries {
            zip.add_entry(extra.clone());
        }

        (zip, manifest_bytes, signature_bytes)
    }

    /// Builds the complete deterministic `.zip` extension fixture.
    #[must_use]
    pub fn build(&self) -> BuiltExtensionFixture {
        let (zip, manifest_bytes, signature_bytes) = self.build_zip_builder();
        let zip_bytes = zip.build();
        let zip_sha256_hex = sha256_hex(&zip_bytes);
        BuiltExtensionFixture {
            zip_bytes,
            zip_sha256_hex,
            manifest_bytes,
            signature_bytes,
        }
    }
}
