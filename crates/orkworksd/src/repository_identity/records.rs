//! Strict versioned repository-identity records, canonical serialization,
//! binding digests, and finite bounds (ADR 0080 / #810 Task 2).

use super::{
    DirectoryObjectIdentity, PathIdentity, RepositoryIdentityError, MAX_SAFE_JSON_INTEGER,
};
use crate::taskmaster::coordinator::{canonical_json_bytes, sha256_hex};
use serde::de::{DeserializeOwned, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub(crate) const SCHEMA_VERSION_V1: u64 = 1;
pub(crate) const MAX_REGISTRY_BYTES: usize = 8 * 1024 * 1024;
pub(crate) const MAX_REGISTRATIONS: usize = 1_024;
pub(crate) const MAX_RECORD_BYTES: usize = 8 * 1024;
pub(crate) const REPOSITORY_BINDING_DOMAIN: &str = "orkworks.repository-binding.v1";
pub(crate) const WORKTREE_BINDING_DOMAIN: &str = "orkworks.worktree-binding.v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum RegistrationState {
    Active,
    Retired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum WorktreeKind {
    Primary,
    Linked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct RepositoryRegistration {
    pub(crate) schema_version: u64,
    pub(crate) registry_epoch: String,
    pub(crate) repository_id: String,
    pub(crate) canonical_common_directory: PathIdentity,
    pub(crate) common_directory_object: DirectoryObjectIdentity,
    pub(crate) state: RegistrationState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct RepositoryBinding {
    pub(crate) schema_version: u64,
    pub(crate) registry_epoch: String,
    pub(crate) repository_id: String,
    pub(crate) canonical_common_directory: PathIdentity,
    pub(crate) common_directory_object: DirectoryObjectIdentity,
    pub(crate) binding_digest: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RepositoryBindingBody<'a> {
    schema_version: u64,
    registry_epoch: &'a str,
    repository_id: &'a str,
    canonical_common_directory: &'a PathIdentity,
    common_directory_object: &'a DirectoryObjectIdentity,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ResolvedWorktree {
    pub(crate) repository_binding: RepositoryBinding,
    pub(crate) canonical_root: PathIdentity,
    pub(crate) root_object: DirectoryObjectIdentity,
    pub(crate) canonical_private_git_directory: PathIdentity,
    pub(crate) private_git_directory_object: DirectoryObjectIdentity,
    pub(crate) kind: WorktreeKind,
    pub(crate) worktree_binding_digest: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ResolvedWorktreeBody<'a> {
    repository_binding: &'a RepositoryBinding,
    canonical_root: &'a PathIdentity,
    root_object: &'a DirectoryObjectIdentity,
    canonical_private_git_directory: &'a PathIdentity,
    private_git_directory_object: &'a DirectoryObjectIdentity,
    kind: WorktreeKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct RegistryDocument {
    pub(crate) schema_version: u64,
    pub(crate) registry_epoch: String,
    pub(crate) registrations: Vec<RepositoryRegistration>,
}

#[allow(dead_code)]
impl RepositoryRegistration {
    pub(crate) fn validate(&self) -> Result<(), RepositoryIdentityError> {
        if self.schema_version != SCHEMA_VERSION_V1 {
            return Err(RepositoryIdentityError::Invalid {
                reason: format!(
                    "unsupported registration schemaVersion {}",
                    self.schema_version
                ),
            });
        }
        validate_registry_epoch(&self.registry_epoch)?;
        validate_repository_id(&self.repository_id)?;
        self.canonical_common_directory.validate()?;
        self.common_directory_object.validate()?;
        let encoded = encode_canonical_json(self)?;
        if encoded.len() > MAX_RECORD_BYTES {
            return Err(RepositoryIdentityError::Invalid {
                reason: format!(
                    "encoded repository registration ({} bytes) exceeds {MAX_RECORD_BYTES} byte limit",
                    encoded.len()
                ),
            });
        }
        Ok(())
    }

    pub(crate) fn to_binding(&self) -> Result<RepositoryBinding, RepositoryIdentityError> {
        self.validate()?;
        RepositoryBinding::new(
            self.registry_epoch.clone(),
            self.repository_id.clone(),
            self.canonical_common_directory.clone(),
            self.common_directory_object.clone(),
        )
    }
}

#[allow(dead_code)]
impl RepositoryBinding {
    pub(crate) fn new(
        registry_epoch: String,
        repository_id: String,
        canonical_common_directory: PathIdentity,
        common_directory_object: DirectoryObjectIdentity,
    ) -> Result<Self, RepositoryIdentityError> {
        validate_registry_epoch(&registry_epoch)?;
        validate_repository_id(&repository_id)?;
        canonical_common_directory.validate()?;
        common_directory_object.validate()?;
        let binding_digest = compute_repository_binding_digest(&RepositoryBindingBody {
            schema_version: SCHEMA_VERSION_V1,
            registry_epoch: &registry_epoch,
            repository_id: &repository_id,
            canonical_common_directory: &canonical_common_directory,
            common_directory_object: &common_directory_object,
        })?;
        let binding = Self {
            schema_version: SCHEMA_VERSION_V1,
            registry_epoch,
            repository_id,
            canonical_common_directory,
            common_directory_object,
            binding_digest,
        };
        binding.validate()?;
        Ok(binding)
    }

    pub(crate) fn validate(&self) -> Result<(), RepositoryIdentityError> {
        if self.schema_version != SCHEMA_VERSION_V1 {
            return Err(RepositoryIdentityError::Invalid {
                reason: format!("unsupported binding schemaVersion {}", self.schema_version),
            });
        }
        validate_registry_epoch(&self.registry_epoch)?;
        validate_repository_id(&self.repository_id)?;
        self.canonical_common_directory.validate()?;
        self.common_directory_object.validate()?;
        validate_digest_hex(&self.binding_digest, "bindingDigest")?;
        let encoded = encode_canonical_json(self)?;
        if encoded.len() > MAX_RECORD_BYTES {
            return Err(RepositoryIdentityError::Invalid {
                reason: format!(
                    "encoded repository binding ({} bytes) exceeds {MAX_RECORD_BYTES} byte limit",
                    encoded.len()
                ),
            });
        }
        let expected = compute_repository_binding_digest(&RepositoryBindingBody {
            schema_version: self.schema_version,
            registry_epoch: &self.registry_epoch,
            repository_id: &self.repository_id,
            canonical_common_directory: &self.canonical_common_directory,
            common_directory_object: &self.common_directory_object,
        })?;
        if self.binding_digest != expected {
            return Err(RepositoryIdentityError::Invalid {
                reason: "repository bindingDigest does not match canonical record bytes".into(),
            });
        }
        Ok(())
    }

    pub(crate) fn canonical_body_bytes(&self) -> Result<Vec<u8>, RepositoryIdentityError> {
        encode_canonical_json(&RepositoryBindingBody {
            schema_version: self.schema_version,
            registry_epoch: &self.registry_epoch,
            repository_id: &self.repository_id,
            canonical_common_directory: &self.canonical_common_directory,
            common_directory_object: &self.common_directory_object,
        })
    }
}

#[allow(dead_code)]
impl ResolvedWorktree {
    pub(crate) fn new(
        repository_binding: RepositoryBinding,
        canonical_root: PathIdentity,
        root_object: DirectoryObjectIdentity,
        canonical_private_git_directory: PathIdentity,
        private_git_directory_object: DirectoryObjectIdentity,
        kind: WorktreeKind,
    ) -> Result<Self, RepositoryIdentityError> {
        repository_binding.validate()?;
        canonical_root.validate()?;
        root_object.validate()?;
        canonical_private_git_directory.validate()?;
        private_git_directory_object.validate()?;
        let worktree_binding_digest = compute_worktree_binding_digest(&ResolvedWorktreeBody {
            repository_binding: &repository_binding,
            canonical_root: &canonical_root,
            root_object: &root_object,
            canonical_private_git_directory: &canonical_private_git_directory,
            private_git_directory_object: &private_git_directory_object,
            kind,
        })?;
        let worktree = Self {
            repository_binding,
            canonical_root,
            root_object,
            canonical_private_git_directory,
            private_git_directory_object,
            kind,
            worktree_binding_digest,
        };
        worktree.validate()?;
        Ok(worktree)
    }

    pub(crate) fn validate(&self) -> Result<(), RepositoryIdentityError> {
        self.repository_binding.validate()?;
        self.canonical_root.validate()?;
        self.root_object.validate()?;
        self.canonical_private_git_directory.validate()?;
        self.private_git_directory_object.validate()?;
        validate_digest_hex(&self.worktree_binding_digest, "worktreeBindingDigest")?;
        let expected = compute_worktree_binding_digest(&ResolvedWorktreeBody {
            repository_binding: &self.repository_binding,
            canonical_root: &self.canonical_root,
            root_object: &self.root_object,
            canonical_private_git_directory: &self.canonical_private_git_directory,
            private_git_directory_object: &self.private_git_directory_object,
            kind: self.kind,
        })?;
        if self.worktree_binding_digest != expected {
            return Err(RepositoryIdentityError::Invalid {
                reason: "worktreeBindingDigest does not match canonical worktree snapshot".into(),
            });
        }
        Ok(())
    }
}

#[allow(dead_code)]
impl RegistryDocument {
    pub(crate) fn validate_and_encode(&self) -> Result<Vec<u8>, RepositoryIdentityError> {
        if self.schema_version != SCHEMA_VERSION_V1 {
            return Err(RepositoryIdentityError::Corrupt {
                reason: format!("unsupported registry schemaVersion {}", self.schema_version),
            });
        }
        validate_registry_epoch(&self.registry_epoch).map_err(|err| {
            RepositoryIdentityError::Corrupt {
                reason: err.to_string(),
            }
        })?;
        if self.registrations.len() > MAX_REGISTRATIONS {
            return Err(RepositoryIdentityError::Corrupt {
                reason: format!(
                    "registry contains {} registrations, exceeding limit {MAX_REGISTRATIONS}",
                    self.registrations.len()
                ),
            });
        }

        let mut seen_ids = BTreeSet::new();
        let mut active_locators = BTreeSet::new();
        let mut active_objects = BTreeSet::new();

        for reg in &self.registrations {
            reg.validate()
                .map_err(|err| RepositoryIdentityError::Corrupt {
                    reason: err.to_string(),
                })?;
            if reg.registry_epoch != self.registry_epoch {
                return Err(RepositoryIdentityError::Corrupt {
                    reason: format!(
                        "registration {} epoch does not match registry epoch",
                        reg.repository_id
                    ),
                });
            }
            if !seen_ids.insert(reg.repository_id.as_str()) {
                return Err(RepositoryIdentityError::Ambiguous {
                    reason: format!("duplicate repositoryId {} in registry", reg.repository_id),
                });
            }
            if reg.state == RegistrationState::Active {
                let locator_key = encode_canonical_json(&reg.canonical_common_directory)?;
                if !active_locators.insert(locator_key) {
                    return Err(RepositoryIdentityError::Ambiguous {
                        reason: "duplicate active canonicalCommonDirectory in registry".into(),
                    });
                }
                let object_key = encode_canonical_json(&reg.common_directory_object)?;
                if !active_objects.insert(object_key) {
                    return Err(RepositoryIdentityError::Ambiguous {
                        reason: "duplicate active commonDirectoryObject in registry".into(),
                    });
                }
            }
        }

        let encoded = encode_canonical_json(self)?;
        if encoded.len() > MAX_REGISTRY_BYTES {
            return Err(RepositoryIdentityError::CapacityExceeded {
                reason: format!(
                    "encoded registry ({} bytes) exceeds {MAX_REGISTRY_BYTES} byte limit",
                    encoded.len()
                ),
            });
        }
        Ok(encoded)
    }

    pub(crate) fn parse_strict(bytes: &[u8]) -> Result<Self, RepositoryIdentityError> {
        let doc: Self = parse_strict_json_bytes(bytes, MAX_REGISTRY_BYTES).map_err(|err| {
            RepositoryIdentityError::Corrupt {
                reason: err.to_string(),
            }
        })?;
        doc.validate_and_encode()?;
        Ok(doc)
    }
}

#[allow(dead_code)]
pub(crate) fn generate_registry_epoch() -> Result<String, RepositoryIdentityError> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|err| RepositoryIdentityError::Io {
        operation: "generate_registry_epoch",
        source: std::io::Error::other(err.to_string()),
    })?;
    Ok(hex::encode(bytes))
}

#[allow(dead_code)]
pub(crate) fn generate_repository_id() -> Result<String, RepositoryIdentityError> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|err| RepositoryIdentityError::Io {
        operation: "generate_repository_id",
        source: std::io::Error::other(err.to_string()),
    })?;
    Ok(format!("repo-{}", hex::encode(bytes)))
}

