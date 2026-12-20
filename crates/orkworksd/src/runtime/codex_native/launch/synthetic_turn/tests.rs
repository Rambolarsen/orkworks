use super::*;

fn frames() -> Vec<Value> {
    let turn = json!({"id":"t","status":"inProgress","items":[]});
    let item = json!({"id":"fixture-message","type":"agentMessage","text":ANSWER});
    vec![
        json!({"id":3,"result":{"turn":turn}}),
        json!({"method":"turn/started","params":{"threadId":"p","turn":turn}}),
        json!({"method":"item/completed","params":{"threadId":"p","turnId":"t","item":item,"completedAtMs":1234}}),
        json!({"method":"turn/completed","params":{"threadId":"p","turn":{"id":"t","status":"completed","items":[item],"error":null}}}),
    ]
}

#[test]
fn only_correlated_complete_turn_is_evidence() {
    let check = |frames: Vec<Value>| {
        let mut trace = Trace::new("p");
        for frame in frames {
            trace.observe(frame)?;
        }
        trace.finish()
    };
    assert_eq!(check(frames()), Ok(()));
    for (i, path, value) in [
        (0, "/id", json!(2)),
        (1, "/params/threadId", json!("other")),
        (2, "/params/turnId", json!("other")),
        (2, "/params/item/type", json!("commandExecution")),
        (2, "/params/item/text", json!("other")),
        (2, "/method", json!("approval/request")),
        (3, "/params/turn/status", json!("failed")),
        (3, "/params/turn/error", json!({})),
        (3, "/params/turn/items/0/id", json!("other")),
    ] {
        let mut bad = frames();
        *bad[i].pointer_mut(path).unwrap() = value;
        assert!(check(bad).is_err(), "{path}");
    }
    for i in 0..4 {
        let mut bad = frames();
        let event = bad.remove(i);
        assert!(check(bad).is_err());
        let mut bad = frames();
        bad.insert(i, event);
        assert!(check(bad).is_err());
    }
}

fn body() -> Value {
    json!({"model":Scope::Turn.model(),"stream":true,"tools":[],"input":[
        {"type":"message","role":"developer","content":[{"type":"input_text","text":"rules"}]},
        {"type":"message","role":"user","content":[{"type":"input_text","text":PROMPT}]}
    ]})
}

#[test]
fn provider_uses_scripted_model_without_bundled_fallback() {
    let home = tempfile::Builder::new()
        .prefix("catalog 'quoted' ")
        .tempdir()
        .unwrap();
    let cfg: toml::Value = toml::from_str(&prepare_settings(1234, home.path()).unwrap()).unwrap();
    assert_eq!(cfg["model"].as_str(), Some("ork610-scripted"));
    assert_eq!(cfg["model_provider"].as_str(), Some("ork610-local"));
    assert_eq!(
        cfg["features"].get("goals").and_then(toml::Value::as_bool),
        Some(false)
    );
    assert!(!config(1234, Scope::Startup).contains("goals"));
    let path = home.path().join("models.json");
    assert_eq!(cfg["model_catalog_json"].as_str(), path.to_str());
    let bytes = fs::read(&path).unwrap();
    assert_eq!(bytes, catalog());
    let data: Value = serde_json::from_slice(&bytes).unwrap();
    let [model] = data["models"].as_array().unwrap().as_slice() else {
        panic!("expected one scripted model");
    };
    assert_eq!(model["slug"], "ork610-scripted");
    assert_eq!(model["model_messages"]["instructions_template"], "");
    assert_eq!(model["shell_type"], "disabled");
    assert_eq!(model["tool_mode"], "direct");
    assert_eq!(model.get("apply_patch_tool_type"), Some(&Value::Null));
    assert_eq!(model["experimental_supported_tools"], json!([]));
    assert_eq!(model["use_responses_lite"], false);
    assert!(prepare_settings(1234, home.path()).is_err());
    assert!(!config(1234, Scope::Startup).contains("model_catalog_json"));

    let mut request = body();
    request["model"] = json!("ork610-scripted");
    assert!(validate_body(&request, "rules").is_ok());
    request["model"] = json!("gpt-5.5");
    assert_eq!(validate_body(&request, "rules"), Err("provider-model"));
}

