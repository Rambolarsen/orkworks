//! Original version-one rows supplied together at publication. A match proves
//! byte consistency only. The reader must prove origin, history and membership.
use crate::taskmaster::child_sources::{
    reports,
    wire::{commit, domain},
};
use crate::taskmaster::root_bootstrap::wire::{canonical, decode};
use serde_json::{json, Value};

pub(super) mod input;
pub(super) mod publication;
pub(super) mod registry;
pub(super) mod snapshots;

pub(super) struct StoredReport<'a> {
    pub(super) descriptor: &'a [u8],
    pub(super) head_key: &'a [u8],
    pub(super) head: &'a [u8],
    pub(super) receipt_key: &'a [u8],
    pub(super) receipt: &'a [u8],
}

pub(super) struct Binding {
    origin: Value,
    pub(super) source: Value,
    pub(super) request: Vec<u8>,
    pub(super) response: Vec<u8>,
}

impl StoredReport<'_> {
    // Supply the original task version and commit, even after a correction.
    pub(super) fn bind(
        &self,
        profile: &Value,
        task_version: u32,
        origin: &Value,
    ) -> Option<Binding> {
        if self.head.len() > 512
            || self.receipt_key.len().checked_add(self.receipt.len())? > 2048
            || !(1..=2_147_483_647).contains(&task_version)
        {
            return None;
        }
        commit(origin).ok()?;
        let report = decode(self.descriptor, 32768).ok()?;
        reports::validate_descriptor(&report, profile).ok()?;
        let stream = &profile["stream"];
        if report["reportVersion"] != 1
            || report["author"]["kind"] != "child"
            || self.head_key != canonical(stream).ok()?
            || self.receipt_key != canonical(&json!({"stream":stream,"reportVersion":1})).ok()?
        {
            return None;
        }
        let head = json!({
            "reportId": report["reportId"], "reportVersion": 1, "contentDigest": report["contentDigest"]
        });
        if self.head
            != canonical(&json!({"schemaVersion":1,"head":head,"lastCommit":origin})).ok()?
        {
            return None;
        }

        // Derive both closed values from the same submission fields. Never
        // trust a stored request digest or a detached response as input.
        let mut request = json!({
            "schemaVersion":1, "operation":"submitResearchReport", "expectedTaskVersion":task_version,
            "expectedRunVersion":null, "expectedReportHead":null
        });
        let mut receipt = request.clone();
        request["stream"] = stream.clone();
        request["report"] = report;
        let bytes = canonical(&request).ok()?;
        if bytes.len() > 32768 {
            return None;
        }
        receipt["requestDigest"] =
            json!(domain("orkworks.research-report-request.v1", &request).ok()?);
        receipt["response"] = json!({"schemaVersion":1,"acceptedHead":head});
        receipt["lastCommit"] = origin.clone();
        if self.receipt != canonical(&receipt).ok()? {
            return None;
        }
        Some(Binding {
            origin: origin.clone(),
            source: reports::evidence_source(&request["report"], &stream["workspaceId"]).ok()?,
            request: bytes,
            response: canonical(&receipt["response"]).ok()?,
        })
    }
}

#[cfg(test)]
#[path = "first_report_codec_tests.rs"]
mod tests;
