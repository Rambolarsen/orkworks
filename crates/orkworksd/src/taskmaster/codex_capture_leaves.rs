//! Dormant canonical `CatalogLeaf` v1 and `IntegrationLeaf` v1 codecs and
//! SHA-256 commitments for Stage 3 of Codex capture qualification (#2327).
//!
//! Matches `docs/validation/ordinary-review-configuration-leaf-components.mjs`
//! byte-for-byte, enforcing exact closed field ordering, scalar UTF-8 & control
//! character rules, canonical RFC 4648 padded base64, and the 128 / 512 / 640 KiB
//! capture byte ceilings.

#![allow(dead_code)] // Dormant Stage 3 module; no production HTTP/Start callers yet.

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub(crate) const CATALOG_DIGEST_DOMAIN: &[u8] = b"orkworks.ordinary-review.catalog-input.v1\n";
pub(crate) const INTEGRATION_DIGEST_DOMAIN: &[u8] =
    b"orkworks.ordinary-review.integration-input.v1\n";

pub(crate) const CATALOG_LEAF_MAX_BYTES: usize = 128 * 1024;
pub(crate) const INTEGRATION_LEAF_MAX_BYTES: usize = 512 * 1024;
pub(crate) const COMBINED_LEAVES_MAX_BYTES: usize = 640 * 1024;
pub(crate) const EMBEDDED_BUILTINS_MAX_BYTES: usize = 64 * 1024;
pub(crate) const RESOURCE_DECODED_MAX_BYTES: usize = 256 * 1024;
pub(crate) const MAX_PATH_BYTES: usize = 4096;
pub(crate) const MAX_MODEL_ID_BYTES: usize = 256;
pub(crate) const MAX_ARGV_COUNT: usize = 64;
pub(crate) const MAX_ARG_BYTES: usize = 1024;
pub(crate) const MAX_LIST_ITEMS: usize = 64;

pub(crate) const CATALOG_SCHEMA_VERSION: u64 = 1;
pub(crate) const CATALOG_KIND: &str = "ordinary_review_catalog";
pub(crate) const USER_DOCUMENT_STATE_ABSENT: &str = "absent";
pub(crate) const RESOLVER_POLICY_STOCK_V1: &str = "stock-registry-v2-default-user-v3-v1";

pub(crate) const INTEGRATION_SCHEMA_VERSION: u64 = 1;
pub(crate) const INTEGRATION_KIND: &str = "ordinary_review_integration";
pub(crate) const ADAPTER_POLICY_VERSION_V1: &str = "owned-integration-inputs-v1";

pub(crate) const RUNTIME_TERMINAL_ENV_V1: &str = "terminal-v1";
pub(crate) const RUNTIME_SESSION_REPORTING_V1: &str = "fresh-session-report-v1";
pub(crate) const RUNTIME_PROMPT_HOOK_DISABLED: &str = "disabled";
pub(crate) const RUNTIME_WORKTREE_INSTRUCTIONS_NONE: &str = "none";
pub(crate) const RUNTIME_INITIAL_INSTRUCTION_V1: &str = "exact-one-turn-v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LeafCodecError {
    SchemaVersion,
    Kind,
    InvalidUuidV4,
    InvalidCounter,
    InvalidHexDigest,
    InvalidPlatform,
    InvalidStockToolId,
    InvalidIdentifier,
    InvalidText,
    InvalidPath,
    InvalidBase64,
    ListBoundExceeded,
    NotSortedUnique,
    SelectedToolNotActive,
    InvalidAdapter,
    InventoryCoverageMismatch,
    RequiredResourceAbsent,
    InvalidRuntimePolicy,
    CatalogSizeExceeded,
    IntegrationSizeExceeded,
    CombinedSizeExceeded,
    CanonicalByteMismatch,
    MalformedJson,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum LeafPlatform {
    #[serde(rename = "macos_arm64")]
    MacosArm64,
    #[serde(rename = "linux_x64")]
    LinuxX64,
    #[serde(rename = "windows_x64")]
    WindowsX64,
}