#[test]
fn provider_reports_only_fixed_setting_failures() {
    for (key, value, reason) in [
        ("model", json!("untrusted"), "provider-model"),
        ("stream", json!(false), "provider-stream"),
        (
            "tools",
            json!([{"name":"untrusted"}]),
            "provider-tools-nonempty",
        ),
        ("tools", Value::Null, "provider-tools-invalid"),
        (
            "previous_response_id",
            json!("untrusted"),
            "provider-previous-response",
        ),
    ] {
        let mut request = body();
        request[key] = value;
        assert_eq!(validate_body(&request, "rules"), Err(reason));
    }
}

#[test]
fn provider_rejects_unexpected_tools_without_echoing_them() {
    let mut request = body();
    request.as_object_mut().unwrap().remove("tools");
    assert_eq!(
        validate_body(&request, "rules"),
        Err("provider-tools-missing")
    );
    request["tools"] = json!({"private":"data"});
    assert_eq!(
        validate_body(&request, "rules"),
        Err("provider-tools-invalid")
    );
    request["tools"] = json!([{"type":"function","name":"private"}]);
    assert_eq!(
        validate_body(&request, "rules"),
        Err("provider-tools-nonempty")
    );
    request["tools"] = json!([
        {"type":"function","name":"get_goal"},
        {"type":"function","name":"create_goal"},
        {"type":"function","name":"update_goal"}
    ]);
    assert_eq!(
        validate_body(&request, "rules"),
        Err("provider-tools-goals")
    );
    request["tools"][1]["name"] = json!("private");
    assert_eq!(
        validate_body(&request, "rules"),
        Err("provider-tools-mixed-goals")
    );
    request["stream"] = json!(false);
    assert_eq!(validate_body(&request, "rules"), Err("provider-stream"));
}

#[test]
fn provider_requires_exact_instructions_and_prompt() {
    assert!(validate_body(&body(), "rules").is_ok());
    for (path, value) in [
        ("/input/0/content/0/text", json!("prefix rules")),
        ("/input/1/content/0/text", json!("other")),
        ("/input/0/role", json!("user")),
    ] {
        let mut bad = body();
        *bad.pointer_mut(path).unwrap() = value;
        assert!(validate_body(&bad, "rules").is_err(), "{path}");
    }
}

#[tokio::test]
async fn reject_ambiguous_or_authenticated_http() {
    for extra in [
        "Authorization: secret\r\n",
        "Content-Length: 2\r\n",
        "Transfer-Encoding: chunked\r\n",
        "Cookie: secret\r\n",
        "X-Api-Key: secret\r\n",
    ] {
        let request=format!("POST /v1/responses HTTP/1.1\r\nHost: 127.0.0.1:1234\r\nThread-Id: p\r\nContent-Type: application/json\r\n{extra}Content-Length: 2\r\n\r\n{{}}");
        assert!(read_request(request.as_bytes(), 1234, "p").await.is_err());
    }
}

#[test]
fn no_success_without_cleanup_or_complete_exchange() {
    let mut obs = Observation::default();
    assert!(!successful(&obs));
    obs.group_gone = true;
    obs.roots_removed = true;
    obs.provider_connections = 1;
    obs.turn_requested = true;
    obs.provider_replied = true;
    assert!(successful(&obs));
    obs.provider_connections = 2;
    assert!(!successful(&obs));
    obs.provider_connections = 1;
    obs.group_gone = false;
    assert!(!successful(&obs));
}

