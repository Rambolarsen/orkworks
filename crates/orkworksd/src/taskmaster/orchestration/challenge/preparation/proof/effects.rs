//! Check the closed operation and key inventory at the original commit.
//! Source bodies and original read coverage belong to the supplying owner.
use super::*;
use crate::taskmaster::root_bootstrap::wire::{id, text};

mod balances;

#[derive(Default)]
pub(super) struct Effects {
    rows: BTreeMap<(&'static str, Vec<u8>), (Option<Value>, Value)>,
    source: balances::Charge,
    control: balances::Charge,
}

impl Effects {
    // The proof has already bounded the aggregate and consumed the unique
    // stored record for this key. Count every occurrence of a copied value.
    pub(super) fn insert(&mut self, row: &Projection, before: Option<Value>, after: Value) {
        match row.table {
            Table::Lineage | Table::Object | Table::Attachment | Table::Authorization => {
                self.source.count(row)
            }
            Table::Run | Table::Task | Table::Launch | Table::Session => self.control.count(row),
            Table::Summary | Table::Quota => {}
        }
        self.rows
            .insert((row.table.name(), row.key.clone()), (before, after));
    }

    fn take(&mut self, table: Table, key: &Value) -> Check<(Option<Value>, Value)> {
        self.rows
            .remove(&(table.name(), canonical(key)?))
            .ok_or(RootBootstrapError("missing effect"))
    }

    fn inserted(&mut self, table: Table, key: &Value) -> Check<Value> {
        let (old, new) = self.take(table, key)?;
        ensure(old.is_none(), "expected insert")?;
        Ok(new)
    }

    fn replaced(&mut self, table: Table, key: &Value) -> Check<(Value, Value)> {
        let (old, new) = self.take(table, key)?;
        Ok((old.ok_or(RootBootstrapError("expected replacement"))?, new))
    }

    pub(super) fn check(
        mut self,
        recipe: &Recipe,
        p: &Value,
        h: &Value,
        capture: Capture,
        versions: Versions,
    ) -> Check<()> {
        self.sources(recipe, p, h, capture)?;
        self.controls(p, &recipe.attachment_id, versions)?;
        self.balances(recipe, p)?;
        ensure(self.rows.is_empty(), "unexpected effect")
    }

    fn sources(&mut self, recipe: &Recipe, p: &Value, h: &Value, capture: Capture) -> Check<()> {
        let attachment = &recipe.attachment_id;
        id(&json!(attachment))?;
        text(&json!(recipe.created_at), 2048, 1)?;
        let digest = hex::encode(recipe.source_digest.0);
        let lineage = self.inserted(Table::Lineage, p)?;
        ensure(
            lineage
                == json!({"createdAt":recipe.created_at,"linkage":{
            "schemaVersion":1,"assignmentIdentity":p,"attachmentId":attachment,
            "assignmentSourceDigest":digest}}),
            "lineage",
        )?;

        let object = json!({"kind":"one-file-assignment-source","identity":p});
        let source = self.inserted(Table::Object, &object)?;
        exact(&source, "body digest")?;
        let body = &source["body"];
        ensure(
            source["digest"] == digest
                && domain("orkworks.one-file.one-file-assignment-source.v1", body)? == digest
                && body["assignmentIdentity"] == *p
                && body["attachmentId"] == *attachment,
            "source",
        )?;
        let attached = self.inserted(Table::Attachment, &p["childSessionId"])?;
        let attached = wrapper(&attached)?;
        ensure(
            attached["assignmentIdentity"] == *p && attached["attachmentId"] == *attachment,
            "attachment",
        )?;

        let auth = self.inserted(Table::Authorization, p)?;
        exact(&auth, "body digest")?;
        let body = &auth["body"];
        exact(body, "schemaVersion permit intent reads")?;
        let intent = &body["intent"];
        let ordinary = &intent["ordinary"];
        exact(ordinary, "databaseEpoch historyGeneration createdAt")?;
        ensure(
            body["schemaVersion"] == 1
                && auth["digest"] == domain("orkworks.one-file.authorization.v1", body)?
                && body["permit"]
                    == json!({"sidecarGeneration":hex::encode(capture.permit.sidecar.0),
                "sequence":capture.permit.sequence.to_string()})
                && intent["assignmentIdentity"] == *p
                && intent["expectedCommit"] == *h
                && ordinary["databaseEpoch"] == capture.before.ordinary_epoch.to_string()
                && ordinary["historyGeneration"] == capture.before.generation.to_string()
                && ordinary["createdAt"] == recipe.created_at
                && intent["producerSource"]["key"] == object
                && intent["producerSource"]["digest"] == digest
                && intent["attachment"]["childSessionId"] == p["childSessionId"]
                && intent["attachment"]["attachmentId"] == *attachment
                && !body["reads"].is_null(),
            "authorization",
        )
    }

    fn controls(&mut self, p: &Value, attachment: &str, versions: Versions) -> Check<()> {
        let run = json!({"workspaceId":p["workspaceId"],"runId":p["runId"]});
        let task = json!({"workspaceId":p["workspaceId"],"runId":p["runId"],"planId":p["planId"],
            "planRevision":p["planRevision"],"taskId":p["taskId"]});
        let version = versions.task.ok_or(RootBootstrapError("task version"))?;
        for (table, key, field, n) in [
            (Table::Run, &run, "runVersion", versions.run),
            (Table::Task, &task, "taskVersion", version),
        ] {
            let (mut old, new) = self.replaced(table, key)?;
            ensure(
                (1..i32::MAX as u32).contains(&n) && wrapper(&old)?[field] == n,
                "version",
            )?;
            old["body"][field] = json!(n + 1);
            ensure(new == old, "control advance")?;
        }
        let (mut old, new) = self.replaced(Table::Launch, &task)?;
        let launch = wrapper(&old)?;
        ensure(
            launch["phase"] == "allocated" && launch.get("attachmentId") == Some(&Value::Null),
            "allocated",
        )?;
        old["body"]["phase"] = json!("prepared");
        old["body"]["attachmentId"] = json!(attachment);
        ensure(new == old, "prepared launch")?;
        let session = self.inserted(Table::Session, &task)?;
        let session = wrapper(&session)?;
        ensure(
            session["task"] == task
                && session["assignmentIdentity"] == *p
                && session["attachmentId"] == attachment
                && session["sessionId"] == p["childSessionId"]
                && session["producerRevision"] == "1"
                && session["state"] == "prepared"
                && session.get("runtime") == Some(&Value::Null),
            "prepared session",
        )
    }
}

fn wrapper(row: &Value) -> Check<&Value> {
    exact(row, "schemaVersion body")?;
    ensure(
        row["schemaVersion"] == 1 && row["body"].is_object(),
        "wrapper",
    )?;
    Ok(&row["body"])
}
