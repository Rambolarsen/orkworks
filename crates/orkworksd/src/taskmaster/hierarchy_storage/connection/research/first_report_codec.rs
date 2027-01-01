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

#[derive(PartialEq)]
pub(super) struct Binding {
    origin: Value,
    pub(super) task_version: u32,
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
        if self.head.len() > 512 || self.receipt_key.len().checked_add(self.receipt.len())? > 2048 {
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
        let accepted = acceptance(stream, &report, task_version.into(), &Value::Null, origin)?;
        if self.head != canonical(&accepted.head).ok()?
            || self.receipt != canonical(&accepted.receipt).ok()?
        {
            return None;
        }
        Some(Binding {
            origin: origin.clone(),
            task_version,
            source: reports::evidence_source(&report, &stream["workspaceId"]).ok()?,
            request: accepted.request,
            response: canonical(&accepted.receipt["response"]).ok()?,
        })
    }
}

pub(super) struct Acceptance {
    pub(super) head: Value,
    pub(super) receipt: Value,
    pub(super) request: Vec<u8>,
}

// Reconstruct the closed v1 registry fields from a descriptor and its
// predecessor. A historical counter alone cannot prove the original CAS.
pub(super) fn acceptance(
    stream: &Value,
    report: &Value,
    counter: u64,
    previous: &Value,
    origin: &Value,
) -> Option<Acceptance> {
    if !(1..=2_147_483_647).contains(&counter) {
        return None;
    }
    let (operation, task, run) = match report["author"]["kind"].as_str()? {
        "child" => ("submitResearchReport", Some(counter), None),
        "user" if !previous.is_null() => ("correctResearchReport", None, Some(counter)),
        _ => return None,
    };
    let head = json!({"reportId":report["reportId"],"reportVersion":report["reportVersion"],
        "contentDigest":report["contentDigest"]});
    let mut receipt = json!({
        "schemaVersion":1,"operation":operation,"expectedTaskVersion":task,
        "expectedRunVersion":run,"expectedReportHead":previous
    });
    let mut request = receipt.clone();
    request["stream"] = stream.clone();
    request["report"] = report.clone();
    let bytes = canonical(&request).ok()?;
    if bytes.len() > 32768 {
        return None;
    }
    receipt["requestDigest"] = json!(domain("orkworks.research-report-request.v1", &request).ok()?);
    receipt["response"] = json!({"schemaVersion":1,"acceptedHead":head});
    receipt["lastCommit"] = origin.clone();
    Some(Acceptance {
        head: json!({"schemaVersion":1,"head":head,"lastCommit":origin}),
        receipt,
        request: bytes,
    })
}

#[cfg(test)]
#[path = "first_report_codec_tests.rs"]
mod tests;
