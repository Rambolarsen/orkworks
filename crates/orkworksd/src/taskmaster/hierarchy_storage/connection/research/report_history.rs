//! Resolve the supplied v1 registry at H. The stored compact head fixes
//! the complete prefix. Never choose a version from the surviving objects.
use super::super::super::super::first_report_codec::acceptance;
use super::super::stream::stream_key;
use super::{
    canonical, report_identity, sequence, traverse, BTreeMap, Budget, Origins, ReportRows, Value,
    View,
};
use crate::taskmaster::{
    child_sources::reports,
    root_bootstrap::wire::{decode, exact, number},
};
use serde_json::json;
use std::collections::HashMap;

#[derive(Default)]
struct Stream {
    head: Option<Value>,
    objects: BTreeMap<u64, (Value, Value)>,
    receipts: BTreeMap<u64, Value>,
}

pub(super) fn resolve(
    ranges: &ReportRows,
    view: &View,
    origins: &mut Origins,
    budget: &mut Budget,
) -> Option<Vec<Value>> {
    let tables = ["objects", "report_heads", "report_receipts"];
    if ranges.len() != tables.len() {
        return None;
    }
    let mut streams = HashMap::<Value, Stream>::new();
    for table in tables {
        traverse(ranges.get(table)?, view, budget, |(key, value), b| {
            let size = key.len().checked_add(value.len())?;
            if size > 2 * 1024 * 1024
                || (table == "report_receipts" && size > 2048)
                || (table == "report_heads" && value.len() > 512)
            {
                return None;
            }
            b.charge(size)?;
            let key = decode(key, size).ok()?;
            let value = decode(value, size).ok()?;
            let identity = report_identity(table, &key)?;
            if identity["workspaceId"] != view.workspace {
                return None;
            }
            b.json(identity)?;
            let stream = streams.entry(stream_key(identity)).or_default();
            let fresh = match table {
                "objects" => {
                    let version = identity["reportVersion"].as_u64()?;
                    stream.objects.insert(version, (key, value)).is_none()
                }
                "report_heads" => stream.head.replace(value).is_none(),
                "report_receipts" => {
                    let version = key["reportVersion"].as_u64()?;
                    stream.receipts.insert(version, value).is_none()
                }
                _ => return None,
            };
            fresh.then_some(())
        })?;
    }

    let mut links = Vec::new();
    for (key, stream) in streams {
        stream.resolve(&key, origins, &mut links, budget)?;
    }
    Some(links)
}

impl Stream {
    fn resolve(
        mut self,
        stream: &Value,
        origins: &mut Origins,
        links: &mut Vec<Value>,
        budget: &mut Budget,
    ) -> Option<()> {
        let head = self.head?;
        let count = number(&head["head"]["reportVersion"], 1, 8).ok()?;
        if self.objects.len() != count as usize || self.receipts.len() != count as usize {
            return None;
        }
        let mut previous = &Value::Null;
        let mut prior_head = Value::Null;
        let mut prior_bytes = 0;
        // The initialization commit cannot publish a report.
        let mut last = 1;
        for version in 1..=count {
            let (key, object) = self.objects.get(&version)?;
            let receipt = self.receipts.remove(&version)?;
            exact(object, "body digest lastCommit").ok()?;
            let report = &object["body"];
            let identity = &key["identity"];
            let link = &object["lastCommit"];
            let seq = sequence(link)?;
            // Custody validates each descriptor against its original source
            // profile. Here it must name this exact object and stream.
            if seq <= last
                || object["digest"] != report["contentDigest"]
                || reports::evidence_source(report, &stream["workspaceId"]).ok()?["reportIdentity"]
                    != *identity
                || report["reportId"] != head["head"]["reportId"]
            {
                return None;
            }
            let counter = match report["author"]["kind"].as_str()? {
                "child" => receipt["expectedTaskVersion"].as_u64()?,
                "user" => {
                    if ["sidecarGeneration", "launchGeneration"]
                        .iter()
                        .any(|k| report[*k] != previous[*k])
                    {
                        return None;
                    }
                    receipt["expectedRunVersion"].as_u64()?
                }
                _ => return None,
            };
            if version > 1 && previous["questionIds"] != report["questionIds"] {
                return None;
            }
            let accepted = acceptance(stream, report, counter, &prior_head, link)?;
            budget.charge(accepted.request.len())?;
            if accepted.receipt != receipt
                || canonical(&accepted.head).ok()?.len() > 512
                || (version == count && accepted.head != head)
            {
                return None;
            }
            previous = report;
            prior_head = accepted.head["head"].clone();
            last = seq;
            budget.json(link)?;
            links.push(link.clone());
            let object_bytes = origins.record("objects", key, object.clone(), seq, budget)?;
            let head_bytes = origins.record("report_heads", stream, accepted.head, seq, budget)?;
            let receipt_key = json!({"stream":stream,"reportVersion":version});
            let receipt_bytes =
                origins.record("report_receipts", &receipt_key, receipt, seq, budget)?;
            // Only the head is replaced. Every object and receipt remains
            // charged even when the next version displaces this head.
            let delta = object_bytes
                .checked_add(head_bytes)?
                .checked_add(receipt_bytes)?
                .checked_sub(prior_bytes)?;
            origins.charge(seq, super::Debit::Report(stream), delta, budget)?;
            prior_bytes = head_bytes;
        }
        Some(())
    }
}
