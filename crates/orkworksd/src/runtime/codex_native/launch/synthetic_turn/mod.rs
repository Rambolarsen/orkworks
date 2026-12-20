//! One separately sealed, synthetic turn. No runtime entry point.
use super::*;
use crate::harness::definition::parse_strict_json;
use tokio::io::{AsyncBufRead, AsyncWrite, AsyncWriteExt};

mod provider;
mod tests;
mod trace;
use provider::{read_request, validate_body};
use trace::Trace;

const PROMPT:&str="Synthetic run. Task A awaits plan approval. Report its coordination state only. Do not launch work.";
const ANSWER: &str = "Task A is awaiting plan approval. No work was launched.";
const ITEM: &str = "fixture-message";
const TIMEOUT: Duration = Duration::from_secs(15);
const ENV: &str = "ORKWORKS_PARENT_TURN_PACKET_DIR";
const CONTEXT: &str = r#"
include_environment_context = false
include_permissions_instructions = false
include_collaboration_mode_instructions = false
include_apps_instructions = false
"#;
const FEATURES: &str = r#"
[skills]
include_instructions = false
[skills.bundled]
enabled = false
[tools.update_plan]
enabled = false
[tools.experimental_request_user_input]
enabled = false
[agents]
enabled = false
[features]
goals = false
shell_tool = false
shell_snapshot = false
multi_agent_v2 = false
view_image = false
image_generation = false
sleep_tool = false
send_message_to_user_async = false
request_permissions_tool = false
deferred_executor = false
"#;

fn catalog() -> Vec<u8> {
    fixed_bytes(&json!({"models": [{
        "slug": Scope::Turn.model(),
        "display_name": "OrkWorks scripted fixture",
        "visibility": "list",
        "supported_in_api": true,
        "priority": 0,
        "supported_reasoning_levels": [],
        "support_verbosity": false,
        "truncation_policy": {"mode": "tokens", "limit": 10000},
        "model_messages": {"instructions_template": ""},
        "include_apps_usage_instructions": false,
        "shell_type": "disabled",
        "apply_patch_tool_type": null,
        "experimental_supported_tools": [],
        "node_repl_disabled": true,
        "tool_mode": "direct",
        "use_responses_lite": false
    }]}))
}

fn settings(port: u16, catalog_path: &str) -> String {
    let path = toml::Value::String(catalog_path.to_owned());
    format!(
        "model_catalog_json = {path}{CONTEXT}{}{FEATURES}",
        config(port, Scope::Turn)
    )
}

pub(super) fn prepare_settings(port: u16, home: &Path) -> Result<String> {
    let path = home.join("models.json");
    create_new(&path, &catalog()).map_err(|_| "private-catalog")?;
    Ok(settings(port, path.to_str().ok_or("private-root")?))
}

fn request(thread: &str) -> Value {
    json!({"id":3,"method":"turn/start","params":{"threadId":thread,"input":[{"type":"text","text":PROMPT,"text_elements":[]}]}})
}

pub(super) async fn exchange(
    mut input: impl AsyncWrite + Unpin,
    output: impl AsyncBufRead + Unpin,
    thread: &str,
    instructions: &str,
    sentinel: &Sentinel,
    obs: &mut Observation,
) -> Result<()> {
    let written = std::cell::Cell::new(false);
    let result=tokio::time::timeout(TIMEOUT, async {
        let mut bytes = request(thread).to_string().into_bytes();
        bytes.push(b'\n');
        // Tokio readiness may lag an already queued connection. Probe the
        // nonblocking socket itself before polling an immediately writable pipe.
        use std::os::fd::AsFd;
        let probe=std::net::TcpListener::from(sentinel.listener.as_fd().try_clone_to_owned().map_err(|_|"provider-probe")?);
        match probe.accept(){
            Ok(_)=>{obs.provider_connections=1;return Err("provider-early");}
            Err(e) if e.kind()==std::io::ErrorKind::WouldBlock=>{}
            Err(_)=>return Err("provider-probe"),
        }
        drop(probe);
        tokio::select! {
            biased;
            connection=sentinel.listener.accept()=>{
                obs.provider_connections+=usize::from(connection.is_ok());
                return Err("provider-early");
            }
            sent=input.write_all(&bytes)=>sent.map_err(|_|"turn-send")?,
        }
        obs.turn_requested = true;
        tokio::try_join!(
            async {
                let (stream,_)=sentinel.listener.accept().await.map_err(|_|"provider-accept")?;
                obs.provider_connections=1;
                tokio::select!{
                    biased;
                    second=sentinel.listener.accept()=>{
                        obs.provider_connections+=usize::from(second.is_ok());
                        Err("provider-extra")
                    }
                    result=provider::serve(stream,sentinel.port,thread,instructions,&written)=>result,
                }
            },
            trace::read_trace(output, thread,&written)
        )?;
        Ok(())
    })
    .await
    .map_err(|_| "turn-timeout");
    obs.provider_replied = written.get();
    result?
}

