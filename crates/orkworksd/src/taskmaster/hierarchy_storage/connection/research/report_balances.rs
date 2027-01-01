//! Link every workspace, run and assignment ledger at H to its last direct
//! write. Draft replay accounts for the preparation counters separately.
use super::super::super::{
    accounting::RetainedUsage,
    ledger::{add_link, sequence, RetainedBalance},
    prepared,
    proof::insertion,
};
use super::{preparation_quota, BTreeMap, BTreeSet, Budget, CustodyRow, Value};
use crate::taskmaster::root_bootstrap::wire::canonical;
use serde_json::json;

#[derive(Default)]
pub(in super::super::super) struct Balances<'a>(BTreeMap<Vec<u8>, Original<'a>>);

struct Original<'a> {
    link: &'a Value,
    digest: Value,
    workspace: bool,
    publishing: bool,
    bound: bool,
    found: bool,
    inserted: Option<u64>,
    previous: Option<(u64, Value)>,
}

impl<'a> Balances<'a> {
    pub(in super::super::super) fn read(
        rows: &'a [(Value, Value)],
        usage: &RetainedUsage,
        identity: &Value,
        budget: &mut Budget,
    ) -> Option<Self> {
        if rows.len() != 4 {
            return None;
        }
        for (key, value) in rows {
            budget.observe()?;
            budget.json(key)?;
            budget.json(value)?;
        }
        let mut origins = Self::default();
        let run =
            json!({"kind":"run","workspaceId":identity["workspaceId"],"runId":identity["runId"]});
        let workspace = json!({"kind":"workspace","workspaceId":identity["workspaceId"]});
        for (resource, pool) in [
            ("report-retained-bytes", &usage.report),
            ("child-control-retained-bytes", &usage.control),
        ] {
            for (owner, used) in [(&run, pool.run), (&workspace, pool.workspace)] {
                let key = json!({"owner":owner,"resource":resource});
                let (_, row) = rows.iter().find(|(k, _)| *k == key)?;
                let link = &row["lastCommit"];
                let balance = RetainedBalance {
                    used,
                    reserved: 0,
                    last_commit: link.clone(),
                };
                if !balance.matches(&key, row) {
                    return None;
                }
                let body = json!({"used":used.to_string(),"reserved":"0"});
                let digest = insertion("quota_usage", &key, body)?["afterDigest"].take();
                budget.json(&key)?;
                origins.0.insert(
                    canonical(&key).ok()?,
                    Original {
                        link,
                        digest,
                        workspace: owner == &workspace,
                        publishing: true,
                        bound: true,
                        found: false,
                        inserted: None,
                        previous: None,
                    },
                );
            }
        }
        Some(origins)
    }

    // The physical scan has already paired the four publishing balances.
    // The exact initializer, admissions and attachment must bind the rest.
    pub(super) fn extend(&mut self, rows: &'a [CustodyRow], budget: &mut Budget) -> Option<()> {
        for row in rows
            .iter()
            .filter(|r| r.table == "quota_usage" && !preparation_quota(&r.key))
        {
            let key = &row.key;
            let body = &row.committed;
            budget.json(key)?;
            let used = body["used"].as_str()?.parse::<u64>().ok()?;
            let workspace = key["owner"]["kind"] == "workspace";
            let summary_cap = match key["resource"].as_str()? {
                // This projection requires an empty pending_material table.
                "summary-pending-count" => Some(0),
                name => prepared::summary_cap(name),
            };
            if let Some(cap) = summary_cap {
                if !workspace
                    || used > cap
                    || *body != json!({"used":used.to_string(),"reserved":"0"})
                {
                    return None;
                }
            } else {
                let balance = RetainedBalance {
                    used,
                    reserved: body["reserved"].as_str()?.parse().ok()?,
                    last_commit: row.origin.clone(),
                };
                let mut linked = body.clone();
                linked["lastCommit"] = row.origin.clone();
                if !balance.matches(key, &linked) {
                    return None;
                }
            }
            let digest = insertion("quota_usage", key, body.clone())?["afterDigest"].take();
            let original = Original {
                link: &row.origin,
                digest,
                workspace,
                publishing: false,
                bound: false,
                found: false,
                inserted: None,
                previous: None,
            };
            if self.0.insert(canonical(key).ok()?, original).is_some() {
                return None;
            }
        }
        Some(())
    }

