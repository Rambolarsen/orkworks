use super::*;
use crate::harness::{
    definition::{BuiltinDocument, HarnessUserDocument, LaunchPatch, EMBEDDED_BUILTINS},
    registry::{resolve_document, ResolvedHarnessRegistry},
};
use crate::taskmaster::root_bootstrap::wire::raw;
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::json;
use std::{path::Path, sync::Arc};

// Never resolve a program on PATH or run a native harness in this fixture.
pub(crate) const PROGRAM_BYTES: &[u8] = b"unverified fixture v1";

pub(crate) fn program(root: &Path) -> String {
    crate::session_location::canonical_git_path(root)
        .unwrap()
        .join("fixture tools å")
        .join(if cfg!(windows) { "codex.exe" } else { "codex" })
        .to_str()
        .unwrap()
        .to_owned()
}

pub(crate) fn install(root: &Path) -> String {
    let path = program(root);
    std::fs::create_dir_all(Path::new(&path).parent().unwrap()).unwrap();
    std::fs::write(&path, PROGRAM_BYTES).unwrap();
    path
}

pub(crate) fn catalog(program: &str) -> Arc<ResolvedHarnessRegistry> {
    let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
    let mut doc = HarnessUserDocument::default();
    doc.overrides.entry("codex".into()).or_default().launch = Some(LaunchPatch {
        command: Some(program.into()),
        ..Default::default()
    });
    Arc::new(resolve_document(&builtins, &doc).unwrap())
}

// Adapt the synthetic v3 source before sealing the plan. The shared golden
// vectors and their unverified status stay unchanged.
pub(in super::super) fn inputs(program: &str) -> CommandInputs {
    let prefix: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/validation/research-prefix-components.json"
    )))
    .unwrap();
    let startup = &prefix["chain"]["startup"];
    let artifact = |i: usize| -> Value {
        let encoded = startup["evidenceObjects"][i]["contentBase64"]
            .as_str()
            .unwrap();
        serde_json::from_slice(&STANDARD.decode(encoded).unwrap()).unwrap()
    };
    let mut config = startup["configuration"].clone();
    let mut settings = artifact(0);
    let mut policy = artifact(2);
    settings["argv"] = json!(["--model", "fixture-model"]);
    settings["configurationSources"] = json!([]);
    settings["harnessId"] = json!("codex");
    policy["harnessId"] = json!("codex");
    let registry = catalog(program);
    let definition = &registry.get("codex").unwrap().definition;
    config["harness"]["harnessId"] = json!("codex");
    config["harness"]["definitionDigest"] = json!(raw(&json!(definition)).unwrap());
    let executable = &mut config["harness"]["executableIdentity"]["executable"];
    executable["path"] = super::super::tests::native_path(program);
    // Pin the expected bytes independently of what now occupies this path.
    executable["contentDigest"] = json!(hash(PROGRAM_BYTES));
    let mut inputs = CommandInputs {
        config,
        settings,
        policy,
        input: json!({"scope": startup["scope"], "captures": startup["captures"]}),
        executable: Arc::new(executable::Executable::hold(program).unwrap()),
    };
    seal_inputs(&mut inputs);
    inputs
}

fn seal_inputs(inputs: &mut CommandInputs) {
    let config = &mut inputs.config;
    let settings_digest = raw(&inputs.settings).unwrap();
    let policy_digest = raw(&inputs.policy).unwrap();
    config["model"]["policyDigest"] = json!(policy_digest);
    let mut harness = config["harness"].clone();
    harness["effectiveSettingsDigest"] = json!(settings_digest);
    let evidence = &mut config["capabilityEvidence"];
    for (field, value) in harness.as_object().unwrap() {
        evidence[field] = value.clone();
    }
    evidence["references"][0]["contentDigest"] = json!(settings_digest);
    evidence["references"][2]["contentDigest"] = json!(policy_digest);
    super::super::tests::reseal(
        evidence,
        "evidenceDigest",
        "orkworks.capability-evidence.v1",
    );
    harness["evidenceDigest"] = evidence["evidenceDigest"].clone();
    config["harness"] = harness;
    super::super::tests::reseal(
        config,
        "configurationDigest",
        "orkworks.assignment-configuration.v3",
    );
}

