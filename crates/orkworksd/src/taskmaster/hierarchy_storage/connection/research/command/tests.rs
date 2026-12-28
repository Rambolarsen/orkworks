use super::*;
use crate::harness::{
    definition::{BuiltinDocument, HarnessUserDocument, LaunchPatch, EMBEDDED_BUILTINS},
    registry::{resolve_document, ResolvedHarnessRegistry},
};
use crate::taskmaster::root_bootstrap::wire::raw;
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::json;
use std::sync::Arc;

// Never resolve a program on PATH or run a native harness in this fixture.
pub(crate) const PROGRAM: &str = if cfg!(windows) {
    r"C:\fixture\unverified\codex.exe"
} else {
    "/fixture/unverified/codex"
};

pub(crate) fn catalog() -> Arc<ResolvedHarnessRegistry> {
    let builtins = BuiltinDocument::parse(EMBEDDED_BUILTINS).unwrap();
    let mut doc = HarnessUserDocument::default();
    doc.overrides.entry("codex".into()).or_default().launch = Some(LaunchPatch {
        command: Some(PROGRAM.into()),
        ..Default::default()
    });
    Arc::new(resolve_document(&builtins, &doc).unwrap())
}

// Adapt the synthetic v3 source before sealing the plan. The shared golden
// vectors and their unverified status stay unchanged.
pub(in super::super) fn inputs() -> CommandInputs {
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
    let registry = catalog();
    let definition = &registry.get("codex").unwrap().definition;
    config["harness"]["harnessId"] = json!("codex");
    config["harness"]["definitionDigest"] = json!(raw(&json!(definition)).unwrap());
    config["harness"]["executableIdentity"]["executable"]["path"] =
        super::super::tests::native_path(PROGRAM);
    let mut inputs = CommandInputs {
        config,
        settings,
        policy,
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
fn research_command_rejects_changed_settings_or_policy_even_when_resealed() {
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
        let mut source = inputs();
        assert!(source.command(task).is_some());
        change(&mut source);
        seal_inputs(&mut source);
        assert!(source.command(task).is_none(), "case {index}");
    }
}

#[test]
fn research_command_checks_the_digest_of_each_retained_input() {
    use super::super::test_reservation;
    let dir = tempfile::tempdir().unwrap();
    let fixture = test_reservation(
        uuid::Uuid::new_v4(),
        dir.path().to_str().unwrap(),
        Default::default(),
        Default::default(),
    );
    let mut original = fixture.issue();
    assert!(original.approved_command().is_some());
    for i in 0..4 {
        let mut replacement = inputs();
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
