//! A disposable projection of the report, balance and control rows at H.
//! No hierarchy opener, on-disk store or publication writer participates.
use super::*;
use rusqlite::Connection;

#[path = "report_admission_snapshot_tests.rs"]
mod admissions;
#[path = "report_attachment_snapshot_tests.rs"]
mod attachment;
#[path = "report_attempt_tests.rs"]
mod attempt;
#[path = "report_control_snapshot_tests.rs"]
mod controls;
#[path = "report_draft_snapshot_tests.rs"]
mod drafts;
#[path = "report_evidence_snapshot_tests.rs"]
mod evidence;
#[path = "report_launch_snapshot_tests.rs"]
mod launch;
#[path = "report_launch_outcome_tests.rs"]
mod launch_outcomes;
#[path = "report_ledger_snapshot_tests.rs"]
mod ledger;
#[path = "report_owner_coverage_tests.rs"]
mod owners;
#[path = "report_registration_tests.rs"]
pub(super) mod registration;
#[path = "report_retention_tests.rs"]
mod retained;
#[path = "report_root_snapshot_tests.rs"]
mod roots;
#[path = "report_run_snapshot_tests.rs"]
mod runs;
#[path = "report_spawn_snapshot_tests.rs"]
mod spawn;
#[path = "report_stored_tests.rs"]
mod stored;

const TABLES: [&str; 4] = ["objects", "heads", "report_heads", "report_receipts"];

fn changed_submissions(request: &Value) -> [Vec<u8>; 5] {
    let submitted = canonical(request).unwrap();
    let mut task = request.clone();
    task["expectedTaskVersion"] = json!(request["expectedTaskVersion"].as_u64().unwrap() + 1);
    let mut other = request.clone();
    let report = &mut other["report"];
    report["limitations"] = json!(["A different limitation."]);
    report.as_object_mut().unwrap().remove("contentDigest");
    report["contentDigest"] = json!(domain("orkworks.research-report.v1", report).unwrap());
    [
        canonical(&task).unwrap(),
        canonical(&other).unwrap(),
        [submitted.as_slice(), b" "].concat(),
        vec![],
        vec![b'x'; 32769],
    ]
}

fn insert(db: &Connection, table: &str, key: &[u8], value: &[u8], fallback: &Value) {
    assert!(
        TABLES.contains(&table)
            || controls::TABLES.contains(&table)
            || attached::TABLES.contains(&table)
            || matches!(
                table,
                "quota_usage"
                    | "profile_registrations"
                    | "child_attachments"
                    | "summary_state"
                    | "dependencies"
                    | "run_states"
                    | "root_drafts"
                    | "preparation_artifacts"
                    | "root_preparations"
                    | "parent_attachments"
            )
    );
    // Some negative tests supply malformed logical bytes. Keep the SQL
    // fixture writable even when only the decoder can reject those bytes.
    let row = serde_json::from_slice::<Value>(value).unwrap_or_default();
    let link = row.get("lastCommit").unwrap_or(fallback);
    let seq = link["commitSequence"]
        .as_str()
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(0);
    db.execute(
        &format!("INSERT INTO {table} (key, value, last_commit, sequence) VALUES (?1, ?2, ?3, ?4)"),
        (key, value, canonical(link).unwrap(), seq),
    )
    .unwrap();
}

