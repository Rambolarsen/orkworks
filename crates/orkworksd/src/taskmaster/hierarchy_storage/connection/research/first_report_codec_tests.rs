use super::*;

#[path = "first_report_codec/input_tests.rs"]
mod input_tests;

#[path = "first_report_codec/registry_tests.rs"]
mod registry_tests;

#[path = "first_report_codec/snapshot_tests.rs"]
mod snapshots;

fn sample() -> Value {
    let packet: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/validation/research-membership-components.json"
    )))
    .unwrap();
    packet["registryComponents"].clone()
}

fn bind(rows: &Value) -> Option<Binding> {
    check(rows, |_, _| {})
}

fn check(rows: &Value, alter: impl FnOnce(&mut Vec<u8>, &mut Value)) -> Option<Binding> {
    let request = &rows["request"];
    let report = &request["report"];
    let mut profile = json!({
        "stream": request["stream"],
        "lineage": {
            "sidecarGeneration": report["sidecarGeneration"],
            "launchGeneration": report["launchGeneration"]
        },
        "questionIds": report["questionIds"], "captures": []
    });
    let head = &rows["headRow"];
    let receipt = &rows["receiptRow"];
    let mut descriptor = canonical(report).unwrap();
    alter(&mut descriptor, &mut profile);
    let stored = StoredReport {
        descriptor: &descriptor,
        head_key: &canonical(&head["key"]).unwrap(),
        head: &canonical(&head["value"]).unwrap(),
        receipt_key: &canonical(&receipt["key"]).unwrap(),
        receipt: &canonical(&receipt["value"]).unwrap(),
    };
    stored.bind(&profile, 7, &head["value"]["lastCommit"])
}

#[test]
fn reconstructs_exact_request_and_response_from_registry_rows() {
    let rows = sample();
    let result = bind(&rows).unwrap();
    assert_eq!(result.request, canonical(&rows["request"]).unwrap());
    assert_eq!(
        result.response,
        canonical(&rows["receiptRow"]["value"]["response"]).unwrap()
    );
    assert_eq!(result.source["reportIdentity"]["reportId"], "prefix-report");
    assert_eq!(
        result.source["reportIdentity"]["workspaceId"],
        "workspace-1"
    );
}

#[test]
fn rejects_substituted_keys_heads_receipts_and_origins() {
    for (path, replacement) in [
        ("/headRow/key/workspaceId", json!("other")),
        ("/headRow/value/head/reportId", json!("other")),
        ("/headRow/value/schemaVersion", json!(2)),
        ("/receiptRow/key/stream/childSessionId", json!("other")),
        ("/receiptRow/key/reportVersion", json!(2)),
        ("/receiptRow/value/lastCommit/commitSequence", json!("2")),
        ("/receiptRow/value/requestDigest", json!("a".repeat(64))),
        ("/receiptRow/value/expectedTaskVersion", json!(8)),
        ("/receiptRow/value/expectedRunVersion", json!(1)),
        ("/receiptRow/value/expectedReportHead", json!({})),
        (
            "/receiptRow/value/operation",
            json!("correctResearchReport"),
        ),
        (
            "/receiptRow/value/response/acceptedHead/reportVersion",
            json!(2),
        ),
        ("/request/report/limitations/0", json!("changed")),
    ] {
        let mut rows = sample();
        *rows.pointer_mut(path).unwrap() = replacement;
        assert!(bind(&rows).is_none(), "{path}");
    }
    let mut rows = sample();
    rows["receiptRow"]["value"]["response"]["extra"] = json!(false);
    assert!(bind(&rows).is_none());
}

#[test]
fn requires_canonical_bytes_and_independent_context() {
    let rows = sample();
    assert!(check(&rows, |bytes, _| bytes.push(b' ')).is_none());
    assert!(check(&rows, |_, p| p["lineage"]["launchGeneration"] =
        json!("a".repeat(64)))
    .is_none());
    assert!(check(&rows, |_, p| p["questionIds"] = json!(["q-a"])).is_none());
    let mut rows = rows;
    for table in ["headRow", "receiptRow"] {
        rows[table]["value"]["lastCommit"]["commitSequence"] = json!("01");
    }
    assert!(bind(&rows).is_none());
}

// Keep all dependent digests in sync so these cases cannot fail on a stale hash.
fn reseal(rows: &mut Value) {
    let report = &mut rows["request"]["report"];
    report.as_object_mut().unwrap().remove("contentDigest");
    let digest = domain("orkworks.research-report.v1", report).unwrap();
    report["contentDigest"] = json!(digest);
    let head = json!({"reportId":report["reportId"], "reportVersion":report["reportVersion"], "contentDigest":digest});
    rows["headRow"]["value"]["head"] = head.clone();
    rows["receiptRow"]["value"]["response"]["acceptedHead"] = head;
    rows["receiptRow"]["value"]["requestDigest"] =
        json!(domain("orkworks.research-report-request.v1", &rows["request"]).unwrap());
}

#[test]
fn rejects_consistently_resealed_user_and_later_version() {
    let mut user = sample();
    user["request"]["report"]["author"]["kind"] = json!("user");
    reseal(&mut user);
    assert!(bind(&user).is_none());
    let mut later = sample();
    later["request"]["report"]["reportVersion"] = json!(2);
    later["receiptRow"]["key"]["reportVersion"] = json!(2);
    reseal(&mut later);
    assert!(bind(&later).is_none());
}

#[test]
fn enforces_request_limit_including_overhead() {
    let mut rows = sample();
    rows["request"]["report"]["limitations"] = json!(vec!["x".repeat(2048); 16]);
    let excess = canonical(&rows["request"]).unwrap().len() - 32768;
    for extra in [0, 1] {
        rows["request"]["report"]["limitations"][0] = json!("x".repeat(2048 - excess + extra));
        reseal(&mut rows);
        assert_eq!(canonical(&rows["request"]).unwrap().len(), 32768 + extra);
        assert!(canonical(&rows["request"]["report"]).unwrap().len() < 32768);
        assert_eq!(bind(&rows).is_some(), extra == 0);
    }
}