    pub(super) fn admit(
        &mut self,
        workspace: &Value,
        summary: &prepared::SummaryUsage,
        effects: &[Value],
        seq: u64,
        consecutive_from: u64,
        budget: &mut Budget,
    ) -> Option<()> {
        for change in effects {
            if change["table"] != "quota_usage" {
                continue;
            }
            if change["beforeDigest"].is_null() {
                let key = &change["key"];
                budget.json(key)?;
                let row = self.0.get_mut(&canonical(key).ok()?)?;
                if row.workspace || row.previous.is_some() {
                    return None;
                }
                row.bound = true;
            } else if change["key"]["resource"] == "child-source-retained-bytes" {
                budget.json(&change["key"])?;
                let row = self.0.get_mut(&canonical(&change["key"]).ok()?)?;
                // This prefix has no later source changes. Require the
                // retained charge to be the one the attachment wrote.
                if sequence(row.link)? != seq {
                    return None;
                }
                row.bound = true;
            }
        }
        // A never-initialized marker has no counter writes. Its prestate
        // still has to agree with the known prefix and unchanged rows at H.
        for (resource, used) in [
            (prepared::COUNT, summary.count),
            (prepared::ROWS, summary.row_bytes),
            (prepared::LINEAGE, summary.lineage_bytes),
        ] {
            let key =
                json!({"owner":{"kind":"workspace","workspaceId":workspace},"resource":resource});
            budget.json(&key)?;
            let row = self.0.get_mut(&canonical(&key).ok()?)?;
            let digest = insertion(
                "quota_usage",
                &key,
                json!({"used":used.to_string(),"reserved":"0"}),
            )?["afterDigest"]
                .take();
            if (sequence(row.link)? < seq && row.digest != digest)
                || row
                    .previous
                    .as_ref()
                    .is_some_and(|(at, d)| *at >= consecutive_from && *d != digest)
            {
                return None;
            }
            // The capture anchors this command even when it follows a gap.
            // An initialized summary replaces this value in observe below.
            // A marker leaves it known through the admission itself.
            row.previous = Some((seq, digest));
            row.bound = true;
        }
        Some(())
    }

    pub(super) fn require(
        &self,
        h: &Value,
        links: &mut BTreeMap<u64, &'a Value>,
        required: &mut BTreeSet<u64>,
    ) -> Option<()> {
        for balance in self.0.values() {
            required.insert(add_link(links, h, balance.link)?);
        }
        Some(())
    }

    pub(super) fn observe(
        &mut self,
        key: &[u8],
        change: &Value,
        seq: u64,
        publication: u64,
        consecutive_from: u64,
    ) -> Option<()> {
        let Some(row) = self.0.get_mut(key) else {
            // Draft replay matches each preparation change before publication.
            // Every other visible quota write through C must have a row at H.
            return (seq > publication || (seq < publication && preparation_quota(&change["key"])))
                .then_some(());
        };
        let before = &change["beforeDigest"];
        let after = &change["afterDigest"];
        let at = sequence(row.link)?;
        // A known intervening write supersedes the purported latest row
        // at H, even if its total later returns to the same amount.
        if after.is_null()
            || (at < seq && seq < publication)
            || (seq == publication && (!row.publishing || *before != row.digest))
        {
            return None;
        }
        if seq == at {
            if *after != row.digest {
                return None;
            }
            row.found = true;
        }
        // The initializer creates only workspace rows. When every
        // subsequent proof is present, the first run write must insert.
        if !row.workspace && consecutive_from <= 2 && row.previous.is_none() && !before.is_null() {
            return None;
        }
        if before.is_null() {
            if row.workspace != (seq == 1) || row.previous.is_some() {
                return None;
            }
            if row.workspace || change["key"]["resource"] == "report-retained-bytes" {
                let zero = insertion(
                    "quota_usage",
                    &change["key"],
                    json!({"used":"0","reserved":"0"}),
                )?;
                if *after != zero["afterDigest"] {
                    return None;
                }
            }
            // Only the exact initializer can create a workspace ledger.
            row.bound |= row.workspace;
            row.inserted = Some(seq);
        }
        if row
            .previous
            .as_ref()
            .is_some_and(|(last, d)| *last >= consecutive_from && d != before)
        {
            return None;
        }
        row.previous = Some((seq, after.clone()));
        Some(())
    }

    pub(super) fn complete(&self, initialized: bool) -> bool {
        // A supplied initializer must include both workspace rows. A
        // supplied run admission creates both run ledgers together.
        self.0
            .values()
            .all(|r| r.bound && r.found && (!r.workspace || !initialized || r.inserted == Some(1)))
            && self
                .0
                .values()
                .filter(|r| r.publishing && !r.workspace)
                .map(|r| r.inserted)
                .collect::<BTreeSet<_>>()
                .len()
                <= 1
    }
}