pub(super) fn snapshot(e: &Example) -> Connection {
    let db = Connection::open_in_memory().unwrap();
    // Exercise the existing header, objects and heads tables directly.
    crate::taskmaster::hierarchy_storage::mechanics::schema::create_catalog(&db).unwrap();
    let h = &e.local.rows["header"];
    ledger::seed(&db, e, h);
    db.execute(
        "INSERT INTO store_header VALUES (1, 7, 'workspace-1', ?1, ?2)",
        (h["storageEpoch"].as_str().unwrap(), canonical(h).unwrap()),
    )
    .unwrap();
    for table in [
        "profile_registrations",
        "report_heads",
        "report_receipts",
        "run_states",
        "root_drafts",
        "preparation_artifacts",
        "root_preparations",
        "parent_attachments",
    ]
    .into_iter()
    .chain(controls::TABLES)
    .chain(attached::TABLES)
    .chain(owners::ADDITIONAL)
    {
        db.execute_batch(&format!(
            "CREATE TABLE {table} (
                 key BLOB PRIMARY KEY, value BLOB NOT NULL,
                 last_commit BLOB NOT NULL, sequence INTEGER NOT NULL
             ) WITHOUT ROWID;"
        ))
        .unwrap();
    }
    registration::seed(&db, e);
    controls::seed(&db, e);
    for row in e
        .retained
        .rows
        .iter()
        .flat_map(|p| &p.entries)
        .filter(|r| attached::TABLES.contains(&r.table))
    {
        let mut value = row.committed.clone();
        let p = &e.local.p;
        let link = match row.table {
            "research_plan_approvals" => {
                let original = &p.approved.approval["lastCommit"];
                value["receipt"]["commit"] = original.clone();
                original
            }
            "research_reservations" => &p.reservation_commit,
            "research_allocations" => &p.allocation_commit,
            "research_objects" if row.key["kind"] == "research-source-plan" => {
                &p.approved.plan_commit
            }
            _ => &p.commit,
        };
        value["lastCommit"] = link.clone();
        if row.table == "ordinary_child_lineage" {
            value["linkage"]["preparationCommit"] = link.clone();
        }
        insert(
            &db,
            row.table,
            &canonical(&row.key).unwrap(),
            &canonical(&value).unwrap(),
            h,
        );
    }
    for ((table, key), (at, body)) in &e.admissions.stored {
        let mut value = body.clone();
        let link = e.proof_link(*at);
        if *table == "summary_state" && !value["checkpoint"].is_null() {
            value["checkpoint"]["applied"] = link.clone();
        }
        value["lastCommit"] = link;
        insert(
            &db,
            table,
            &canonical(key).unwrap(),
            &canonical(&value).unwrap(),
            h,
        );
    }
    for row in e.retained.rows.iter().flat_map(|p| &p.entries).filter(|r| {
        matches!(
            r.table,
            "run_states"
                | "root_preparations"
                | "parent_attachments"
                | "root_drafts"
                | "preparation_artifacts"
        ) || (r.table == "research_runtime_attachments" && r.run["runId"] == custody::owners::PEER)
    }) {
        let mut value = row.committed.clone();
        let link = if matches!(row.table, "root_drafts" | "preparation_artifacts") {
            &e.proof_link(e.drafts.origins[&row.run])
        } else if row.table == "research_runtime_attachments" {
            &e.runtime_links
                .iter()
                .find(|(key, _)| *key == row.key)
                .unwrap()
                .1
        } else if row.table == "parent_attachments" && value["attachment"]["kind"] == "attached" {
            &e.runtime_links
                .iter()
                .filter(|(k, _)| k["sessionId"] == row.key)
                .max_by_key(|(_, link)| sequence(link).unwrap())
                .unwrap()
                .1
        } else {
            &e.run_links.iter().find(|(k, _)| *k == row.run).unwrap().1
        };
        value["lastCommit"] = link.clone();
        if row.table == "root_preparations" {
            value["receipt"]["commit"] = link.clone();
        }
        insert(
            &db,
            row.table,
            &canonical(&row.key).unwrap(),
            &canonical(&value).unwrap(),
            h,
        );
    }
    let source_link = |key: &Value| {
        let at = e.custody_origins.get(key).copied().unwrap_or(H);
        if at == H {
            h.clone()
        } else {
            e.proof_link(at)
        }
    };
    for edge in e.custody.forward.iter().flat_map(|p| &p.entries) {
        insert(
            &db,
            "dependencies",
            &canonical(edge).unwrap(),
            &canonical(&json!({"lastCommit":source_link(&edge["consumer"]["key"])})).unwrap(),
            h,
        );
    }
    for row in e.retained.rows.iter().flat_map(|p| &p.entries) {
        if !TABLES.contains(&row.table) {
            continue;
        }
        let key = canonical(&row.key).unwrap();
        let value = e
            .report_rows
            .get(row.table)
            .into_iter()
            .flatten()
            .flat_map(|p| &p.entries)
            .find(|(k, _)| k == &key)
            .map_or_else(
                || {
                    let mut value = row.committed.clone();
                    value["lastCommit"] = source_link(&row.key);
                    canonical(&value).unwrap()
                },
                |(_, v)| v.clone(),
            );
        insert(&db, row.table, &key, &value, h);
    }
    db
}