pub(crate) fn validate_registry_epoch(epoch: &str) -> Result<(), RepositoryIdentityError> {
    if epoch.len() == 32 && is_lower_hex(epoch) {
        Ok(())
    } else {
        Err(RepositoryIdentityError::Invalid {
            reason: "registryEpoch must be 32 lowercase hex characters".into(),
        })
    }
}

pub(crate) fn validate_repository_id(id: &str) -> Result<(), RepositoryIdentityError> {
    if let Some(hex_part) = id.strip_prefix("repo-") {
        if hex_part.len() == 32 && is_lower_hex(hex_part) {
            return Ok(());
        }
    }
    Err(RepositoryIdentityError::Invalid {
        reason: "repositoryId must be 'repo-' followed by 32 lowercase hex characters".into(),
    })
}

fn validate_digest_hex(digest: &str, field: &str) -> Result<(), RepositoryIdentityError> {
    if digest.len() == 64 && is_lower_hex(digest) {
        Ok(())
    } else {
        Err(RepositoryIdentityError::Invalid {
            reason: format!("{field} must be 64 lowercase hex characters"),
        })
    }
}

fn is_lower_hex(value: &str) -> bool {
    value
        .bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(crate) fn encode_canonical_json<T: Serialize>(
    value: &T,
) -> Result<Vec<u8>, RepositoryIdentityError> {
    canonical_json_bytes(value).map_err(|err| RepositoryIdentityError::Invalid {
        reason: format!("canonical JSON serialization failed: {err:?}"),
    })
}

fn compute_repository_binding_digest(
    body: &RepositoryBindingBody<'_>,
) -> Result<String, RepositoryIdentityError> {
    compute_domain_digest(REPOSITORY_BINDING_DOMAIN, body)
}

fn compute_worktree_binding_digest(
    body: &ResolvedWorktreeBody<'_>,
) -> Result<String, RepositoryIdentityError> {
    compute_domain_digest(WORKTREE_BINDING_DOMAIN, body)
}

fn compute_domain_digest<T: Serialize>(
    domain: &str,
    body: &T,
) -> Result<String, RepositoryIdentityError> {
    let canonical = encode_canonical_json(body)?;
    let mut preimage = Vec::with_capacity(domain.len() + 1 + canonical.len());
    preimage.extend_from_slice(domain.as_bytes());
    preimage.push(b'\n');
    preimage.extend_from_slice(&canonical);
    Ok(sha256_hex(&preimage))
}

/// Parses JSON while rejecting oversized input, UTF-8 BOM, non-UTF-8 bytes,
/// floating-point numbers, out-of-range integers, duplicate keys at any depth,
/// and trailing input.
#[allow(dead_code)]
pub(crate) fn parse_strict_json_bytes<T: DeserializeOwned>(
    bytes: &[u8],
    max_bytes: usize,
) -> Result<T, RepositoryIdentityError> {
    if bytes.len() > max_bytes {
        return Err(RepositoryIdentityError::Invalid {
            reason: format!(
                "JSON input ({} bytes) exceeds {max_bytes} byte limit",
                bytes.len()
            ),
        });
    }
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return Err(RepositoryIdentityError::Invalid {
            reason: "JSON input must not start with a UTF-8 BOM".into(),
        });
    }
    if std::str::from_utf8(bytes).is_err() {
        return Err(RepositoryIdentityError::Invalid {
            reason: "JSON input is not valid UTF-8".into(),
        });
    }
    let mut deserializer = serde_json::Deserializer::from_slice(bytes);
    StrictJsonProbe::deserialize(&mut deserializer).map_err(|err| {
        RepositoryIdentityError::Invalid {
            reason: format!("strict JSON check failed: {err}"),
        }
    })?;
    deserializer
        .end()
        .map_err(|err| RepositoryIdentityError::Invalid {
            reason: format!("JSON input has trailing data: {err}"),
        })?;
    serde_json::from_slice(bytes).map_err(|err| RepositoryIdentityError::Invalid {
        reason: format!("typed JSON deserialization failed: {err}"),
    })
}

