use serde::Serialize;

pub(crate) mod advice_protocol;
pub(crate) mod api_auth;
pub(crate) mod harness_handlers;
pub(crate) mod inference_trust_handlers;
pub(crate) mod integration_handlers;
pub(crate) mod peon_capture_handlers;
pub(crate) mod privacy_authority_handlers;
pub(crate) mod provider_handlers;
pub(crate) mod quota_handlers;
pub(crate) mod retention_handlers;
pub(crate) mod session_handlers;
#[allow(dead_code)] // Route selection follows the qualified storage cutover.
pub(crate) mod session_history_handlers;
#[cfg(test)]
mod session_history_tests;
#[allow(dead_code)] // Route selection follows the qualified storage cutover.
pub(crate) mod session_live_handlers;
#[cfg(test)]
mod session_live_tests;
#[allow(dead_code)] // Route selection follows the qualified storage cutover.
pub(crate) mod session_read_protocol;
pub(crate) mod taskmaster_handlers;
pub(crate) mod taskmaster_settings_handlers;
pub(crate) mod workflow_observation_handlers;

#[derive(Serialize)]
pub(crate) struct ErrorResponse {
    pub(crate) error: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BoundedJsonError {
    TooLarge,
    InvalidJson,
}

/// Deserializes a single JSON value from `bytes` after enforcing `max_bytes`
/// and rejecting trailing non-whitespace bytes.
pub(crate) fn parse_bounded_json<T: serde::de::DeserializeOwned>(
    bytes: &[u8],
    max_bytes: usize,
) -> Result<T, BoundedJsonError> {
    if bytes.len() > max_bytes {
        return Err(BoundedJsonError::TooLarge);
    }
    let mut deserializer = serde_json::Deserializer::from_slice(bytes);
    let value = T::deserialize(&mut deserializer).map_err(|_| BoundedJsonError::InvalidJson)?;
    deserializer
        .end()
        .map_err(|_| BoundedJsonError::InvalidJson)?;
    Ok(value)
}

pub(crate) mod brain_analysis_handlers;
pub(crate) mod branch_documents_handlers;
pub(crate) mod session_metadata_handlers;

pub(crate) mod git_changes_handlers;
pub(crate) mod input_fence_diagnostics_handlers;
pub(crate) mod session_attention_override_handlers;
pub(crate) mod session_title_handlers;
pub(crate) mod startup_diagnostics_handlers;

#[cfg(test)]
mod bounded_json_tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Debug, Deserialize, PartialEq, Eq)]
    #[serde(deny_unknown_fields)]
    struct Sample {
        value: String,
    }

    #[test]
    fn parse_bounded_json_enforces_size_and_trailing_tokens() {
        assert_eq!(
            parse_bounded_json::<Sample>(br#"{"value":"ok"}"#, 64),
            Ok(Sample { value: "ok".into() })
        );
        assert_eq!(
            parse_bounded_json::<Sample>(br#"{"value":"ok"}"#, 8),
            Err(BoundedJsonError::TooLarge)
        );
        assert_eq!(
            parse_bounded_json::<Sample>(br#"{"value":"ok"} {}"#, 64),
            Err(BoundedJsonError::InvalidJson)
        );
    }
}

#[cfg(all(
    windows,
    target_arch = "x86_64",
    feature = "windows-brain-qualification"
))]
pub(crate) mod brain_lifecycle_qualification;
