//! Explicitly enabled synthetic turns, confined to one loopback port on macOS.
use super::*;
use axum::{routing::post, Json, Router};
use serde_json::{json, Value};
use tokio::{net::TcpListener, sync::mpsc, task::JoinSet};

fn response(text: &str) -> String {
    [
        json!({"type":"response.created","response":{"id":"resp_fixture"}}),
        json!({"type":"response.output_item.done","item":{
            "id":"msg_fixture","type":"message","role":"assistant",
            "content":[{"type":"output_text","text":text}]
        }}),
        json!({"type":"response.completed","response":{"id":"resp_fixture","status":"completed"}}),
    ]
    .iter()
    .map(|event| format!("data: {event}\n\n"))
    .collect()
}

fn answer(schema: Option<&Value>) -> String {
    let Some(schema) = schema else {
        return "fixture-result".into();
    };
    let ids = schema
        .pointer("/properties/concepts/items/properties/conceptId/enum")
        .and_then(Value::as_array)
        .unwrap();
    let concepts: Vec<_> = ids
        .iter()
        .map(|id| {
            json!({
                "conceptId":id,"maturity":null,"rationale":"fixture",
                "nextStep":null,"evidencePaths":[]
            })
        })
        .collect();
    json!({"summary":"fixture-result","concepts":concepts,"recommendations":[]}).to_string()
}

impl Candidate {
    pub(super) async fn loopback_turn(
        &self,
        route: &Command,
        workspace: &Path,
        expected_model: &str,
        schema: Option<Value>,
    ) -> io::Result<()> {
        assert_eq!(route.get_program(), self.copy.path().join("bin/codex"));
        if !workspace.join(".git").exists() {
            probe_in(
                Command::new("/usr/bin/git").args(["init", "-q"]),
                4096,
                workspace,
            )
            .await?;
        }
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let port = listener.local_addr()?.port();
        let expected = answer(schema.as_ref());
        let stream = response(&expected);
        let (tx, mut rx) = mpsc::channel(2);
        let app = Router::new().route(
            "/v1/responses",
            post(move |Json(body): Json<Value>| {
                let _ = tx.try_send(body);
                let data = stream.clone();
                async move { ([("content-type", "text/event-stream")], data) }
            }),
        );
        let mut servers = JoinSet::new();
        servers.spawn(async move { axum::serve(listener, app).await });

        let home = private_dir()?;
        let scratch = private_dir()?;
        fs::write(
            home.path().join("config.toml"),
            format!(
                r#"model_provider="fixture"
model="gpt-5.3-codex"
[model_providers.fixture]
name="Fixture"
base_url="http://127.0.0.1:{port}/v1"
wire_api="responses"
env_key="FIXTURE_KEY"
request_max_retries=0
stream_max_retries=0
"#
            ),
        )?;
        // No fallback if Seatbelt fails. The shell supplies fixed stdin and passes
        // the original argv unchanged, with no interpolation into script text.
        let policy = format!(
            r#"(version 1)(allow default)(deny network*)(allow network-outbound (remote ip "localhost:{port}"))"#
        );
        let mut cmd = Command::new("/usr/bin/sandbox-exec");
        cmd.args([
            "-p",
            &policy,
            "/bin/sh",
            "-c",
            r#"printf fixture-only | "$@""#,
            "fixture",
        ])
        .arg(route.get_program())
        .args(route.get_args())
        .env_clear()
        .current_dir(workspace)
        .env("HOME", home.path())
        .env("CODEX_HOME", home.path())
        .env("TMPDIR", scratch.path())
        .env("PATH", "/usr/bin:/bin")
        .env("FIXTURE_KEY", "fake-only");
        let stdout = self
            .guarded(async {
                let output = run(
                    &mut cmd,
                    ProbePolicy {
                        max_bytes: 256 * 1024,
                        reject_overflow: true,
                        require_success: true,
                    },
                    Duration::from_secs(30),
                )
                .await
                .map_err(|e| io::Error::other(format!("loopback turn: {e:?}")))?;
                Ok(output.stdout)
            })
            .await?;
        let request = rx.try_recv().expect("expected one local model request");
        assert!(rx.try_recv().is_err());
        assert!(request["model"] == expected_model);
        assert!(request["input"].to_string().contains("fixture-only"));
        let stdout = String::from_utf8(stdout).map_err(|_| invalid())?;
        if let Some(schema) = schema {
            assert!(request.pointer("/text/format/schema") == Some(&schema));
            let text = crate::taskmaster::brain_analysis::fixture_codex_output(&stdout)
                .map_err(|_| invalid())?;
            assert!(text.trim() == expected);
        } else {
            assert!(stdout.trim() == expected);
        }
        Ok(())
    }
}