#[test]
fn startup_approval_cannot_spend_a_turn_and_turn_is_single_use() {
    let dir = tempfile::tempdir().unwrap();
    let packet = b"offline-test";
    let path = dir.path();
    create_new(&path.join("packet.json"), packet).unwrap();
    let approval = path.join("approval.json");
    create_new(&approval, &approval_bytes(packet)).unwrap();
    assert_eq!(
        consume_decision(path, packet, DECISION),
        Err("approval-mismatch")
    );
    assert!(!path.join("spent.json").exists());
    fs::write(
        approval,
        fixed_bytes(&json!({"decision":DECISION,"packetSha256":sha(packet)})),
    )
    .unwrap();
    assert!(consume_decision(path, b"other", DECISION).is_err());
    consume_decision(path, packet, DECISION).unwrap();
    assert!(consume_decision(path, packet, DECISION).is_err());
}

#[tokio::test(start_paused = true)]
async fn no_provider_times_out_without_retry() {
    let sentinel = Sentinel::start().await.unwrap();
    let (_writer, reader) = tokio::io::duplex(64);
    let mut obs = Observation::default();
    let result = exchange(
        tokio::io::sink(),
        tokio::io::BufReader::new(reader),
        "p",
        "rules",
        &sentinel,
        &mut obs,
    )
    .await;
    assert_eq!(result, Err("turn-timeout"));
    assert!(obs.turn_requested);
    assert_eq!(obs.provider_connections, 0);
}

#[tokio::test]
async fn queued_connection_stops_before_submission() {
    let sentinel = Sentinel::start().await.unwrap();
    let _early = tokio::net::TcpStream::connect(("127.0.0.1", sentinel.port))
        .await
        .unwrap();
    let mut obs = Observation::default();
    let mut sent = Vec::new();
    let result = exchange(
        &mut sent,
        tokio::io::empty(),
        "p",
        "rules",
        &sentinel,
        &mut obs,
    )
    .await;
    assert_eq!(result, Err("provider-early"));
    assert!(sent.is_empty());
    assert_eq!(obs.provider_connections, 1);
}

#[tokio::test]
async fn scripted_exchange_checks_actual_wire_and_rejects_second_connection() {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
    use tokio::net::TcpStream;
    for extra in [false, true] {
        let sentinel = Sentinel::start().await.unwrap();
        let port = sentinel.port;
        let (client, peer) = tokio::io::duplex(8192);
        let (rx, tx) = tokio::io::split(client);
        let (peer_rx, mut peer_tx) = tokio::io::split(peer);
        let mut obs = Observation::default();
        let run = exchange(tx, BufReader::new(rx), "p", "rules", &sentinel, &mut obs);
        let script = async {
            let mut line = String::new();
            BufReader::new(peer_rx).read_line(&mut line).await.unwrap();
            assert_eq!(serde_json::from_str::<Value>(&line).unwrap(), request("p"));
            let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            if extra {
                let _second = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
                let mut byte = [0];
                let _ = stream.read(&mut byte).await;
                return;
            }
            let data = body().to_string();
            let http=format!("POST /v1/responses HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nThread-Id: p\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{data}",data.len());
            stream.write_all(http.as_bytes()).await.unwrap();
            let mut reply = Vec::new();
            stream.read_to_end(&mut reply).await.unwrap();
            assert_eq!(reply, provider::response());
            drop(stream);
            let mut events = frames();
            events.insert(0,json!({"method":"thread/started","params":{"thread":{"id":"p","modelProvider":"ork610-local","turns":[],"status":{"type":"idle"}}}}));
            events.insert(3,json!({"method":"item/started","params":{"threadId":"p","turnId":"t","item":{"type":"agentMessage","id":ITEM,"text":""}}}));
            events.insert(4,json!({"method":"item/agentMessage/delta","params":{"threadId":"p","turnId":"t","itemId":ITEM,"delta":ANSWER}}));
            for event in events {
                peer_tx
                    .write_all(format!("{event}\n").as_bytes())
                    .await
                    .unwrap();
            }
        };
        let (result, ()) = tokio::join!(run, script);
        assert_eq!(result, if extra { Err("provider-extra") } else { Ok(()) });
        assert_eq!(obs.provider_connections, if extra { 2 } else { 1 });
        assert_eq!(obs.provider_replied, !extra);
    }
}

