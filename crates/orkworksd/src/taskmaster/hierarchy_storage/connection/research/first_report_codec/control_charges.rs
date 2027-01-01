//! Project only the four local changes. A publication with other control
//! effects needs their owner-specific accounting before it can be accepted.
use super::super::super::{
    ledger::sequence,
    report_consumers::{
        proofs::{balances::Balances, covered_history, origins::Pending, Accounting, CustodyRow},
        Selection,
    },
    retained::Row,
};
use super::{canonical, insertion, Binding, Budget, Charge, ControlInputs, RegistryProof, Value};

pub(super) struct Controls {
    pub(super) changes: [Value; 4],
    pub(super) charge: Charge,
    pub(super) pending: Pending,
}

pub(super) fn body(row: &Value) -> Option<Value> {
    let mut value = row["value"].clone();
    value.as_object_mut()?.remove("lastCommit")?;
    Some(value)
}

impl ControlInputs<'_> {
    pub(super) fn controls(
        &self,
        binding: &Binding,
        registry: &RegistryProof<'_>,
        custody: &[CustodyRow],
        budget: &mut Budget,
    ) -> Option<Controls> {
        let s = &self.selection;
        if s.before.header != &registry.before.predecessor
            || registry.manifest
                != self
                    .evidence
                    .manifests
                    .get(&sequence(&binding.origin)?)?
                    .as_slice()
        {
            return None;
        }
        let balances = Balances::read(
            self.balances,
            registry.before,
            &binding.source["reportIdentity"],
            budget,
        )?;
        let (changes, mut pending) = self.evidence.verify(
            self.preparation,
            self.consumers,
            binding,
            s,
            Accounting::Publication {
                balances,
                report_rows: self.report_rows,
                custody,
            },
            budget,
        )?;
        let mut charge = Charge::default();
        let mut require = |change: &Value, digest: &Value| {
            budget.json(&change["key"])?;
            let key = (
                change["table"].as_str()?.to_owned(),
                canonical(&change["key"]).ok()?,
            );
            pending.insert(key, digest.clone()).is_none().then_some(())
        };
        for (change, (table, row)) in changes.iter().zip([
            ("research_collections", s.collection),
            ("research_control_inputs", s.input),
            ("research_expectations", s.expectation),
            ("research_run_controls", s.run),
        ]) {
            let after = body(row)?;
            if row["table"] != table
                || change["table"] != table
                || change["key"] != row["key"]
                || row["value"]["lastCommit"] != binding.origin
                || change["beforeDigest"].is_null() != (table == "research_control_inputs")
                || insertion(table, &row["key"], after.clone())?["afterDigest"]
                    != change["afterDigest"]
            {
                return None;
            }
            charge.record(&change["key"], None, &after)?;
            if !change["beforeDigest"].is_null() {
                require(change, &change["beforeDigest"])?;
            }
        }
        // The earlier immutable rows still occupy space. Later reassessments
        // cannot be counted against the original H.
        let h = sequence(s.before.header)?;
        let history = self.evidence.history;
        for row in history
            .inputs
            .iter()
            .chain(&history.runtimes)
            .flat_map(|page| &page.entries)
        {
            if sequence(&row["value"]["lastCommit"])? <= h {
                let change = insertion(row["table"].as_str()?, &row["key"], body(row)?)?;
                require(&change, &change["afterDigest"])?;
            }
        }
        Some(Controls {
            changes,
            charge,
            pending,
        })
    }
}

impl Controls {
    pub(super) fn observe(
        &mut self,
        selection: &Selection<'_>,
        row: &Row,
        key: Vec<u8>,
        digest: &str,
    ) -> Option<()> {
        if let Some(change) = self
            .changes
            .iter()
            .find(|change| change["table"] == row.table && change["key"] == row.key)
        {
            if change["beforeDigest"].is_null() {
                return None;
            }
            self.charge.remove_original(&row.key, &row.committed)?;
        }
        let key = (row.table.to_owned(), key);
        if let Some(expected) = self.pending.remove(&key) {
            if expected != digest {
                return None;
            }
        } else if matches!(
            row.table,
            "objects" | "heads" | "report_heads" | "report_receipts"
        ) || covered_history(row.table, &row.key, selection)
        {
            // Each retained registry row and each covered input or attachment at H
            // needs its own original commitment.
            return None;
        }
        Some(())
    }
}