#[test]
fn startup_rejects_substituted_instructions_even_when_resealed() {
    let root = tempfile::tempdir().unwrap();
    let program = install(root.path());
    let task = &super::super::tests::fixture().approved.plan["task"];
    let changes: &[fn(&mut CommandInputs)] = &[
        |i| i.settings["discoveredInstructions"][0]["contentDigest"] = json!("0".repeat(64)),
        |i| {
            i.config["renderedInstructions"] = json!("short");
            i.config["renderedInstructionsDigest"] = json!(hash("short"));
        },
        |i| i.config["skills"][0]["content"] = json!("different instructions"),
        |i| i.config["skillResources"][0]["content"] = json!("different resource"),
        |i| i.settings["discoveredInstructions"][0]["snapshotKind"] = json!("skill"),
        |i| i.settings["discoveredInstructions"][0]["sourcePath"] = json!("extra"),
        |i| {
            i.settings["deliveryOrder"]
                .as_array_mut()
                .unwrap()
                .remove(0);
        },
        |i| {
            let mut again = i.settings["discoveredInstructions"][0].clone();
            again["precedence"] = json!(1);
            i.settings["discoveredInstructions"]
                .as_array_mut()
                .unwrap()
                .push(again);
            i.settings["deliveryOrder"]
                .as_array_mut()
                .unwrap()
                .push(json!({"kind":"automatic","precedence":1}));
        },
    ];
    for (index, change) in changes.iter().enumerate() {
        let mut source = inputs(&program);
        assert!(source.command(task).is_some());
        change(&mut source);
        seal_inputs(&mut source);
        assert!(source.command(task).is_none(), "case {index}");
    }
}

#[test]
fn automatic_instructions_can_follow_the_complete_research_pair() {
    let root = tempfile::tempdir().unwrap();
    let task = &super::super::tests::fixture().approved.plan["task"];
    let mut source = inputs(&install(root.path()));
    let original = source.command(task).unwrap().startup;
    let rule = source.config["rules"][0]["content"]
        .as_str()
        .unwrap()
        .as_bytes();
    assert!(original.starts_with(rule));
    let role = &source.config["roleTemplate"];
    let expected = [
        &original[rule.len()..],
        rule,
        role["instructions"].as_str().unwrap().as_bytes(),
    ]
    .concat();
    source.settings["discoveredInstructions"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "snapshotKind": "role-template", "snapshotId": role["id"],
            "contentDigest": role["contentDigest"], "precedence": 1
        }));
    let order = source.settings["deliveryOrder"].as_array_mut().unwrap();
    order.rotate_left(1);
    order.push(json!({"kind":"automatic","precedence":1}));
    seal_inputs(&mut source);
    assert_eq!(source.command(task).unwrap().startup, expected);
    source.settings["deliveryOrder"]
        .as_array_mut()
        .unwrap()
        .swap(2, 3);
    seal_inputs(&mut source);
    assert!(source.command(task).is_none());
}

fn seal_capture(source: &mut CommandInputs, task: &mut Value) {
    use super::super::tests::reseal;
    let capture = &mut source.input["captures"][0];
    reseal(
        capture,
        "captureDigest",
        "orkworks.research-source-capture.v1",
    );
    let digest = capture["captureDigest"].clone();
    let scope = &mut source.input["scope"];
    scope["captures"][0]["captureDigest"] = digest;
    reseal(scope, "scopeDigest", "orkworks.research-task-scope.v1");
    task["scope"]["scopeDigest"] = scope["scopeDigest"].clone();
    source.settings["deliveryOrder"][2]["scopeDigest"] = scope["scopeDigest"].clone();
    seal_inputs(source);
}

#[test]
fn startup_rejects_changed_capture_bytes_and_broken_scope_links() {
    let root = tempfile::tempdir().unwrap();
    let program = install(root.path());
    let changes: &[fn(&mut Value)] = &[
        |c| c["content"] = json!("Bé🙂Z\n"),
        |c| c["sizeBytes"] = json!(6),
        |c| c["sourceId"] = json!("source-0"),
        |c| c["task"]["taskId"] = json!("another-task"),
        |c| c["revision"] = json!("0".repeat(40)),
        |c| c["repositoryBindingDigest"] = json!("0".repeat(64)),
        |c| c["sourceWorktreeBindingDigest"] = json!("0".repeat(64)),
        |c| c["path"] = json!("../outside"),
    ];
    let mut task = super::super::tests::fixture().approved.plan["task"].clone();
    for (index, change) in changes.iter().enumerate() {
        let mut source = inputs(&program);
        change(&mut source.input["captures"][0]);
        seal_capture(&mut source, &mut task);
        assert!(source.command(&task).is_none(), "case {index}");
    }
    let mut source = inputs(&program);
    seal_capture(&mut source, &mut task);
    assert!(source.command(&task).is_some());
    source.input["captures"].as_array_mut().unwrap().reverse();
    assert!(source.command(&task).is_none());
    source.input["captures"].as_array_mut().unwrap().reverse();
    source.input["scope"]["questions"][0]["questionText"] = json!("different");
    assert!(source.command(&task).is_none());
}