struct StrictJsonProbe;

impl<'de> Deserialize<'de> for StrictJsonProbe {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        deserializer.deserialize_any(StrictJsonProbeVisitor)?;
        Ok(Self)
    }
}

struct StrictJsonProbeVisitor;

impl<'de> Visitor<'de> for StrictJsonProbeVisitor {
    type Value = ();

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("strict integer-only JSON without duplicate keys")
    }

    fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
        Ok(())
    }

    fn visit_i64<E: serde::de::Error>(self, value: i64) -> Result<Self::Value, E> {
        let max = MAX_SAFE_JSON_INTEGER as i64;
        if (-max..=max).contains(&value) {
            Ok(())
        } else {
            Err(E::custom("integer outside safe JSON range"))
        }
    }

    fn visit_u64<E: serde::de::Error>(self, value: u64) -> Result<Self::Value, E> {
        if value <= MAX_SAFE_JSON_INTEGER {
            Ok(())
        } else {
            Err(E::custom("unsigned integer outside safe JSON range"))
        }
    }

    fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Self::Value, E> {
        Err(E::custom("floating-point numbers are not permitted"))
    }

    fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
        Ok(())
    }

    fn visit_none<E>(self) -> Result<Self::Value, E> {
        Ok(())
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        while seq.next_element::<StrictJsonProbe>()?.is_some() {}
        Ok(())
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut keys = BTreeSet::new();
        while let Some(key) = map.next_key::<String>()? {
            if !keys.insert(key.clone()) {
                return Err(serde::de::Error::custom(format!("duplicate key '{key}'")));
            }
            map.next_value::<StrictJsonProbe>()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repository_identity::PathEncoding;

    #[test]
    fn synthetic_repository_binding_matches_contract_bytes_and_digest() {
        let binding = RepositoryBinding::new(
            "00000000000000000000000000000000".into(),
            "repo-11111111111111111111111111111111".into(),
            PathIdentity::from_unix_bytes(b"/fixture/main/.git").unwrap(),
            DirectoryObjectIdentity::new("unix", 1, "7", "42").unwrap(),
        )
        .unwrap();

        let expected_canonical = r#"{"canonicalCommonDirectory":{"base64":"L2ZpeHR1cmUvbWFpbi8uZ2l0","encoding":"unix-bytes"},"commonDirectoryObject":{"fileId":"42","mechanismVersion":1,"platform":"unix","volumeId":"7"},"registryEpoch":"00000000000000000000000000000000","repositoryId":"repo-11111111111111111111111111111111","schemaVersion":1}"#;
        let actual_body = binding.canonical_body_bytes().unwrap();
        assert_eq!(actual_body.len(), 308);
        assert_eq!(
            std::str::from_utf8(&actual_body).unwrap(),
            expected_canonical
        );
        assert_eq!(
            binding.binding_digest,
            "9031986d5ccb5052a9cc5c654980fd20c5d1f1cf0b5d03a34143705f04f21e74"
        );

        // Round-trip through strict JSON parser and validator.
        let encoded = encode_canonical_json(&binding).unwrap();
        let parsed: RepositoryBinding =
            parse_strict_json_bytes(&encoded, MAX_RECORD_BYTES).unwrap();
        parsed.validate().unwrap();
        assert_eq!(parsed, binding);
    }

    #[test]
    fn resolved_worktree_digest_changes_on_any_worktree_field_mutation() {
        let repo_binding = RepositoryBinding::new(
            "00000000000000000000000000000000".into(),
            "repo-11111111111111111111111111111111".into(),
            PathIdentity::from_unix_bytes(b"/fixture/main/.git").unwrap(),
            DirectoryObjectIdentity::new("unix", 1, "7", "42").unwrap(),
        )
        .unwrap();

        let primary = ResolvedWorktree::new(
            repo_binding.clone(),
            PathIdentity::from_unix_bytes(b"/fixture/main").unwrap(),
            DirectoryObjectIdentity::new("unix", 1, "7", "10").unwrap(),
            PathIdentity::from_unix_bytes(b"/fixture/main/.git").unwrap(),
            DirectoryObjectIdentity::new("unix", 1, "7", "42").unwrap(),
            WorktreeKind::Primary,
        )
        .unwrap();
        let linked = ResolvedWorktree::new(
            repo_binding,
            PathIdentity::from_unix_bytes(b"/fixture/linked").unwrap(),
            DirectoryObjectIdentity::new("unix", 1, "7", "20").unwrap(),
            PathIdentity::from_unix_bytes(b"/fixture/main/.git/worktrees/linked").unwrap(),
            DirectoryObjectIdentity::new("unix", 1, "7", "43").unwrap(),
            WorktreeKind::Linked,
        )
        .unwrap();

        assert_eq!(primary.repository_binding, linked.repository_binding);
        assert_ne!(
            primary.worktree_binding_digest,
            linked.worktree_binding_digest
        );

        let mut tampered = primary.clone();
        tampered.root_object.file_id = "99".into();
        assert_eq!(tampered.validate().unwrap_err().code(), "identity_invalid");
    }

    #[test]
    fn strict_json_rejects_duplicate_keys_unknown_fields_floats_bom_and_bad_digests() {
        // Duplicate key
        let dup = br#"{"encoding":"unix-bytes","encoding":"unix-bytes","base64":"L2E="}"#;
        assert_eq!(
            parse_strict_json_bytes::<PathIdentity>(dup, MAX_RECORD_BYTES)
                .unwrap_err()
                .code(),
            "identity_invalid"
        );

        // Unknown field
        let unknown = br#"{"encoding":"unix-bytes","base64":"L2E=","extra":1}"#;
        assert_eq!(
            parse_strict_json_bytes::<PathIdentity>(unknown, MAX_RECORD_BYTES)
                .unwrap_err()
                .code(),
            "identity_invalid"
        );

        // Float rejected under #741 integer-only rule
        let float_json =
            br#"{"platform":"unix","mechanismVersion":1.0,"volumeId":"7","fileId":"42"}"#;
        assert_eq!(
            parse_strict_json_bytes::<DirectoryObjectIdentity>(float_json, MAX_RECORD_BYTES)
                .unwrap_err()
                .code(),
            "identity_invalid"
        );

        // UTF-8 BOM rejected
        let mut with_bom = vec![0xEF, 0xBB, 0xBF];
        with_bom.extend_from_slice(br#"{"encoding":"unix-bytes","base64":"L2E="}"#);
        assert_eq!(
            parse_strict_json_bytes::<PathIdentity>(&with_bom, MAX_RECORD_BYTES)
                .unwrap_err()
                .code(),
            "identity_invalid"
        );

        // Invalid uppercase hex epoch/ID rejected
        assert_eq!(
            validate_registry_epoch("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA")
                .unwrap_err()
                .code(),
            "identity_invalid"
        );
        assert_eq!(
            validate_repository_id("repo-1111111111111111111111111111111G")
                .unwrap_err()
                .code(),
            "identity_invalid"
        );

        // Windows UTF-16LE path identity validation (valid drive + invalid odd bytes)
        let utf16_drive: Vec<u8> = "C:\\repo\\.git"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        let win_valid = PathIdentity {
            encoding: PathEncoding::WindowsUtf16Le,
            base64: base64::Engine::encode(&base64::engine::general_purpose::STANDARD, utf16_drive),
        };
        win_valid.validate().unwrap();
        let win_odd = PathIdentity {
            encoding: PathEncoding::WindowsUtf16Le,
            base64: base64::Engine::encode(
                &base64::engine::general_purpose::STANDARD,
                [b'C', 0, b':'],
            ),
        };
        assert_eq!(win_odd.validate().unwrap_err().code(), "identity_invalid");
    }

    #[test]
    fn registry_document_rejects_duplicate_ids_and_active_locator_or_object_collisions() {
        let epoch = "00000000000000000000000000000000".to_string();
        let reg1 = RepositoryRegistration {
            schema_version: SCHEMA_VERSION_V1,
            registry_epoch: epoch.clone(),
            repository_id: "repo-11111111111111111111111111111111".into(),
            canonical_common_directory: PathIdentity::from_unix_bytes(b"/a/.git").unwrap(),
            common_directory_object: DirectoryObjectIdentity::new("unix", 1, "1", "100").unwrap(),
            state: RegistrationState::Active,
        };
        let mut dup_id = reg1.clone();
        dup_id.canonical_common_directory = PathIdentity::from_unix_bytes(b"/b/.git").unwrap();
        dup_id.common_directory_object =
            DirectoryObjectIdentity::new("unix", 1, "1", "200").unwrap();
        let doc_dup_id = RegistryDocument {
            schema_version: SCHEMA_VERSION_V1,
            registry_epoch: epoch.clone(),
            registrations: vec![reg1.clone(), dup_id],
        };
        assert_eq!(
            doc_dup_id.validate_and_encode().unwrap_err().code(),
            "identity_ambiguous"
        );

        // Two active records sharing the same object at different locators -> ambiguous
        let dup_obj = RepositoryRegistration {
            schema_version: SCHEMA_VERSION_V1,
            registry_epoch: epoch.clone(),
            repository_id: "repo-22222222222222222222222222222222".into(),
            canonical_common_directory: PathIdentity::from_unix_bytes(b"/moved/.git").unwrap(),
            common_directory_object: reg1.common_directory_object.clone(),
            state: RegistrationState::Active,
        };
        let doc_dup_obj = RegistryDocument {
            schema_version: SCHEMA_VERSION_V1,
            registry_epoch: epoch.clone(),
            registrations: vec![reg1.clone(), dup_obj],
        };
        assert_eq!(
            doc_dup_obj.validate_and_encode().unwrap_err().code(),
            "identity_ambiguous"
        );

        // One retired + one active at the same locator/object is legal (e.g. move away/back with new ID)
        let mut retired = reg1.clone();
        retired.state = RegistrationState::Retired;
        let replacement = RepositoryRegistration {
            schema_version: SCHEMA_VERSION_V1,
            registry_epoch: epoch.clone(),
            repository_id: "repo-33333333333333333333333333333333".into(),
            canonical_common_directory: reg1.canonical_common_directory.clone(),
            common_directory_object: reg1.common_directory_object.clone(),
            state: RegistrationState::Active,
        };
        let valid_doc = RegistryDocument {
            schema_version: SCHEMA_VERSION_V1,
            registry_epoch: epoch,
            registrations: vec![retired, replacement],
        };
        valid_doc.validate_and_encode().unwrap();
    }
}