#[tokio::test]
async fn reject_duplicate_keys_truncation_and_overflow() {
    for data in [
        b"{\"id\":3,\"id\":3}\n".to_vec(),
        vec![b' '; trace::FRAME + 1],
        b"{}".to_vec(),
    ] {
        assert!(
            trace::read_trace(data.as_slice(), "p", &std::cell::Cell::new(true))
                .await
                .is_err()
        );
    }
    let huge = vec![b'x'; provider::HEAD + 1];
    assert!(read_request(huge.as_slice(), 1234, "p").await.is_err());
}

#[test]
fn extra_messages_and_content_are_not_the_fixture() {
    let mut additional = body();
    let extra = json!({"type":"input_text","text":"unreviewed"});
    additional["input"]
        .as_array_mut()
        .unwrap()
        .insert(1, json!({"type":"message","role":"user","content":[extra]}));
    assert_eq!(
        validate_body(&additional, "rules"),
        Err("provider-input-count")
    );
    let mut additional = body();
    additional["input"][0]["content"]
        .as_array_mut()
        .unwrap()
        .push(extra);
    assert_eq!(
        validate_body(&additional, "rules"),
        Err("provider-input-developer")
    );
}

#[tokio::test]
async fn cannot_claim_answer_before_provider_write() {
    use tokio::io::{AsyncBufReadExt, BufReader};
    let sentinel = Sentinel::start().await.unwrap();
    let (client, peer) = tokio::io::duplex(8192);
    let (rx, tx) = tokio::io::split(client);
    let (peer_rx, mut peer_tx) = tokio::io::split(peer);
    let mut obs = Observation::default();
    let run = exchange(tx, BufReader::new(rx), "p", "rules", &sentinel, &mut obs);
    let script = async {
        let mut line = String::new();
        BufReader::new(peer_rx).read_line(&mut line).await.unwrap();
        for event in frames() {
            peer_tx
                .write_all(format!("{event}\n").as_bytes())
                .await
                .unwrap();
        }
    };
    let (result, ()) = tokio::join!(run, script);
    assert_eq!(result, Err("turn-before-response"));
    assert!(!obs.provider_replied);
}

#[test]
fn synthetic_turn_disables_subagents_without_deprecated_multi_agent_key() {
    let cfg: toml::Value = toml::from_str(&settings(1234, "/fixture/models.json")).unwrap();

    assert!(cfg["features"].get("multi_agent").is_none());
    assert_eq!(cfg["agents"]["enabled"].as_bool(), Some(false));
    assert_eq!(cfg["features"]["multi_agent_v2"].as_bool(), Some(false));
}

#[test]
fn synthetic_turn_omits_skill_instructions_and_bundled_skills() {
    let cfg: toml::Value = toml::from_str(&settings(1234, "/fixture/models.json")).unwrap();
    let skills = cfg.get("skills").expect("synthetic skill settings");
    assert_eq!(skills["include_instructions"].as_bool(), Some(false));
    assert_eq!(skills["bundled"]["enabled"].as_bool(), Some(false));
    let startup: toml::Value = toml::from_str(&config(1234, Scope::Startup)).unwrap();
    assert!(startup.get("skills").is_none());
}

#[test]
fn context_switches_are_top_level_and_only_affect_the_turn() {
    let cfg: toml::Value = toml::from_str(&settings(1234, "/fixture/models.json")).unwrap();
    for key in [
        "include_environment_context",
        "include_permissions_instructions",
        "include_collaboration_mode_instructions",
        "include_apps_instructions",
    ] {
        assert_eq!(
            cfg.get(key).and_then(toml::Value::as_bool),
            Some(false),
            "{key}"
        );
        assert!(!config(1234, Scope::Startup).contains(key));
    }
}

