//! Dormant parent-only startup intent and supplied reply correlation.
//! No method dispatch, process, native-origin proof or launch authority.
use super::{
    codex_preview::CodexRolePreview, wire, Result, RootBootstrapError,
    ValidatedUnverifiedRootBootstrap,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};

/// One in-memory transaction. No durable replay or process ownership claim.
/// Retained source bytes bind the intent, not current filesystem identity.
pub(in crate::taskmaster) struct CodexParentStartup {
    preview: CodexRolePreview,
    cwd: String,
    request_id: u64,
}

impl CodexParentStartup {
    pub(in crate::taskmaster) fn prepare(
        root: &ValidatedUnverifiedRootBootstrap,
        request_id: u64,
    ) -> Result<Self> {
        wire::ensure(
            (1..=9_007_199_254_740_991).contains(&request_id),
            "codex startup request id",
        )?;
        let preview = CodexRolePreview::from_root(root)?;
        let b: Value = serde_json::from_slice(root.canonical_bytes())
            .map_err(|_| RootBootstrapError("codex startup root bytes"))?;
        let path = &b["sourceWorktreeBinding"]["canonicalRoot"];
        wire::ensure(
            path["encoding"] == "unix-bytes",
            "codex startup path encoding",
        )?;
        let bytes = STANDARD
            .decode(wire::s(&path["base64"])?)
            .map_err(|_| RootBootstrapError("codex startup path encoding"))?;
        let cwd =
            String::from_utf8(bytes).map_err(|_| RootBootstrapError("codex startup path UTF-8"))?;
        Ok(Self {
            preview,
            cwd,
            request_id,
        })
    }

    pub(in crate::taskmaster) fn request_id(&self) -> u64 {
        self.request_id
    }

    /// Intended pinned ThreadStartParams subset, not a sendable command or
    /// authorization. A future approved transport owns any actual dispatch.
    pub(in crate::taskmaster) fn request_params(&self) -> Value {
        let settings = &self.preview.expected_projection()["nativeSettings"];
        json!({
            "approvalPolicy": settings["approvalPolicy"],
            "sandbox": settings["sandbox"],
            "model": settings["model"],
            "cwd": self.cwd,
            "developerInstructions": self.preview.rendered_instructions(),
        })
    }

    /// Consume this specific intent once. The caller supplies a closed
    /// nonsecret projection, not a full native response. Equality does not
    /// establish that it came from an owned process or that instructions and
    /// native catalog were delivered. No raw reply or instructions survive.
    pub(in crate::taskmaster) fn finish(
        self,
        reply: &Value,
    ) -> Result<UnverifiedParentStartupObservation> {
        wire::exact(reply, "id sourceBinding startup cwd thread")?;
        wire::ensure(
            reply["id"].as_u64() == Some(self.request_id),
            "codex startup reply id",
        )?;
        let source = &self.preview.expected_projection()["sourceBinding"];
        wire::ensure(
            &reply["sourceBinding"] == source,
            "codex startup source drift",
        )?;
        self.preview.check_startup_metadata(&reply["startup"])?;
        let thread = &reply["thread"];
        wire::exact(
            thread,
            "id sessionId cliVersion cwd parentThreadId forkedFromId turns",
        )?;
        wire::ensure(
            reply["cwd"] == self.cwd && thread["cwd"] == self.cwd,
            "codex startup cwd drift",
        )?;
        wire::ensure(
            thread["cliVersion"] == source["harness"]["toolVersion"],
            "codex startup version drift",
        )?;
        wire::ensure(
            thread["parentThreadId"].is_null()
                && thread["forkedFromId"].is_null()
                && thread["turns"] == json!([]),
            "codex startup root shape",
        )?;
        Ok(UnverifiedParentStartupObservation {
            thread_id: wire::id(&thread["id"])?.to_owned(),
            session_id: wire::id(&thread["sessionId"])?.to_owned(),
            bootstrap_digest: wire::s(&source["bootstrapDigest"])?.to_owned(),
            request_id: self.request_id,
        })
    }
}

/// Fixed unverified result only; not a persisted receipt or authority token.
pub(in crate::taskmaster) struct UnverifiedParentStartupObservation {
    thread_id: String,
    session_id: String,
    bootstrap_digest: String,
    request_id: u64,
}

impl UnverifiedParentStartupObservation {
    pub(in crate::taskmaster) fn thread_id(&self) -> &str {
        &self.thread_id
    }
    pub(in crate::taskmaster) fn session_id(&self) -> &str {
        &self.session_id
    }
    pub(in crate::taskmaster) fn bootstrap_digest(&self) -> &str {
        &self.bootstrap_digest
    }
    pub(in crate::taskmaster) fn request_id(&self) -> u64 {
        self.request_id
    }
    pub(in crate::taskmaster) fn classification(&self) -> &'static str {
        "unverified-parent-startup-match-only"
    }
}
