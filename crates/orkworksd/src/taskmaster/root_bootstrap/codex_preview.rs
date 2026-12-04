//! Dormant Codex role-configuration preview; no native request, launch or eligibility.
use super::{wire, Result, RootBootstrapError, ValidatedUnverifiedRootBootstrap};
use serde_json::{json, Value};

/// A candidate projection only. A matching observation cannot establish native
/// origin, completeness, effective enforcement, or verified role eligibility.
/// Deliberately not serializable as a native request or executable descriptor.
pub(in crate::taskmaster) struct CodexRolePreview {
    instructions: String,
    expected: Value,
}

impl CodexRolePreview {
    pub(in crate::taskmaster) fn from_root(
        root: &ValidatedUnverifiedRootBootstrap,
    ) -> Result<Self> {
        let b: Value = serde_json::from_slice(root.canonical_bytes())
            .map_err(|_| RootBootstrapError("codex preview root bytes"))?;
        let harness = &b["harness"];
        wire::ensure(
            harness["harnessId"] == "codex"
                && harness["adapterId"] == "codex-orchestrator-preview"
                && harness["adapterVersion"] == "1"
                && harness["toolVersion"] == "0.173.0"
                && harness["platform"]["os"] == "macos"
                && harness["platform"]["architecture"] == "arm64"
                && harness["executableIdentity"]["kind"] == "direct"
                && harness["instructionMechanism"] == "startup-context",
            "codex preview identity",
        )?;
        let model = &b["model"];
        wire::ensure(model["mode"] == "pinned", "codex preview model policy")?;
        // The retained validator already binds the six logical actions to the
        // exact run and rejects arbitrary paths, shell, connectors and tools.
        // This narrower preview also excludes result tools and output declarations.
        let requested = &b["permissions"]["requested"];
        wire::ensure(
            requested == &b["permissions"]["effective"]
                && requested["tools"]
                    .as_array()
                    .is_some_and(|tools| tools.len() == 6)
                && b["outputContract"]["declarations"] == json!([]),
            "codex preview profile",
        )?;
        let instructions = wire::s(&b["renderedInstructions"])?.to_owned();
        // These are proposed ThreadStartParams field values, not an actual RPC.
        // Read-only and never do not imply absence of native shell/network tools.
        // Coordination IDs below describe the logical contract, not an installed
        // native catalog; the additional-tools restriction is intended only.
        let expected = json!({
            "sourceBinding": {
                "bootstrapDigest": root.bootstrap_digest(),
                "harness": harness,
                "model": model,
            },
            "nativeSettings": {
                "approvalPolicy": "never",
                "sandbox": "read-only",
                "model": model["modelId"],
                "developerInstructionsDigest": b["renderedInstructionsDigest"],
            },
            "coordinationActionIds": requested["tools"],
            "additionalNativeTools": [],
        });
        Ok(Self {
            instructions,
            expected,
        })
    }

    pub(in crate::taskmaster) fn rendered_instructions(&self) -> &str {
        &self.instructions
    }

    pub(in crate::taskmaster) fn expected_projection(&self) -> &Value {
        &self.expected
    }

    /// Equality of an explicitly normalized, supplied projection only. This is
    /// not a parser of native wire data or an authenticated observation receipt.
    pub(in crate::taskmaster) fn check_projection(&self, observed: &Value) -> Result<()> {
        wire::ensure(observed == &self.expected, "codex preview projection drift")
    }

    /// Compare only a caller-projected subset of the pinned native startup
    /// response, exact supplied instruction bytes and logical catalog. No raw
    /// response parsing, native-origin proof, collection or eligibility update.
    pub(in crate::taskmaster) fn check_supplied_observation(
        &self,
        source_binding: &Value,
        startup: &Value,
        instructions: &str,
        catalog: &Value,
    ) -> Result<()> {
        wire::ensure(
            source_binding == &self.expected["sourceBinding"],
            "codex preview source drift",
        )?;
        self.check_startup_metadata(startup)?;
        wire::ensure(
            instructions == self.instructions,
            "codex preview instruction drift",
        )?;
        wire::exact(catalog, "coordinationActionIds additionalNativeTools")?;
        wire::ensure(
            catalog["coordinationActionIds"] == self.expected["coordinationActionIds"]
                && catalog["additionalNativeTools"] == self.expected["additionalNativeTools"],
            "codex preview catalog drift",
        )
    }

    /// Closed supplied startup metadata only; does not prove native origin.
    pub(super) fn check_startup_metadata(&self, startup: &Value) -> Result<()> {
        wire::exact(startup, "approvalPolicy sandbox model")?;
        wire::exact(&startup["sandbox"], "type networkAccess")?;
        let settings = &self.expected["nativeSettings"];
        // ThreadStartResponse returns a legacy policy object, not the request
        // string. Do not infer the default network flag or profile enforcement.
        wire::ensure(
            startup["approvalPolicy"] == settings["approvalPolicy"]
                && startup["model"] == settings["model"]
                && startup["sandbox"]["type"] == "readOnly"
                && startup["sandbox"]["networkAccess"] == false,
            "codex preview startup drift",
        )
    }

    pub(in crate::taskmaster) fn classification(&self) -> &'static str {
        "unverified-configuration-preview-only"
    }
}

impl std::fmt::Debug for CodexRolePreview {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CodexRolePreview")
            .field("classification", &self.classification())
            .finish_non_exhaustive()
    }
}
