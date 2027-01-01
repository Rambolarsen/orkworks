//! Reconstruct each result and reviewer stream in original commit order.
//! A stored target is evidence to compare, never a way to select revisions.
use super::{super::CustodyRow, sequence, BTreeMap, Budget, Origins, Value};
use crate::taskmaster::root_bootstrap::wire::text;
use serde_json::json;
use std::collections::{HashMap, HashSet};

type Candidates<'a> = HashMap<(&'a Value, &'a Value), &'a CustodyRow>;

fn subject(id: &Value) -> (&Value, &Value, &Value) {
    (
        &id["assignmentIdentity"],
        &id["resultRevision"],
        &id["resultDigest"],
    )
}

pub(super) fn record(
    origins: &mut Origins,
    rows: &[CustodyRow],
    budget: &mut Budget,
) -> Option<()> {
    let mut heads: HashMap<_, _> = rows
        .iter()
        .filter(|r| r.table == "heads")
        .map(|r| (&r.key, r))
        .collect();
    let mut streams = HashMap::<Value, BTreeMap<u64, &CustodyRow>>::new();
    let mut candidates = Candidates::new();
    // The physical scan is in key order. Resolve against all immutable
    // versions, including those displaced from the head by a later result.
    let mut results = HashMap::new();
    for row in rows
        .iter()
        .filter(|r| r.table == "objects" && r.key["kind"] == "assignment-result")
    {
        let id = subject(&row.key["identity"]);
        if results.insert(id, (sequence(&row.origin)?, None)).is_some() {
            return None;
        }
    }
    for row in rows.iter().filter(|r| r.table == "objects") {
        let at = sequence(&row.origin)?;
        budget.json(&row.committed)?;
        origins.record_body("objects", &row.key, row.committed.clone(), at, budget)?;
        let id = &row.key["identity"];
        if row.key["kind"] == "assignment-evidence-source" {
            continue;
        }
        // Candidates, results and evaluations charge the subject's body
        // once, regardless of who wrote it or which head is current.
        let body = &row.committed["body"];
        budget.json(body)?;
        let size = super::super::super::super::recount::record_bytes(body)?;
        origins.charge(
            at,
            super::Debit::Record(&body["assignmentIdentity"]),
            size,
            budget,
        )?;
        let key = match row.key["kind"].as_str()? {
            "assignment-result-candidate" => {
                // Proposals are immutable objects without a head.
                let reference = (&id["assignmentIdentity"], &id["candidateDigest"]);
                if candidates.insert(reference, row).is_some() {
                    return None;
                }
                continue;
            }
            "assignment-result" => {
                json!({"kind":"assignment-result","identity":id["assignmentIdentity"]})
            }
            "assignment-evaluation" => {
                let (inserted, user) = results.get_mut(&subject(id))?;
                // An additional user stream requires the first one's
                // invalidation. No disposition object is admitted here.
                let reviewer = &id["reviewerIdentity"];
                if *inserted >= at || *user.get_or_insert(reviewer) != reviewer {
                    return None;
                }
                json!({"kind":"assignment-evaluation","identity":{
                    "assignmentIdentity":id["assignmentIdentity"],"resultRevision":id["resultRevision"],
                    "resultDigest":id["resultDigest"],"reviewerIdentity":id["reviewerIdentity"]}})
            }
            _ => return None,
        };
        budget.json(&key)?;
        if streams.entry(key).or_default().insert(at, row).is_some() {
            return None;
        }
    }
    for (key, versions) in streams {
        replay(
            origins,
            heads.remove(&key)?,
            versions,
            &mut candidates,
            budget,
        )?;
    }
    // Open or rejected candidates need a separate disposition owner.
    (heads.is_empty() && candidates.is_empty()).then_some(())
}

fn replay<'a>(
    origins: &mut Origins,
    head: &CustodyRow,
    versions: BTreeMap<u64, &'a CustodyRow>,
    candidates: &mut Candidates<'a>,
    budget: &mut Budget,
) -> Option<()> {
    let evaluation = head.key["kind"] == "assignment-evaluation";
    let (revision, digest) = if evaluation {
        ("evaluationRevision", "evaluationDigest")
    } else {
        ("resultRevision", "resultDigest")
    };
    let mut prior = json!({"kind":"no-head"});
    let mut previous_result = 0;
    let mut generations = HashSet::new();
    let count = versions.len();
    for (i, (at, row)) in versions.into_iter().enumerate() {
        let body = &row.committed["body"];
        let hash = &row.committed["digest"];
        if body[revision] != i + 1 || body["predecessor"] != prior {
            return None;
        }
        if evaluation {
            if i == 0 {
                body.get("correctionReason")?.is_null().then_some(())?;
            } else {
                text(&body["correctionReason"], 2048, 1).ok()?;
            }
        } else {
            let reference = (&body["assignmentIdentity"], &body["candidateDigest"]);
            let candidate = candidates.remove(&reference)?;
            let proposed = sequence(&candidate.origin)?;
            let original = &candidate.committed["body"];
            // The candidate and result codecs bind both keys to their own
            // bytes. There is no proof of a present-to-missing change here.
            if proposed <= previous_result
                || proposed >= at
                || original["predecessor"] != prior
                || original["authorityGeneration"] != body["authorityGeneration"]
                || original["outputs"] != body["outputs"]
                || !generations.insert(&body["authorityGeneration"])
            {
                return None;
            }
            previous_result = at;
        }
        let target = json!({"target":{"key":row.key,"digest":hash}});
        budget.json(&target)?;
        if i + 1 == count && (head.committed != target || head.origin != row.origin) {
            return None;
        }
        origins.record_body("heads", &head.key, target, at, budget)?;
        prior = json!({"kind":"revision", (revision):i+1, (digest):hash});
    }
    Some(())
}