impl LeafPlatform {
    pub(crate) fn current() -> Option<Self> {
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        {
            Some(Self::MacosArm64)
        }
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        {
            Some(Self::LinuxX64)
        }
        #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
        {
            Some(Self::WindowsX64)
        }
        #[cfg(not(any(
            all(target_os = "macos", target_arch = "aarch64"),
            all(target_os = "linux", target_arch = "x86_64"),
            all(target_os = "windows", target_arch = "x86_64")
        )))]
        {
            None
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LeafCommand {
    pub(crate) program: String,
    pub(crate) argv: Vec<String>,
    pub(crate) cwd: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct CatalogLeafV1 {
    pub(crate) schema_version: u64,
    pub(crate) kind: String,
    pub(crate) owner_instance_id: String,
    pub(crate) owner_revision: String,
    pub(crate) sidecar_build_id: String,
    pub(crate) platform: LeafPlatform,
    pub(crate) requested_tool_id: String,
    pub(crate) model_id: String,
    pub(crate) builtin_document_base64: String,
    pub(crate) user_document_state: String,
    pub(crate) resolver_policy: String,
    pub(crate) resolved_command: LeafCommand,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct LeafAdapter {
    pub(crate) binding: String,
    pub(crate) representative_tool_id: Option<String>,
    pub(crate) policy_version: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct LeafActiveSelection {
    pub(crate) revision: String,
    pub(crate) tool_ids: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LeafResourceRole {
    WorkspacePreference,
    NativeOwnedFragment,
    SourceAsset,
    InstalledAsset,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LeafPresence {
    Required,
    Observed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LeafResourceState {
    Absent,
    Regular,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LeafInventoryItem {
    pub(crate) id: String,
    pub(crate) role: LeafResourceRole,
    pub(crate) presence: LeafPresence,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct LeafResourceRecord {
    pub(crate) id: String,
    pub(crate) role: LeafResourceRole,
    pub(crate) path: String,
    pub(crate) state: LeafResourceState,
    pub(crate) bytes_base64: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct LeafRuntimePolicy {
    pub(crate) terminal_environment: String,
    pub(crate) session_reporting: String,
    pub(crate) prompt_hook: String,
    pub(crate) worktree_instructions: String,
    pub(crate) initial_instruction: String,
}

impl LeafRuntimePolicy {
    pub(crate) fn fixed_v1() -> Self {
        Self {
            terminal_environment: RUNTIME_TERMINAL_ENV_V1.into(),
            session_reporting: RUNTIME_SESSION_REPORTING_V1.into(),
            prompt_hook: RUNTIME_PROMPT_HOOK_DISABLED.into(),
            worktree_instructions: RUNTIME_WORKTREE_INSTRUCTIONS_NONE.into(),
            initial_instruction: RUNTIME_INITIAL_INSTRUCTION_V1.into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct IntegrationLeafV1 {
    pub(crate) schema_version: u64,
    pub(crate) kind: String,
    pub(crate) owner_instance_id: String,
    pub(crate) owner_revision: String,
    pub(crate) workspace_id: String,
    pub(crate) workspace_generation: String,
    pub(crate) catalog_digest: String,
    pub(crate) selected_tool_id: String,
    pub(crate) adapter: LeafAdapter,
    pub(crate) active_selection: LeafActiveSelection,
    pub(crate) inventory: Vec<LeafInventoryItem>,
    pub(crate) resources: Vec<LeafResourceRecord>,
    pub(crate) runtime_policy: LeafRuntimePolicy,
    pub(crate) final_command: LeafCommand,
}

/// Bounded SHA-256 commitments returned after transiently encoding, validating,
/// hashing, and dropping both leaves. Carries zero raw leaf or resource bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LeafCommitments {
    pub(crate) catalog_digest: String,
    pub(crate) integration_digest: String,
    pub(crate) catalog_bytes_len: usize,
    pub(crate) integration_bytes_len: usize,
}

pub(crate) fn encode_canonical_base64(bytes: &[u8], cap: usize) -> Result<String, LeafCodecError> {
    if bytes.len() > cap {
        return Err(LeafCodecError::InvalidBase64);
    }
    Ok(BASE64_STANDARD.encode(bytes))
}

pub(crate) fn validate_opaque_id(value: &str) -> Result<(), LeafCodecError> {
    let bytes = value.as_bytes();
    if bytes.is_empty() || bytes.len() > 128 {
        return Err(LeafCodecError::InvalidIdentifier);
    }
    if !bytes
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-')
    {
        return Err(LeafCodecError::InvalidIdentifier);
    }
    Ok(())
}

pub(crate) fn validate_stock_tool_id(value: &str) -> Result<(), LeafCodecError> {
    validate_opaque_id(value).map_err(|_| LeafCodecError::InvalidStockToolId)?;
    if matches!(value, "generic-shell" | "gh-copilot" | "gemini") {
        return Err(LeafCodecError::InvalidStockToolId);
    }
    Ok(())
}

pub(crate) fn validate_uuid_v4(value: &str) -> Result<(), LeafCodecError> {
    let bytes = value.as_bytes();
    if bytes.len() != 36 {
        return Err(LeafCodecError::InvalidUuidV4);
    }
    for (idx, &b) in bytes.iter().enumerate() {
        match idx {
            8 | 13 | 18 | 23 => {
                if b != b'-' {
                    return Err(LeafCodecError::InvalidUuidV4);
                }
            }
            14 => {
                if b != b'4' {
                    return Err(LeafCodecError::InvalidUuidV4);
                }
            }
            19 => {
                if !matches!(b, b'8' | b'9' | b'a' | b'b') {
                    return Err(LeafCodecError::InvalidUuidV4);
                }
            }
            _ => {
                if !matches!(b, b'0'..=b'9' | b'a'..=b'f') {
                    return Err(LeafCodecError::InvalidUuidV4);
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn validate_hex64(value: &str) -> Result<(), LeafCodecError> {
    let bytes = value.as_bytes();
    if bytes.len() != 64 || !bytes.iter().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err(LeafCodecError::InvalidHexDigest);
    }
    Ok(())
}

fn validate_counter(
    value: &str,
    allow_zero: bool,
    owner_strict: bool,
) -> Result<(), LeafCodecError> {
    let bytes = value.as_bytes();
    if bytes.is_empty() || bytes.len() > 20 {
        return Err(LeafCodecError::InvalidCounter);
    }
    if bytes.len() > 1 && bytes[0] == b'0' {
        return Err(LeafCodecError::InvalidCounter);
    }
    if !bytes.iter().all(|b| b.is_ascii_digit()) {
        return Err(LeafCodecError::InvalidCounter);
    }
    let parsed: u64 = value.parse().map_err(|_| LeafCodecError::InvalidCounter)?;
    if !allow_zero && parsed == 0 {
        return Err(LeafCodecError::InvalidCounter);
    }
    if owner_strict && parsed == u64::MAX {
        return Err(LeafCodecError::InvalidCounter);
    }
    Ok(())
}

pub(crate) fn validate_text(
    value: &str,
    max_bytes: usize,
    allow_empty: bool,
    reject_all_c0: bool,
) -> Result<(), LeafCodecError> {
    if (!allow_empty && value.is_empty()) || value.len() > max_bytes {
        return Err(LeafCodecError::InvalidText);
    }
    for b in value.bytes() {
        let disallowed = if reject_all_c0 {
            b <= 0x1F || b == 0x7F
        } else {
            matches!(b, 0x00..=0x08 | 0x0B | 0x0C | 0x0E..=0x1F | 0x7F)
        };
        if disallowed {
            return Err(LeafCodecError::InvalidText);
        }
    }
    Ok(())
}

pub(crate) fn validate_absolute_path(
    value: &str,
    platform: LeafPlatform,
) -> Result<(), LeafCodecError> {
    validate_text(value, MAX_PATH_BYTES, false, true).map_err(|_| LeafCodecError::InvalidPath)?;
    let ok = match platform {
        LeafPlatform::MacosArm64 | LeafPlatform::LinuxX64 => value.starts_with('/'),
        LeafPlatform::WindowsX64 => is_windows_absolute_path(value),
    };
    if !ok {
        return Err(LeafCodecError::InvalidPath);
    }
    Ok(())
}

fn is_windows_absolute_path(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/')
    {
        return true;
    }
    if let Some(rest) = value.strip_prefix("\\\\") {
        let mut parts = rest.split(|c| c == '\\' || c == '/');
        let host = parts.next().unwrap_or("");
        let share = parts.next().unwrap_or("");
        return !host.is_empty() && !share.is_empty();
    }
    false
}

fn validate_canonical_base64(value: &str, max_decoded_bytes: usize) -> Result<(), LeafCodecError> {
    let max_encoded = 4 * max_decoded_bytes.div_ceil(3);
    if value.len() > max_encoded {
        return Err(LeafCodecError::InvalidBase64);
    }
    let decoded = BASE64_STANDARD
        .decode(value.as_bytes())
        .map_err(|_| LeafCodecError::InvalidBase64)?;
    if decoded.len() > max_decoded_bytes {
        return Err(LeafCodecError::InvalidBase64);
    }
    if BASE64_STANDARD.encode(&decoded) != value {
        return Err(LeafCodecError::InvalidBase64);
    }
    Ok(())
}

pub(crate) fn validate_command(
    command: &LeafCommand,
    platform: LeafPlatform,
) -> Result<(), LeafCodecError> {
    validate_absolute_path(&command.program, platform)?;
    validate_absolute_path(&command.cwd, platform)?;
    if command.argv.len() > MAX_ARGV_COUNT {
        return Err(LeafCodecError::ListBoundExceeded);
    }
    for arg in &command.argv {
        validate_text(arg, MAX_ARG_BYTES, true, false)?;
    }
    Ok(())
}

fn validate_sorted_unique<'a>(
    mut ids: impl Iterator<Item = &'a str>,
) -> Result<(), LeafCodecError> {
    let Some(mut prev) = ids.next() else {
        return Ok(());
    };
    for next in ids {
        if prev.as_bytes() >= next.as_bytes() {
            return Err(LeafCodecError::NotSortedUnique);
        }
        prev = next;
    }
    Ok(())
}

pub(crate) fn validate_catalog_leaf(leaf: &CatalogLeafV1) -> Result<(), LeafCodecError> {
    if leaf.schema_version != CATALOG_SCHEMA_VERSION {
        return Err(LeafCodecError::SchemaVersion);
    }
    if leaf.kind != CATALOG_KIND {
        return Err(LeafCodecError::Kind);
    }
    validate_uuid_v4(&leaf.owner_instance_id)?;
    validate_counter(&leaf.owner_revision, false, true)?;
    validate_hex64(&leaf.sidecar_build_id)?;
    validate_stock_tool_id(&leaf.requested_tool_id)?;
    validate_text(&leaf.model_id, MAX_MODEL_ID_BYTES, false, true)?;
    validate_canonical_base64(&leaf.builtin_document_base64, EMBEDDED_BUILTINS_MAX_BYTES)?;
    if leaf.user_document_state != USER_DOCUMENT_STATE_ABSENT
        || leaf.resolver_policy != RESOLVER_POLICY_STOCK_V1
    {
        return Err(LeafCodecError::SchemaVersion);
    }
    validate_command(&leaf.resolved_command, leaf.platform)?;
    Ok(())
}

pub(crate) fn validate_integration_leaf(
    leaf: &IntegrationLeafV1,
    platform: LeafPlatform,
) -> Result<(), LeafCodecError> {
    if leaf.schema_version != INTEGRATION_SCHEMA_VERSION {
        return Err(LeafCodecError::SchemaVersion);
    }
    if leaf.kind != INTEGRATION_KIND {
        return Err(LeafCodecError::Kind);
    }
    validate_uuid_v4(&leaf.owner_instance_id)?;
    validate_counter(&leaf.owner_revision, false, true)?;
    validate_hex64(&leaf.workspace_id)?;
    validate_counter(&leaf.workspace_generation, false, false)?;
    validate_hex64(&leaf.catalog_digest)?;
    validate_stock_tool_id(&leaf.selected_tool_id)?;

    if leaf.adapter.policy_version != ADAPTER_POLICY_VERSION_V1 {
        return Err(LeafCodecError::InvalidAdapter);
    }
    match leaf.adapter.binding.as_str() {
        "none" => {
            if leaf.adapter.representative_tool_id.is_some() {
                return Err(LeafCodecError::InvalidAdapter);
            }
        }
        "claude" | "codex" | "open-code" | "gemini" | "copilot" | "aider" => {
            let Some(rep) = leaf.adapter.representative_tool_id.as_deref() else {
                return Err(LeafCodecError::InvalidAdapter);
            };
            validate_stock_tool_id(rep).map_err(|_| LeafCodecError::InvalidAdapter)?;
        }
        _ => return Err(LeafCodecError::InvalidAdapter),
    }

    validate_counter(&leaf.active_selection.revision, true, false)?;
    if leaf.active_selection.tool_ids.len() > MAX_LIST_ITEMS {
        return Err(LeafCodecError::ListBoundExceeded);
    }
    for id in &leaf.active_selection.tool_ids {
        validate_stock_tool_id(id)?;
    }
    validate_sorted_unique(leaf.active_selection.tool_ids.iter().map(String::as_str))?;
    if !leaf
        .active_selection
        .tool_ids
        .iter()
        .any(|id| id == &leaf.selected_tool_id)
    {
        return Err(LeafCodecError::SelectedToolNotActive);
    }

    if leaf.inventory.len() > MAX_LIST_ITEMS || leaf.resources.len() > MAX_LIST_ITEMS {
        return Err(LeafCodecError::ListBoundExceeded);
    }
    for item in &leaf.inventory {
        validate_opaque_id(&item.id)?;
    }
    validate_sorted_unique(leaf.inventory.iter().map(|item| item.id.as_str()))?;
    for resource in &leaf.resources {
        validate_opaque_id(&resource.id)?;
        validate_absolute_path(&resource.path, platform)?;
        match resource.state {
            LeafResourceState::Absent => {
                if resource.bytes_base64.is_some() {
                    return Err(LeafCodecError::InvalidBase64);
                }
            }
            LeafResourceState::Regular => {
                let Some(encoded) = resource.bytes_base64.as_deref() else {
                    return Err(LeafCodecError::InvalidBase64);
                };
                validate_canonical_base64(encoded, RESOURCE_DECODED_MAX_BYTES)?;
            }
        }
    }
    validate_sorted_unique(leaf.resources.iter().map(|res| res.id.as_str()))?;
    if leaf.inventory.len() != leaf.resources.len() {
        return Err(LeafCodecError::InventoryCoverageMismatch);
    }
    for (expected, observed) in leaf.inventory.iter().zip(&leaf.resources) {
        if expected.id != observed.id || expected.role != observed.role {
            return Err(LeafCodecError::InventoryCoverageMismatch);
        }
        if expected.presence == LeafPresence::Required
            && observed.state != LeafResourceState::Regular
        {
            return Err(LeafCodecError::RequiredResourceAbsent);
        }
    }

    let policy = &leaf.runtime_policy;
    if policy.terminal_environment != RUNTIME_TERMINAL_ENV_V1
        || policy.session_reporting != RUNTIME_SESSION_REPORTING_V1
        || policy.prompt_hook != RUNTIME_PROMPT_HOOK_DISABLED
        || policy.worktree_instructions != RUNTIME_WORKTREE_INSTRUCTIONS_NONE
        || policy.initial_instruction != RUNTIME_INITIAL_INSTRUCTION_V1
    {
        return Err(LeafCodecError::InvalidRuntimePolicy);
    }

    validate_command(&leaf.final_command, platform)?;
    Ok(())
}

pub(crate) fn encode_catalog_leaf(leaf: &CatalogLeafV1) -> Result<Vec<u8>, LeafCodecError> {
    validate_catalog_leaf(leaf)?;
    let bytes = serde_json::to_vec(leaf).map_err(|_| LeafCodecError::MalformedJson)?;
    if bytes.len() > CATALOG_LEAF_MAX_BYTES {
        return Err(LeafCodecError::CatalogSizeExceeded);
    }
    Ok(bytes)
}

pub(crate) fn encode_integration_leaf(
    leaf: &IntegrationLeafV1,
    platform: LeafPlatform,
) -> Result<Vec<u8>, LeafCodecError> {
    validate_integration_leaf(leaf, platform)?;
    let bytes = serde_json::to_vec(leaf).map_err(|_| LeafCodecError::MalformedJson)?;
    if bytes.len() > INTEGRATION_LEAF_MAX_BYTES {
        return Err(LeafCodecError::IntegrationSizeExceeded);
    }
    Ok(bytes)
}

pub(crate) fn decode_catalog_leaf(bytes: &[u8]) -> Result<CatalogLeafV1, LeafCodecError> {
    if bytes.len() > CATALOG_LEAF_MAX_BYTES {
        return Err(LeafCodecError::CatalogSizeExceeded);
    }
    let leaf = crate::harness::definition::parse_strict_json::<CatalogLeafV1>(
        bytes,
        CATALOG_LEAF_MAX_BYTES,
    )
    .map_err(|_| LeafCodecError::MalformedJson)?;
    let canonical = encode_catalog_leaf(&leaf)?;
    if canonical.as_slice() != bytes {
        return Err(LeafCodecError::CanonicalByteMismatch);
    }
    Ok(leaf)
}

pub(crate) fn decode_integration_leaf(
    bytes: &[u8],
    platform: LeafPlatform,
) -> Result<IntegrationLeafV1, LeafCodecError> {
    if bytes.len() > INTEGRATION_LEAF_MAX_BYTES {
        return Err(LeafCodecError::IntegrationSizeExceeded);
    }
    let leaf = crate::harness::definition::parse_strict_json::<IntegrationLeafV1>(
        bytes,
        INTEGRATION_LEAF_MAX_BYTES,
    )
    .map_err(|_| LeafCodecError::MalformedJson)?;
    let canonical = encode_integration_leaf(&leaf, platform)?;
    if canonical.as_slice() != bytes {
        return Err(LeafCodecError::CanonicalByteMismatch);
    }
    Ok(leaf)
}

pub(crate) fn digest_catalog_bytes(canonical_bytes: &[u8]) -> String {
    let mut hash = Sha256::new();
    hash.update(CATALOG_DIGEST_DOMAIN);
    hash.update(canonical_bytes);
    hex::encode(hash.finalize())
}

pub(crate) fn digest_integration_bytes(canonical_bytes: &[u8]) -> String {
    let mut hash = Sha256::new();
    hash.update(INTEGRATION_DIGEST_DOMAIN);
    hash.update(canonical_bytes);
    hex::encode(hash.finalize())
}

pub(crate) fn catalog_digest(leaf: &CatalogLeafV1) -> Result<String, LeafCodecError> {
    let bytes = encode_catalog_leaf(leaf)?;
    Ok(digest_catalog_bytes(&bytes))
}

pub(crate) fn integration_digest(
    leaf: &IntegrationLeafV1,
    platform: LeafPlatform,
) -> Result<String, LeafCodecError> {
    let bytes = encode_integration_leaf(leaf, platform)?;
    Ok(digest_integration_bytes(&bytes))
}

/// Ephemerally encodes, validates, enforces the 128/512/640 KiB limits, hashes,
/// and immediately drops both serialized leaves, returning only bounded digests.
pub(crate) fn compute_leaf_commitments(
    catalog: &CatalogLeafV1,
    integration: &IntegrationLeafV1,
) -> Result<LeafCommitments, LeafCodecError> {
    let catalog_bytes = encode_catalog_leaf(catalog)?;
    let catalog_digest = digest_catalog_bytes(&catalog_bytes);
    if integration.catalog_digest != catalog_digest {
        return Err(LeafCodecError::InvalidHexDigest);
    }
    let integration_bytes = encode_integration_leaf(integration, catalog.platform)?;
    let total = catalog_bytes.len().saturating_add(integration_bytes.len());
    if total > COMBINED_LEAVES_MAX_BYTES {
        return Err(LeafCodecError::CombinedSizeExceeded);
    }
    let integration_digest = digest_integration_bytes(&integration_bytes);
    let catalog_bytes_len = catalog_bytes.len();
    let integration_bytes_len = integration_bytes.len();
    drop(catalog_bytes);
    drop(integration_bytes);
    Ok(LeafCommitments {
        catalog_digest,
        integration_digest,
        catalog_bytes_len,
        integration_bytes_len,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load_golden_vectors() -> serde_json::Value {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/validation/ordinary-review-configuration-leaf-vectors.json");
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("read golden vectors {}: {e}", path.display()));
        serde_json::from_str(&text).unwrap()
    }

    #[test]
    fn golden_vectors_match_canonical_encode_decode_and_sha256_digests_byte_for_byte() {
        let vectors = load_golden_vectors();
        let expected_canonical_catalog = vectors["canonicalCatalog"].as_str().unwrap();
        let expected_canonical_integration = vectors["canonicalIntegration"].as_str().unwrap();
        let expected_catalog_digest = vectors["catalogDigest"].as_str().unwrap();
        let expected_integration_digest = vectors["integrationDigest"].as_str().unwrap();
        let expected_catalog_len = vectors["bytes"]["catalog"].as_u64().unwrap() as usize;
        let expected_integration_len = vectors["bytes"]["integration"].as_u64().unwrap() as usize;

        let catalog: CatalogLeafV1 = serde_json::from_value(vectors["catalog"].clone()).unwrap();
        let integration: IntegrationLeafV1 =
            serde_json::from_value(vectors["integration"].clone()).unwrap();

        let encoded_catalog = encode_catalog_leaf(&catalog).unwrap();
        assert_eq!(
            encoded_catalog.as_slice(),
            expected_canonical_catalog.as_bytes()
        );
        assert_eq!(encoded_catalog.len(), expected_catalog_len);

        let encoded_integration = encode_integration_leaf(&integration, catalog.platform).unwrap();
        assert_eq!(
            encoded_integration.as_slice(),
            expected_canonical_integration.as_bytes()
        );
        assert_eq!(encoded_integration.len(), expected_integration_len);

        let commitments = compute_leaf_commitments(&catalog, &integration).unwrap();
        assert_eq!(commitments.catalog_digest, expected_catalog_digest);
        assert_eq!(commitments.integration_digest, expected_integration_digest);
        assert_eq!(commitments.catalog_bytes_len, expected_catalog_len);
        assert_eq!(commitments.integration_bytes_len, expected_integration_len);

        // Strict canonical decode round-trip.
        assert_eq!(decode_catalog_leaf(&encoded_catalog).unwrap(), catalog);
        assert_eq!(
            decode_integration_leaf(&encoded_integration, catalog.platform).unwrap(),
            integration
        );

        // Reject BOM, trailing whitespace, and reordered keys on canonical decode.
        let mut with_bom = vec![0xEF, 0xBB, 0xBF];
        with_bom.extend_from_slice(&encoded_catalog);
        assert!(decode_catalog_leaf(&with_bom).is_err());

        let mut with_trailing = encoded_catalog.clone();
        with_trailing.push(b'\n');
        assert!(decode_catalog_leaf(&with_trailing).is_err());

        let reordered = encoded_integration.iter().copied().collect::<Vec<u8>>();
        let reordered_str = String::from_utf8(reordered).unwrap().replace(
            "\"schemaVersion\":1,\"kind\":\"ordinary_review_integration\"",
            "\"kind\":\"ordinary_review_integration\",\"schemaVersion\":1",
        );
        assert_eq!(
            decode_integration_leaf(reordered_str.as_bytes(), catalog.platform),
            Err(LeafCodecError::CanonicalByteMismatch)
        );
    }

    #[test]
    fn negative_bounds_and_character_class_rules_match_contract() {
        let vectors = load_golden_vectors();
        let base_catalog: CatalogLeafV1 =
            serde_json::from_value(vectors["catalog"].clone()).unwrap();
        let base_integration: IntegrationLeafV1 =
            serde_json::from_value(vectors["integration"].clone()).unwrap();

        // ownerRevision == "0" or u64::MAX rejected.
        let mut c = base_catalog.clone();
        c.owner_revision = "0".into();
        assert_eq!(encode_catalog_leaf(&c), Err(LeafCodecError::InvalidCounter));
        c.owner_revision = u64::MAX.to_string();
        assert_eq!(encode_catalog_leaf(&c), Err(LeafCodecError::InvalidCounter));

        // workspaceGeneration == "0" rejected; u64::MAX allowed.
        let mut i = base_integration.clone();
        i.workspace_generation = "0".into();
        assert_eq!(
            encode_integration_leaf(&i, base_catalog.platform),
            Err(LeafCodecError::InvalidCounter)
        );
        i.workspace_generation = u64::MAX.to_string();
        assert!(encode_integration_leaf(&i, base_catalog.platform).is_ok());

        // argv preserves "" and allows \t/\n/\r, rejects other C0/DEL.
        let mut c = base_catalog.clone();
        c.resolved_command.argv = vec!["".into(), "a\tb\nc\rd".into()];
        assert!(encode_catalog_leaf(&c).is_ok());
        c.resolved_command.argv = vec!["bad\x07bell".into()];
        assert_eq!(encode_catalog_leaf(&c), Err(LeafCodecError::InvalidText));
        c.resolved_command.argv = vec!["x".into(); 65];
        assert_eq!(
            encode_catalog_leaf(&c),
            Err(LeafCodecError::ListBoundExceeded)
        );
        c.resolved_command.argv = vec!["x".repeat(1025)];
        assert_eq!(encode_catalog_leaf(&c), Err(LeafCodecError::InvalidText));

        // modelId & paths reject ALL C0 including \t/\n/\r and DEL, plus >256 / >4096.
        for bad in ["bad\tmodel", "bad\nmodel", "bad\rmodel", "bad\x7fmodel", ""] {
            let mut c = base_catalog.clone();
            c.model_id = bad.into();
            assert_eq!(encode_catalog_leaf(&c), Err(LeafCodecError::InvalidText));
        }
        let mut c = base_catalog.clone();
        c.model_id = "m".repeat(257);
        assert_eq!(encode_catalog_leaf(&c), Err(LeafCodecError::InvalidText));

        let mut c = base_catalog.clone();
        c.resolved_command.program = "codex".into(); // relative path rejected
        assert_eq!(encode_catalog_leaf(&c), Err(LeafCodecError::InvalidPath));
        c.resolved_command.program = format!("/{}", "a".repeat(4096));
        assert_eq!(encode_catalog_leaf(&c), Err(LeafCodecError::InvalidPath));
        c.resolved_command.program = "/bin/\tcodex".into();
        assert_eq!(encode_catalog_leaf(&c), Err(LeafCodecError::InvalidPath));

        // Excluded stock IDs rejected.
        for excluded in ["generic-shell", "gh-copilot", "gemini"] {
            let mut c = base_catalog.clone();
            c.requested_tool_id = excluded.into();
            assert_eq!(
                encode_catalog_leaf(&c),
                Err(LeafCodecError::InvalidStockToolId)
            );
        }

        // Non-canonical base64 (whitespace or unpadded) and >64 KiB builtins rejected.
        let mut c = base_catalog.clone();
        c.builtin_document_base64 = "AAAA\n".into();
        assert_eq!(encode_catalog_leaf(&c), Err(LeafCodecError::InvalidBase64));
        c.builtin_document_base64 = BASE64_STANDARD.encode(vec![b'a'; 65537]);
        assert_eq!(encode_catalog_leaf(&c), Err(LeafCodecError::InvalidBase64));

        // Unsorted/duplicate activeSelection or missing selectedToolId rejected.
        let mut i = base_integration.clone();
        i.active_selection.tool_ids = vec!["codex".into(), "claude-code".into()];
        assert_eq!(
            encode_integration_leaf(&i, base_catalog.platform),
            Err(LeafCodecError::NotSortedUnique)
        );
        i.active_selection.tool_ids = vec!["claude-code".into()];
        assert_eq!(
            encode_integration_leaf(&i, base_catalog.platform),
            Err(LeafCodecError::SelectedToolNotActive)
        );

        // Required resource with state=Absent rejected; >256 KiB resource rejected.
        let mut i = base_integration.clone();
        i.resources[0].state = LeafResourceState::Absent;
        i.resources[0].bytes_base64 = None;
        assert_eq!(
            encode_integration_leaf(&i, base_catalog.platform),
            Err(LeafCodecError::RequiredResourceAbsent)
        );
        let mut i = base_integration.clone();
        i.resources[0].bytes_base64 = Some(BASE64_STANDARD.encode(vec![b'x'; 262_145]));
        assert_eq!(
            encode_integration_leaf(&i, base_catalog.platform),
            Err(LeafCodecError::InvalidBase64)
        );

        // > 512 KiB integration leaf rejected.
        let mut i = base_integration.clone();
        let big_b64 = BASE64_STANDARD.encode(vec![b'z'; 200_000]);
        i.inventory = vec![
            LeafInventoryItem {
                id: "r1".into(),
                role: LeafResourceRole::SourceAsset,
                presence: LeafPresence::Required,
            },
            LeafInventoryItem {
                id: "r2".into(),
                role: LeafResourceRole::InstalledAsset,
                presence: LeafPresence::Required,
            },
        ];
        i.resources = vec![
            LeafResourceRecord {
                id: "r1".into(),
                role: LeafResourceRole::SourceAsset,
                path: "/fixture/r1".into(),
                state: LeafResourceState::Regular,
                bytes_base64: Some(big_b64.clone()),
            },
            LeafResourceRecord {
                id: "r2".into(),
                role: LeafResourceRole::InstalledAsset,
                path: "/fixture/r2".into(),
                state: LeafResourceState::Regular,
                bytes_base64: Some(big_b64),
            },
        ];
        assert_eq!(
            encode_integration_leaf(&i, base_catalog.platform),
            Err(LeafCodecError::IntegrationSizeExceeded)
        );

        // > 128 KiB catalog leaf rejected (64 KiB builtins + 64 * 1 KiB argv -> ~153 KiB > 128 KiB).
        let mut c = base_catalog.clone();
        c.builtin_document_base64 = BASE64_STANDARD.encode(vec![b'a'; EMBEDDED_BUILTINS_MAX_BYTES]);
        c.resolved_command.argv = vec!["x".repeat(MAX_ARG_BYTES); MAX_ARGV_COUNT];
        assert_eq!(
            encode_catalog_leaf(&c),
            Err(LeafCodecError::CatalogSizeExceeded)
        );

        // Non-canonical JSON escape (\u0061 instead of 'a') & duplicate keys rejected on decode.
        let canonical_cat = encode_catalog_leaf(&base_catalog).unwrap();
        let non_canonical_escape = String::from_utf8(canonical_cat.clone()).unwrap().replacen(
            "\"codex\"",
            "\"c\\u006fdex\"",
            1,
        );
        assert_ne!(non_canonical_escape.as_bytes(), canonical_cat.as_slice());
        assert_eq!(
            decode_catalog_leaf(non_canonical_escape.as_bytes()),
            Err(LeafCodecError::CanonicalByteMismatch)
        );
        let duplicate_key_cat = String::from_utf8(canonical_cat).unwrap().replacen(
            "{\"schemaVersion\":1,",
            "{\"schemaVersion\":1,\"schemaVersion\":1,",
            1,
        );
        assert!(decode_catalog_leaf(duplicate_key_cat.as_bytes()).is_err());

        let canonical_int =
            encode_integration_leaf(&base_integration, base_catalog.platform).unwrap();
        let non_canonical_int_escape =
            String::from_utf8(canonical_int.clone())
                .unwrap()
                .replacen("codex", "c\\u006fdex", 1);
        assert_eq!(
            decode_integration_leaf(non_canonical_int_escape.as_bytes(), base_catalog.platform),
            Err(LeafCodecError::CanonicalByteMismatch)
        );
        let duplicate_key_int = String::from_utf8(canonical_int).unwrap().replacen(
            "{\"schemaVersion\":1,",
            "{\"schemaVersion\":1,\"schemaVersion\":1,",
            1,
        );
        assert!(
            decode_integration_leaf(duplicate_key_int.as_bytes(), base_catalog.platform).is_err()
        );

        // Windows absolute-path acceptance & rejection rules.
        assert!(validate_absolute_path(r"C:\Users\dev\repo", LeafPlatform::WindowsX64).is_ok());
        assert!(validate_absolute_path(r"\\server\share\repo", LeafPlatform::WindowsX64).is_ok());
        assert_eq!(
            validate_absolute_path(r"\\\share\repo", LeafPlatform::WindowsX64),
            Err(LeafCodecError::InvalidPath)
        );
        assert_eq!(
            validate_absolute_path("/posix/path", LeafPlatform::WindowsX64),
            Err(LeafCodecError::InvalidPath)
        );
    }
}