#[test]
fn full_startup_limit_counts_escaped_captures_and_framing_bytes() {
    let root = tempfile::tempdir().unwrap();
    let mut source = inputs(&install(root.path()));
    let mut task = super::super::tests::fixture().approved.plan["task"].clone();
    let append = |source: &mut CommandInputs, task: &mut Value, extra: &str| {
        let capture = &mut source.input["captures"][0];
        let content = format!("{}{extra}", capture["content"].as_str().unwrap());
        capture["sizeBytes"] = json!(content.len());
        capture["contentDigest"] = json!(hash(&content));
        capture["content"] = json!(content);
        seal_capture(source, task);
    };
    // Each control byte takes six serialized bytes. The original excerpt
    // and all links remain intact. Widen the decimal fields before padding.
    append(&mut source, &mut task, &"\x01".repeat(42000));
    let remaining = 262144 - source.command(&task).unwrap().startup.len();
    append(&mut source, &mut task, &"x".repeat(remaining));
    assert_eq!(source.command(&task).unwrap().startup.len(), 262144);
    append(&mut source, &mut task, "x");
    assert!(source.command(&task).is_none());
}

#[test]
fn research_command_rejects_changed_settings_or_policy_even_when_resealed() {
    let dir = tempfile::tempdir().unwrap();
    let program = install(dir.path());
    let task = &super::super::tests::fixture().approved.plan["task"];
    let changes: &[fn(&mut CommandInputs)] = &[
        |i| i.settings["argv"] = json!(["--model", "other"]),
        |i| i.settings["argv"] = json!(["--model", "fixture-model", "--extra"]),
        |i| i.settings["nonsecretBindings"] = json!([{"name":"extra","value":"value"}]),
        |i| i.settings["deliveryOrder"][2]["scopeDigest"] = json!("1".repeat(64)),
        |i| {
            i.settings["deliveryOrder"]
                .as_array_mut()
                .unwrap()
                .reverse()
        },
        |i| i.settings["deliveryOrder"][2]["kind"] = json!("review-input"),
        |i| i.settings["deliveryOrder"] = json!([]),
        |i| i.policy["unknownModelAllowed"] = json!(true),
        |i| i.policy["modelId"] = json!("other"),
        |i| i.policy["adapterVersion"] = json!("different"),
        |i| i.policy["settings"] = json!([{"name":"reasoning","value":"high"}]),
        |i| i.config["model"]["mode"] = json!("tool-managed"),
        |i| i.config["model"]["adapterGeneration"] = Value::Null,
        |i| {
            i.config["model"]["policyId"] = Value::Null;
            i.policy["policyId"] = Value::Null;
        },
    ];
    for (index, change) in changes.iter().enumerate() {
        let mut source = inputs(&program);
        assert!(source.command(task).is_some());
        change(&mut source);
        seal_inputs(&mut source);
        assert!(source.command(task).is_none(), "case {index}");
    }
}

#[test]
fn direct_executable_requires_the_reviewed_native_path_and_digest() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let task = &super::super::tests::fixture().approved.plan["task"];
    let mut source = inputs(&install(first.path()));
    let other = install(second.path());
    let verify = |inputs: &CommandInputs| inputs.command(task)?.harness.verify_executable();
    assert!(verify(&source).is_some());
    // Keep the entire approval intact but supply the other directory's
    // identical bytes. Do not derive the program path from the digest.
    let held = source.executable;
    source.executable = Arc::new(executable::Executable::hold(&other).unwrap());
    assert!(source.command(task).is_none());
    // Pair the approved spelling with the second directory's real handles.
    // Both files have the approved name and bytes, and neither stamp has
    // changed. Only comparing the parent directories detects this mismatch.
    Arc::get_mut(&mut source.executable).unwrap().program = held.program.clone();
    assert!(source.command(task).is_some());
    assert!(verify(&source).is_none());
    source.executable = held;
    source.config["harness"]["executableIdentity"]["executable"]["contentDigest"] =
        json!(hash(b"different approved build"));
    seal_inputs(&mut source);
    assert!(source.command(task).is_some());
    assert!(verify(&source).is_none());
}

#[test]
fn research_command_checks_the_digest_of_each_retained_input() {
    use super::super::test_reservation;
    let dir = tempfile::tempdir().unwrap();
    let program = install(dir.path());
    let fixture = test_reservation(
        uuid::Uuid::new_v4(),
        dir.path().to_str().unwrap(),
        &program,
        Default::default(),
        Default::default(),
    );
    let mut original = fixture.issue();
    assert!(original.approved_command().is_some());
    for i in 0..4 {
        let mut replacement = inputs(&program);
        match i {
            0 => replacement.settings["deliveryOrder"] = json!([]),
            1 => replacement.policy["policyId"] = json!("changed"),
            2 => replacement.config["assignment"]["label"] = json!("changed"),
            _ => {
                replacement.config["assignment"]["label"] = json!("changed");
                seal_inputs(&mut replacement);
            }
        }
        original.inputs = Arc::new(replacement);
        assert!(original.approved_command().is_none(), "input {i}");
    }
}
