//! Local Git repository identity substrate (ADR 0080, #810).
//!
//! This module is crate-internal and provides the local repository identity
//! records, handle-backed platform primitives, explicit-CWD Git discovery, and
//! bounded installation-local registry. It registers no HTTP routes and enables
//! no orchestration or ordinary-session runtime behavior; consumer integration
//! remains separately gated under #610 and #740–#742.

pub(crate) mod discovery;
pub(crate) mod platform;
pub(crate) mod records;
pub(crate) mod store;

use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::time::Duration;

pub(crate) const MAX_NATIVE_PATH_BYTES: usize = 4_096;
pub(crate) const MAX_OBJECT_FIELD_BYTES: usize = 128;
pub(crate) const MAX_SAFE_JSON_INTEGER: u64 = 9_007_199_254_740_991;
#[allow(dead_code)]
pub(crate) const REGISTRY_LOCK_TIMEOUT: Duration = Duration::from_secs(2);
/// Maximum budget for one discovery or revalidation attempt (ADR 0080).
/// `discover_worktree` and `revalidate` check elapsed time against this bound;
/// blocking `libgit2` calls still require caller/worker isolation under #610.
pub(crate) const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum PathEncoding {
    #[serde(rename = "unix-bytes")]
    UnixBytes,
    #[serde(rename = "windows-utf16le")]
    WindowsUtf16Le,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PathIdentity {
    pub(crate) encoding: PathEncoding,
    pub(crate) base64: String,
}

impl PathIdentity {
    #[cfg(any(target_os = "macos", target_os = "linux", test))]
    pub(crate) fn from_unix_bytes(bytes: &[u8]) -> Result<Self, RepositoryIdentityError> {
        if bytes.is_empty() || bytes.len() > MAX_NATIVE_PATH_BYTES {
            return Err(RepositoryIdentityError::Invalid {
                reason: format!(
                    "canonical Unix path length {} is outside 1..={MAX_NATIVE_PATH_BYTES}",
                    bytes.len()
                ),
            });
        }
        if bytes[0] != b'/' || bytes.contains(&0) {
            return Err(RepositoryIdentityError::Invalid {
                reason: "canonical Unix path must be absolute and contain no NUL bytes".into(),
            });
        }
        let identity = Self {
            encoding: PathEncoding::UnixBytes,
            base64: STANDARD.encode(bytes),
        };
        identity.validate()?;
        Ok(identity)
    }

    #[allow(dead_code)]
    pub(crate) fn validate(&self) -> Result<(), RepositoryIdentityError> {
        let max_encoded = MAX_NATIVE_PATH_BYTES.div_ceil(3) * 4;
        if self.base64.is_empty() || self.base64.len() > max_encoded {
            return Err(RepositoryIdentityError::Invalid {
                reason: "encoded path identity length is out of bounds".into(),
            });
        }
        let decoded =
            STANDARD
                .decode(&self.base64)
                .map_err(|_| RepositoryIdentityError::Invalid {
                    reason: "path identity base64 is invalid".into(),
                })?;
        if STANDARD.encode(&decoded) != self.base64
            || decoded.is_empty()
            || decoded.len() > MAX_NATIVE_PATH_BYTES
        {
            return Err(RepositoryIdentityError::Invalid {
                reason:
                    "path identity base64 must use canonical standard padding within 4096 bytes"
                        .into(),
            });
        }
        match self.encoding {
            PathEncoding::UnixBytes => {
                if decoded[0] != b'/' || decoded.contains(&0) {
                    return Err(RepositoryIdentityError::Invalid {
                        reason: "unix-bytes path must start with '/' and contain no NUL bytes"
                            .into(),
                    });
                }
            }
            PathEncoding::WindowsUtf16Le => {
                if decoded.len() % 2 != 0 {
                    return Err(RepositoryIdentityError::Invalid {
                        reason: "windows-utf16le path byte length must be even".into(),
                    });
                }
                let units: Vec<u16> = decoded
                    .chunks_exact(2)
                    .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                    .collect();
                let is_drive = units.len() >= 3
                    && ((b'A' as u16..=b'Z' as u16).contains(&units[0])
                        || (b'a' as u16..=b'z' as u16).contains(&units[0]))
                    && units[1] == b':' as u16
                    && units[2] == b'\\' as u16;
                let is_unc = units.starts_with(&[b'\\' as u16, b'\\' as u16])
                    && units[2..]
                        .iter()
                        .position(|unit| *unit == b'\\' as u16)
                        .is_some_and(|idx| {
                            idx > 0 && units.get(idx + 3).is_some_and(|next| *next != b'\\' as u16)
                        });
                if units.contains(&0) || (!is_drive && !is_unc) {
                    return Err(RepositoryIdentityError::Invalid {
                        reason:
                            "windows-utf16le path must be an absolute drive or UNC path without NUL"
                                .into(),
                    });
                }
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct DirectoryObjectIdentity {
    pub(crate) platform: String,
    pub(crate) mechanism_version: u64,
    pub(crate) volume_id: String,
    pub(crate) file_id: String,
}

impl DirectoryObjectIdentity {
    #[cfg(any(target_os = "macos", target_os = "linux", test))]
    pub(crate) fn new(
        platform: impl Into<String>,
        mechanism_version: u64,
        volume_id: impl Into<String>,
        file_id: impl Into<String>,
    ) -> Result<Self, RepositoryIdentityError> {
        let identity = Self {
            platform: platform.into(),
            mechanism_version,
            volume_id: volume_id.into(),
            file_id: file_id.into(),
        };
        identity.validate()?;
        Ok(identity)
    }

    #[allow(dead_code)]
    pub(crate) fn validate(&self) -> Result<(), RepositoryIdentityError> {
        if !(1..=MAX_SAFE_JSON_INTEGER).contains(&self.mechanism_version) {
            return Err(RepositoryIdentityError::Invalid {
                reason: "directory object mechanismVersion is out of bounds".into(),
            });
        }
        for (name, value) in [
            ("platform", self.platform.as_str()),
            ("volumeId", self.volume_id.as_str()),
            ("fileId", self.file_id.as_str()),
        ] {
            if value.is_empty()
                || value.len() > MAX_OBJECT_FIELD_BYTES
                || !value.bytes().all(|b| (0x20..=0x7E).contains(&b))
            {
                return Err(RepositoryIdentityError::Invalid {
                    reason: format!(
                        "directory object field {name} must be 1..={MAX_OBJECT_FIELD_BYTES} printable ASCII bytes"
                    ),
                });
            }
        }
        Ok(())
    }
}

#[derive(Debug)]
#[allow(dead_code)]
pub(crate) enum RepositoryIdentityError {
    Unsupported {
        reason: String,
    },
    Invalid {
        reason: String,
    },
    Io {
        operation: &'static str,
        source: std::io::Error,
    },
    LockTimeout {
        timeout: Duration,
    },
    Unregistered {
        reason: String,
    },
    Ambiguous {
        reason: String,
    },
    Drift {
        reason: String,
        existing_binding: Option<Box<records::RepositoryBinding>>,
    },
    Retired {
        reason: String,
        binding: Box<records::RepositoryBinding>,
    },
    CapacityExceeded {
        reason: String,
    },
    Corrupt {
        reason: String,
    },
}

#[allow(dead_code)]
impl RepositoryIdentityError {
    pub(crate) fn code(&self) -> &'static str {
        match self {
            Self::Unsupported { .. } => "identity_unsupported",
            Self::Invalid { .. } => "identity_invalid",
            Self::Io { .. } => "identity_io",
            Self::LockTimeout { .. } => "identity_lock_timeout",
            Self::Unregistered { .. } => "identity_unregistered",
            Self::Ambiguous { .. } => "identity_ambiguous",
            Self::Drift { .. } => "identity_drift",
            Self::Retired { .. } => "identity_retired",
            Self::CapacityExceeded { .. } => "identity_capacity_exceeded",
            Self::Corrupt { .. } => "identity_corrupt",
        }
    }
}

impl fmt::Display for RepositoryIdentityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported { reason } => write!(f, "identity_unsupported: {reason}"),
            Self::Invalid { reason } => write!(f, "identity_invalid: {reason}"),
            Self::Io { operation, source } => write!(f, "identity_io ({operation}): {source}"),
            Self::LockTimeout { timeout } => write!(
                f,
                "identity_lock_timeout: failed to acquire retained registry lock within {} ms",
                timeout.as_millis()
            ),
            Self::Unregistered { reason } => write!(f, "identity_unregistered: {reason}"),
            Self::Ambiguous { reason } => write!(f, "identity_ambiguous: {reason}"),
            Self::Drift { reason, .. } => write!(f, "identity_drift: {reason}"),
            Self::Retired { reason, .. } => write!(f, "identity_retired: {reason}"),
            Self::CapacityExceeded { reason } => {
                write!(f, "identity_capacity_exceeded: {reason}")
            }
            Self::Corrupt { reason } => write!(f, "identity_corrupt: {reason}"),
        }
    }
}

impl std::error::Error for RepositoryIdentityError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}