#[test]
fn active_status_cannot_hide_an_approval_or_input_wait() {
    for flags in [
        json!([]),
        json!(["waitingOnApproval"]),
        json!(["waitingOnUserInput"]),
        Value::Null,
    ] {
        let mut trace = Trace::new("p");
        let status = json!({"method":"thread/status/changed","params":{"threadId":"p","status":{"type":"active","activeFlags":flags}}});
        let started = json!({"method":"thread/started","params":{"thread":{"id":"p","modelProvider":"ork610-local","turns":[],"status":status["params"]["status"]}}});
        assert_eq!(Trace::new("p").observe(started).is_ok(), flags == json!([]));
        assert_eq!(trace.observe(status).is_ok(), flags == json!([]));
    }
}

#[tokio::test]
async fn unstarted_phases_have_explicit_null_steps() {
    let dir = tempfile::tempdir().unwrap();
    let outcome = run_scoped_batch(
        dir.path(),
        Err(std::io::ErrorKind::PermissionDenied.into()),
        Scope::Turn,
    )
    .await
    .unwrap();
    assert_eq!(outcome, "stopped-unverified");
    let bytes = bounded_read(&dir.path().join("receipt.json")).unwrap();
    let receipt: Value = serde_json::from_slice(&bytes).unwrap();
    for field in [
        "startupNotificationKind",
        "lastInitializeStep",
        "lastStartupStep",
        "initializeElapsedMs",
        "startupElapsedMs",
    ] {
        assert_eq!(receipt.get(field), Some(&Value::Null), "{field}");
    }
}

#[test]
fn provider_accepts_only_role_appropriate_message_ids() {
    let mut request = body();
    let developer = "msg_019a11a1-1234-7000-8000-000000000001";
    let user = "msg_019a11a1-1234-7000-8000-000000000002";
    let admitted = "msg_input_019a11a1-1234-4000-8000-000000000003";
    request["input"][1]["id"] = json!(user);
    assert_eq!(validate_body(&request, "rules"), Ok(()));
    request["input"][0]["id"] = json!(developer);
    assert_eq!(validate_body(&request, "rules"), Ok(()));
    request["input"][1]["id"] = json!(admitted);
    assert_eq!(validate_body(&request, "rules"), Ok(()));

    for (path, value) in [
        ("/input/0/id", json!(admitted)),
        ("/input/1/id", json!(developer)),
        ("/input/1/id", json!("msg_untrusted")),
        (
            "/input/1/id",
            json!("msg_019a11a1-1234-4000-8000-000000000002"),
        ),
        (
            "/input/1/id",
            json!("msg_019a11a1-1234-7000-0000-000000000002"),
        ),
        ("/input/1/id", json!("019a11a1-1234-7000-8000-000000000002")),
        (
            "/input/1/id",
            json!("msg_019A11A1-1234-7000-8000-000000000002"),
        ),
        ("/input/1/id", Value::Null),
        ("/input/1/id", json!(123)),
    ] {
        let mut bad = request.clone();
        *bad.pointer_mut(path).unwrap() = value;
        assert_eq!(
            validate_body(&bad, "rules"),
            Err("provider-input-id"),
            "{path}"
        );
    }
    request["input"][0]["extra"] = json!(true);
    assert_eq!(
        validate_body(&request, "rules"),
        Err("provider-input-developer")
    );
}

#[test]
fn provider_distinguishes_input_failures_without_echoing_values() {
    assert_eq!(
        validate_body(&body(), ""),
        Err("provider-instructions-empty")
    );
    for (path, value, reason) in [
        ("/input", Value::Null, "provider-input-invalid"),
        ("/input", json!([]), "provider-input-count"),
        (
            "/input/0/content/0/text",
            json!("changed"),
            "provider-input-developer",
        ),
        ("/input/1/role", json!("developer"), "provider-input-user"),
        (
            "/input/1/content/0/text",
            json!("private"),
            "provider-input-user",
        ),
    ] {
        let mut request = body();
        *request.pointer_mut(path).unwrap() = value;
        assert_eq!(validate_body(&request, "rules"), Err(reason), "{path}");
    }
}