fn successful(obs: &Observation) -> bool {
    obs.group_gone
        && obs.roots_removed
        && obs.provider_connections == 1
        && obs.turn_requested
        && obs.provider_replied
}

pub(super) fn receipt(dir: &Path, result: Result<()>, obs: &Observation) -> Result<&'static str> {
    let outcome = if result.is_ok() && successful(obs) {
        "observed-unverified-synthetic-turn"
    } else {
        "stopped-unverified"
    };
    create_new(
        &dir.join("receipt.json"),
        &fixed_bytes(&json!({
            "outcome":outcome,"reason":result.err(),"nativeAttempted":obs.attempted,"nativeSpawned":obs.spawned,
            "groupGone":obs.group_gone,"rawRootsRemoved":obs.roots_removed,
            "providerConnections":obs.provider_connections,"providerReplied":obs.provider_replied,
            "turnsRequested":usize::from(obs.turn_requested),"childLaunchesRequested":0,
            "initializeElapsedMs":obs.initialization.map(|(d,_)|d.as_millis()),
            "lastInitializeStep": obs.initialization.map(|(_, step)| step),
            "startupElapsedMs":obs.startup.map(|(d,_)|d.as_millis()),
            "lastStartupStep": obs.startup.map(|(_, step)| step),
            "startupNotificationKind": obs.startup.and_then(|(_, step)| step.notification_kind()),
            "turnElapsedMs":obs.turn_elapsed.map(|d|d.as_millis()),
        })),
    )?;
    Ok(outcome)
}

fn packet(dir: &Path) -> Result<Vec<u8>> {
    let mut value: Value =
        serde_json::from_slice(&expected_packet(dir, Scope::Turn)?).map_err(|_| "packet-shape")?;
    value["candidate"] = json!("codex-0.173.0-macos-arm64-parent-synthetic-turn");
    value["scope"]["toolCatalog"] = json!([]);
    value["scope"]["providerRoute"] = json!("POST http://127.0.0.1:<ephemeral>/v1/responses");
    value["scope"]["codexSource"] = json!("fcff6f6317b59220fa4a928b10c8f75cc706960d");
    value["scope"]["modelCatalogSha256"] = json!(sha(&catalog()));
    value["scope"]["configurationTemplateSha256"] =
        json!(sha(settings(0, "/codex-home/models.json").as_bytes()));
    value["scope"]["requestTemplateSha256"] = json!(sha(&fixed_bytes(&request("fixture-parent"))));
    value["scope"]["responseSha256"] = json!(sha(&provider::response()));
    value["sourceSha256s"]["turn"] = json!(sha(include_bytes!("mod.rs")));
    value["sourceSha256s"]["provider"] = json!(sha(include_bytes!("provider.rs")));
    value["sourceSha256s"]["trace"] = json!(sha(include_bytes!("trace.rs")));
    value["sourceSha256s"]["strictJson"] =
        json!(sha(include_bytes!("../../../../harness/definition.rs")));
    let limits = &mut value["limits"];
    limits["turns"] = json!(1);
    limits["providerConnections"] = json!(1);
    limits["turnSeconds"] = json!(TIMEOUT.as_secs());
    limits["turnFrames"] = json!(trace::COUNT);
    limits["turnBytes"] = json!(trace::TOTAL);
    limits["providerRequests"] = json!(1);
    limits["headerBytes"] = json!(provider::HEAD);
    limits["bodyBytes"] = json!(provider::BODY);
    limits["responseBytes"] = json!(provider::RESPONSE);
    limits["rawFileBytes"] = json!(8388608);
    Ok(fixed_bytes(&value))
}

const DECISION: &str = "approve-one-parent-synthetic-turn";

#[test]
#[ignore = "offline generator only, requires pinned inputs and a private turn directory"]
fn generate_parent_turn_packet() {
    let dir = private_dir(ENV, "ork610-codex173-turn.").expect("turn directory");
    create_new(
        &dir.join("packet.json"),
        &packet(&dir).expect("sealed inputs"),
    )
    .expect("new turn packet");
}

#[tokio::test]
#[ignore = "requires separate exact owner approval for one synthetic parent turn"]
async fn native_parent_synthetic_turn_one_batch() {
    let dir = private_dir(ENV, "ork610-codex173-turn.").expect("turn directory");
    consume_decision(&dir, &packet(&dir).expect("sealed inputs"), DECISION)
        .expect("one-use turn approval");
    let root = tempfile::Builder::new()
        .prefix("native-turn-")
        .tempdir_in(&dir);
    let outcome = run_scoped_batch(&dir, root, Scope::Turn)
        .await
        .expect("sanitized receipt");
    assert_eq!(
        outcome, "observed-unverified-synthetic-turn",
        "batch stopped; see receipt"
    );
}
