//! Direct origins for the four quota rows read at H. The storage owner
//! still proves physical coverage and the authority of each original command.
use super::super::super::{
    accounting::RetainedUsage,
    ledger::{add_link, sequence, RetainedBalance},
    proof::insertion,
};
use super::{BTreeMap, BTreeSet, Budget, Value};
use crate::taskmaster::root_bootstrap::wire::canonical;
use serde_json::json;

#[derive(Default)]
pub(in super::super::super) struct Balances<'a>(BTreeMap<Vec<u8>, Original<'a>>);

struct Original<'a> {
    link: &'a Value,
    digest: Value,
    workspace: bool,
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
                        found: false,
                        inserted: None,
                        previous: None,
                    },
                );
            }
        }
        Some(origins)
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
            return Some(());
        };
        let before = &change["beforeDigest"];
        let after = &change["afterDigest"];
        let at = sequence(row.link)?;
        // A known intervening write supersedes the purported latest row
        // at H, even if its total later returns to the same amount.
        if after.is_null()
            || (at < seq && seq < publication)
            || (seq == publication && *before != row.digest)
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
            .all(|r| r.found && (!r.workspace || !initialized || r.inserted == Some(1)))
            && self
                .0
                .values()
                .filter(|r| !r.workspace)
                .map(|r| r.inserted)
                .collect::<BTreeSet<_>>()
                .len()
                <= 1
    }
}