impl Example {
    fn proof_link(&self, seq: u64) -> Value {
        if seq == 1 {
            return super::drafts::link(&self.initializer);
        }
        let bytes = self
            .roots
            .get(&seq)
            .unwrap_or_else(|| &self.local.proofs[&seq]);
        super::drafts::link(bytes)
    }

    pub(super) fn read(&self, budget: &mut Budget) -> Option<Binding> {
        let mut db = snapshot(self);
        let at = db.transaction().unwrap();
        self.read_at(&at, budget)
    }
}

fn accepted(e: &Example, db: &mut Connection) -> bool {
    let at = db.transaction().unwrap();
    e.read_at(&at, &mut Budget::new()).is_some()
}

// Put a disputed write in a required proof outside the launch. The
// assignment balance anchors H even when the disputed row is missing.
pub(super) fn after_start(extra: impl Fn(&mut Value)) -> Example {
    let (e, _) = admissions::with_later_charge(extra);
    assert_eq!(
        e.local.rows["run"]["value"]["lastCommit"],
        e.proof_link(EARLY_START)
    );
    e
}

#[test]
fn a_whole_stream_missing_from_every_logical_range_is_still_visible_at_h() {
    let e = example(vec![], |_| {});
    let mut db = snapshot(&e);
    assert!(accepted(&e, &mut db));
    // Hold H and all logical inputs fixed. The retained rows, owner index,
    // proof subset, quotas and evidence all omit this other run together.
    for row in origins::other_run() {
        let mut value = row.committed;
        value["lastCommit"] = e.before.predecessor.clone();
        insert(
            &db,
            row.table,
            &canonical(&row.key).unwrap(),
            &canonical(&value).unwrap(),
            &e.before.predecessor,
        );
    }
    assert!(!accepted(&e, &mut db));
}

#[test]
fn an_empty_capture_cannot_hide_a_physical_head_for_this_stream() {
    let e = example(vec![], |_| {});
    let mut db = snapshot(&e);
    let (table, key) = report_keys()[3].clone();
    insert(
        &db,
        table,
        &canonical(&key).unwrap(),
        b"{}",
        &e.before.predecessor,
    );
    assert!(!accepted(&e, &mut db));
}

#[test]
fn a_same_length_link_substitution_in_storage_invalidates_the_receipt() {
    let e = example(origins::other_run(), |_| {});
    let mut db = snapshot(&e);
    assert!(accepted(&e, &mut db));
    let (_, bytes) = &e.report_rows["report_receipts"][0].entries[0];
    let mut value: Value = serde_json::from_slice(bytes).unwrap();
    value["lastCommit"]["changeDigest"] = json!("9".repeat(64));
    let other = canonical(&value).unwrap();
    assert_eq!(other.len(), bytes.len());
    assert_ne!(other, *bytes);
    assert_eq!(
        db.execute("UPDATE report_receipts SET value = ?1", [&other])
            .unwrap(),
        1
    );
    assert!(!accepted(&e, &mut db));
}

#[test]
fn every_report_requires_both_physical_link_columns_to_match_its_value() {
    let e = example(origins::other_run(), |_| {});
    for table in ["objects", "report_heads", "report_receipts"] {
        for change in [
            "sequence = sequence + 1",
            "sequence = CAST(sequence AS BLOB)",
            "last_commit = CAST(last_commit AS TEXT)",
            "last_commit = zeroblob(length(last_commit))",
        ] {
            let mut db = snapshot(&e);
            assert!(accepted(&e, &mut db));
            let sql = format!("UPDATE {table} SET {change}");
            assert_eq!(db.execute(&sql, []).unwrap(), 1);
            assert!(!accepted(&e, &mut db), "{sql}");
        }
    }
}

