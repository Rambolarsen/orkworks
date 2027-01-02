use super::*;
use crate::taskmaster::hierarchy_storage::connection::research::initial_material;

#[derive(Default, Clone, Copy)]
pub(super) struct Charge {
    before: usize,
    after: usize,
}

impl Charge {
    // The complete raw input, including every key twice on a replacement,
    // is bounded by the joint-job check before these sums.
    pub(super) fn count(&mut self, p: &Projection) {
        if let Some(old) = &p.before {
            self.before += p.key.len() + old.len();
        }
        self.after += p.key.len() + p.after.len();
    }
}

fn counter(v: &Value) -> Check<usize> {
    exact(v, "used reserved")?;
    let used = v["used"]
        .as_str()
        .and_then(|s| s.parse::<usize>().ok())
        .ok_or(RootBootstrapError("used"))?;
    ensure(
        v["used"] == used.to_string() && v["reserved"] == "0",
        "balance",
    )?;
    Ok(used)
}

impl Effects {
    fn balance_delta(
        &mut self,
        owner: &Value,
        resource: &str,
        charge: Charge,
        cap: usize,
    ) -> Check<usize> {
        let (old, new) =
            self.replaced(Table::Quota, &json!({"owner":owner,"resource":resource}))?;
        let start = counter(&old)?;
        let end = counter(&new)?;
        ensure(
            start <= cap
                && end <= cap
                && start
                    .checked_sub(charge.before)
                    .and_then(|base| base.checked_add(charge.after))
                    == Some(end),
            "counter delta",
        )?;
        Ok(start)
    }

    pub(super) fn balances(&mut self, recipe: &Recipe, p: &Value) -> Check<()> {
        let owner = json!({"kind":"assignment","assignmentIdentity":p});
        for name in [
            "assignment-record-bytes",
            "evaluation-artifact-bytes",
            "evaluation-artifact-read-bytes",
            "reporting-receipt-bytes",
            "result-payload-bytes",
        ] {
            let key = json!({"owner":owner,"resource":name});
            let balance = self.inserted(Table::Quota, &key)?;
            ensure(counter(&balance)? == 0, "new balance")?;
        }

        let run = json!({"kind":"run","workspaceId":p["workspaceId"],"runId":p["runId"]});
        let workspace = json!({"kind":"workspace","workspaceId":p["workspaceId"]});
        for (resource, charge) in [
            ("child-source-retained-bytes", self.source),
            ("child-control-retained-bytes", self.control),
        ] {
            if charge.before != charge.after {
                let used = self.balance_delta(&run, resource, charge, 8 * 1024 * 1024)?;
                ensure(
                    self.balance_delta(&workspace, resource, charge, 64 * 1024 * 1024)? >= used,
                    "workspace usage",
                )?;
            }
        }

        let initial = initial_material(
            p,
            &decode(&recipe.criteria, MAX_JOB)?,
            &decode(&recipe.rubric, MAX_JOB)?,
        )
        .ok_or(RootBootstrapError("summary inputs"))?;
        let summary = self.inserted(Table::Summary, p)?;
        exact(&summary, "subjectRevision admission row checkpoint")?;
        ensure(summary["subjectRevision"] == "1", "summary revision")?;
        let row = &summary["row"];
        let checkpoint = &summary["checkpoint"];
        if summary["admission"] == "never-initialized" {
            return ensure(row.is_null() && checkpoint.is_null(), "summary marker");
        }
        exact(
            row,
            "schemaVersion assignmentIdentity summaryRevision state",
        )?;
        exact(&row["state"], "kind material")?;
        exact(checkpoint, "summaryRevision material")?;
        let material = &checkpoint["material"];
        ensure(
            summary["admission"] == "initialized"
                && row["schemaVersion"] == 1
                && row["assignmentIdentity"] == *p
                && row["summaryRevision"] == "1"
                && checkpoint["summaryRevision"] == "1"
                && row["state"]["kind"] == "current"
                && *material == initial
                && row["state"]["material"] == initial,
            "initial summary",
        )?;
        for (name, after, cap) in [
            ("summary-row-count", 1, 4096),
            (
                "summary-row-bytes",
                canonical(row)?.len(),
                256 * 1024 * 1024,
            ),
            (
                "summary-lineage-bytes",
                canonical(material)?.len(),
                64 * 1024 * 1024,
            ),
        ] {
            self.balance_delta(&workspace, name, Charge { before: 0, after }, cap)?;
        }
        Ok(())
    }
}