#[test]
fn all_empty_ranges_still_require_the_original_header_and_real_tables() {
    let e = example(vec![], |_| {});
    for sql in [
        "DELETE FROM store_header",
        "UPDATE store_header SET workspace_id = 'other'",
        "UPDATE store_header SET schema_version = 6",
        "UPDATE store_header SET storage_epoch = 'other'",
        "UPDATE store_header SET latest = x'7b7d'",
        "DROP TABLE report_receipts",
        "DROP TABLE objects",
        "DROP TABLE heads",
        "DROP TABLE report_heads",
        "DROP TABLE heads;
         CREATE TABLE heads(key BLOB PRIMARY KEY, value BLOB NOT NULL) WITHOUT ROWID",
    ] {
        let mut db = snapshot(&e);
        db.execute_batch(sql).unwrap();
        assert!(!accepted(&e, &mut db), "{sql}");
    }
}

#[test]
fn a_disguised_generic_head_cannot_escape_the_compact_stream_check() {
    let mut rows = origins::other_run();
    let mut alias = prior(
        "heads",
        json!({"kind":"research-report","identity": rows[1].key}),
    );
    alias.key["identity"]["reportVersion"] = json!(1);
    alias.run = rows[1].run.clone();
    rows.push(alias);
    let e = example(rows, |_| {});
    assert!(e.local.verify().is_some());
    let mut db = snapshot(&e);
    assert!(!accepted(&e, &mut db));
}

#[test]
fn missing_or_substituted_physical_keys_and_wrong_blob_types_fail_closed() {
    let e = example(origins::other_run(), |_| {});
    for table in ["objects", "report_heads", "report_receipts"] {
        for change in [
            "DELETE FROM __table__",
            "UPDATE __table__ SET key = CAST(key AS TEXT)",
            "UPDATE __table__ SET value = CAST(value AS TEXT)",
            "UPDATE __table__ SET key = CAST(replace(CAST(key AS TEXT), 'workspace-1', 'workspace-2') AS BLOB)",
            "UPDATE __table__ SET value = CAST(value || x'20' AS BLOB)",
        ] {
            let mut db = snapshot(&e);
            let sql = change.replace("__table__", table);
            assert_eq!(db.execute(&sql, []).unwrap(), 1);
            assert!(!accepted(&e, &mut db), "{sql}");
        }
    }
}

#[test]
fn an_empty_view_or_temporary_shadow_does_not_prove_an_empty_range() {
    let e = example(vec![], |_| {});
    for sql in [
        "ALTER TABLE objects RENAME TO actual;
         CREATE VIEW objects AS SELECT * FROM actual WHERE 0",
        "DROP TABLE report_receipts;
         CREATE TEMP TABLE report_receipts(key BLOB PRIMARY KEY, value BLOB NOT NULL) WITHOUT ROWID",
        "DROP TABLE report_heads;
         CREATE TABLE report_heads(key BLOB, value BLOB)",
        "DROP TABLE objects;
         CREATE TABLE objects(key BLOB PRIMARY KEY, value BLOB AS (x'00'),
             last_commit BLOB NOT NULL, sequence INTEGER NOT NULL) WITHOUT ROWID",
        "PRAGMA ignore_check_constraints=ON;
         INSERT INTO store_header SELECT 2, schema_version, workspace_id, storage_epoch, latest FROM store_header",
    ] {
        let mut db = snapshot(&e);
        db.execute_batch(sql).unwrap();
        assert!(!accepted(&e, &mut db), "{sql}");
    }
}

#[test]
fn a_later_header_or_ended_transaction_cannot_supply_the_original_snapshot() {
    let mut e = example(origins::other_run(), |_| {});
    let mut db = snapshot(&e);
    let later = reassess(&mut e.local);
    e.local.proofs.insert(LATER, later);
    let at = db.transaction().unwrap();
    let response = e.read_at(&at, &mut Budget::new()).unwrap().response;
    assert_eq!(
        e.read_at(&at, &mut Budget::new()).unwrap().response,
        response
    );
    at.execute_batch("ROLLBACK").unwrap();
    assert!(e.read_at(&at, &mut Budget::new()).is_none());
    drop(at);
    db.execute(
        "UPDATE store_header SET latest = ?1",
        [canonical(&e.local.view.predecessor).unwrap()],
    )
    .unwrap();
    assert!(!accepted(&e, &mut db));
}
