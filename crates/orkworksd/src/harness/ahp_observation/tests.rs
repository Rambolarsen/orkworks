use super::*;
use serde_json::json;

const A: &str = "file:///C:/fixture/A";
const ALIAS: &str = "file:///c:/fixture/A";
const B: &str = "file:///C:/fixture/B";
const SESSION: &str = "ahp-session:/one";
const SECOND: &str = "ahp-session:/two";

fn scope(host: &str, workspace: &str, dirs: &[&str]) -> Scope {
    Scope::new(host, workspace, dirs).expect("valid synthetic scope")
}

fn observer() -> Observer {
    Observer::new(scope("host-a", "workspace-a", &[A, ALIAS]))
}

fn send(o: &mut Observer, generation: u64, now: u64, value: Value) {
    o.receive(generation, now, value.to_string().as_bytes());
}

fn reply(request: &Value, result: Value) -> Value {
    json!({"jsonrpc":"2.0","id":request["id"],"result":result})
}

fn ready(o: &mut Observer, now: u64) -> u64 {
    let (generation, init) = o.connect(now).unwrap();
    send(
        o,
        generation,
        now,
        reply(&init, json!({"protocolVersion":"1.1.0"})),
    );
    generation
}

fn summary(resource: &str, status: u32, dirs: &[&str]) -> Value {
    json!({"resource":resource, "provider":"copilot", "status":status,
           "workingDirectories":dirs,"title":"identical synthetic title",
           "chats":[{"private":"discard"}]})
}

fn catalogue(o: &mut Observer, generation: u64, now: u64, items: Vec<Value>) {
    let request = o.list(now).unwrap();
    send(o, generation, now, reply(&request, json!({"items":items})));
}

fn state<'a>(o: &'a Observer, resource: &str) -> Option<&'a Attention> {
    o.view()?.2.get(resource)
}

fn notify(o: &mut Observer, generation: u64, now: u64, method: &str) {
    send(
        o,
        generation,
        now,
        json!({"jsonrpc":"2.0","method":method,
         "params":{"channel":"ahp-root://","session":SESSION,"changes":{"status":8}}}),
    );
}

#[test]
fn exact_root_only_allowlist() {
    let mut o = observer();
    assert!(o.list(0).is_none());
    let (generation, init) = o.connect(0).unwrap();
    assert_eq!(
        init,
        json!({"jsonrpc":"2.0","id":1,"method":"initialize",
        "params":{"channel":"ahp-root://","protocolVersions":["1.1.0"],
        "clientId":"synthetic-read-only-observer","initialSubscriptions":["ahp-root://"]}})
    );
    assert!(o.list(0).is_none());
    send(
        &mut o,
        generation,
        1,
        reply(&init, json!({"protocolVersion":"1.1.0"})),
    );
    assert_eq!(
        o.list(1).unwrap(),
        json!({"jsonrpc":"2.0","id":2,"method":"listSessions",
        "params":{"channel":"ahp-root://"}})
    );
    assert!(o.list(2).is_none());
    assert_eq!(
        o.close().unwrap(),
        json!({"jsonrpc":"2.0","method":"unsubscribe","params":{"channel":"ahp-root://"}})
    );
    assert!(o.view().is_none());
    assert!(o.list(3).is_none());
}

#[test]
fn unsupported_handshake_and_stale_id_never_enable_catalogue() {
    for version in ["0.3.0", "1.0.0", "1.2.0", "2.0.0"] {
        let mut o = observer();
        let (g, init) = o.connect(0).unwrap();
        send(
            &mut o,
            g,
            0,
            reply(&init, json!({"protocolVersion":version})),
        );
        assert!(o.list(0).is_none());
        assert!(o.view().is_none());
    }
    let mut o = observer();
    let (g, init) = o.connect(0).unwrap();
    send(
        &mut o,
        g,
        0,
        json!({"jsonrpc":"2.0","id":99,"result":{"protocolVersion":"1.1.0"}}),
    );
    assert!(o.list(0).is_none());
    send(
        &mut o,
        g,
        1,
        reply(&init, json!({"protocolVersion":"1.1.0"})),
    );
    assert!(o.list(1).is_some());
}

#[test]
fn exact_workspace_and_provider_matching_ignores_nonmatching_data() {
    let mut o = observer();
    let g = ready(&mut o, 0);
    let mut other_provider = summary("ahp-session:/p", 24, &[A]);
    other_provider["provider"] = json!("other");
    let mut missing = summary("ahp-session:/missing", 24, &[A]);
    missing
        .as_object_mut()
        .unwrap()
        .remove("workingDirectories");
    catalogue(
        &mut o,
        g,
        1,
        vec![
            summary(SESSION, 24, &[A]),
            summary(SECOND, 8, &[ALIAS]),
            summary("ahp-session:/other", 24, &[B]),
            summary("ahp-session:/ambiguous", 24, &[A, B]),
            summary("ahp-session:/remote", 24, &["file://other/C:/fixture/A"]),
            summary("ahp-session:/nonlocal", 24, &["vscode-remote://other/A"]),
            summary("ahp-session:/empty", 24, &[]),
            other_provider,
            missing,
        ],
    );
    let (host, workspace, rows) = o.view().unwrap();
    assert_eq!((host, workspace), ("host-a", "workspace-a"));
    assert_eq!(
        rows,
        &BTreeMap::from([
            (SESSION.to_owned(), Attention::NeedsYou),
            (SECOND.to_owned(), Attention::Working)
        ])
    );
}

#[test]
fn same_resource_other_host_or_workspace_does_not_inherit_state() {
    let mut o = observer();
    let g = ready(&mut o, 0);
    catalogue(&mut o, g, 1, vec![summary(SESSION, 24, &[A])]);
    assert_eq!(state(&o, SESSION), Some(&Attention::NeedsYou));
    o.select(scope("host-b", "workspace-b", &[B]));
    assert!(o.view().is_none());
    let next = ready(&mut o, 2);
    assert_ne!(g, next);
    catalogue(&mut o, next, 3, vec![summary(SESSION, 8, &[B])]);
    assert_eq!(o.view().unwrap().0, "host-b");
    assert_eq!(o.view().unwrap().1, "workspace-b");
    assert_eq!(state(&o, SESSION), Some(&Attention::Working));
}

#[test]
fn status_bits_distinguish_work_wait_and_no_attention() {
    let mut o = observer();
    let g = ready(&mut o, 0);
    for (status, expected) in [
        (8, Attention::Working),
        (40, Attention::Working),
        (24, Attention::NeedsYou),
        (56, Attention::NeedsYou),
        (0, Attention::None),
        (32, Attention::None),
    ] {
        catalogue(&mut o, g, 1, vec![summary(SESSION, status, &[A])]);
        assert_eq!(state(&o, SESSION), Some(&expected));
    }
    catalogue(&mut o, g, 1, vec![summary(SESSION, 16, &[A])]);
    assert!(o.view().is_none());
}

#[test]
fn disconnect_uses_fresh_level_for_resolved_removed_and_continuing_waits() {
    let mut o = observer();
    for items in [
        vec![summary(SESSION, 8, &[A])],
        vec![],
        vec![summary(SESSION, 24, &[A])],
    ] {
        let g = ready(&mut o, 0);
        catalogue(&mut o, g, 1, vec![summary(SESSION, 24, &[A])]);
        assert_eq!(state(&o, SESSION), Some(&Attention::NeedsYou));
        o.disconnect();
        assert!(o.view().is_none());
        let next = ready(&mut o, 2);
        let expected = if items.is_empty() {
            None
        } else if items[0]["status"] == 24 {
            Some(Attention::NeedsYou)
        } else {
            Some(Attention::Working)
        };
        catalogue(&mut o, next, 3, items);
        assert!(o.view().is_some());
        assert_eq!(state(&o, SESSION), expected.as_ref());
    }
}

#[test]
fn changed_catalogue_invalidates_current_and_inflight_reads() {
    let mut o = observer();
    let g = ready(&mut o, 0);
    catalogue(&mut o, g, 1, vec![summary(SESSION, 24, &[A])]);
    for method in [
        "root/sessionSummaryChanged",
        "root/sessionAdded",
        "root/sessionRemoved",
    ] {
        notify(&mut o, g, 2, method);
        assert!(o.view().is_none());
        let old = o.list(2).unwrap();
        notify(&mut o, g, 3, method);
        assert!(o.view().is_none());
        let current = o.list(3).unwrap();
        send(
            &mut o,
            g,
            4,
            reply(&old, json!({"items":[summary(SESSION,24,&[A])]})),
        );
        assert!(o.view().is_none());
        send(
            &mut o,
            g,
            4,
            reply(&current, json!({"items":[summary(SESSION,8,&[A])]})),
        );
        assert_eq!(state(&o, SESSION), Some(&Attention::Working));
    }
}

#[test]
fn stale_generation_cannot_restore_or_invalidate_current_view() {
    let mut o = observer();
    let old_g = ready(&mut o, 0);
    let old = o.list(1).unwrap();
    o.disconnect();
    let g = ready(&mut o, 2);
    let current = o.list(3).unwrap();
    send(
        &mut o,
        old_g,
        3,
        reply(&old, json!({"items":[summary(SESSION,24,&[A])]})),
    );
    assert!(o.view().is_none());
    send(
        &mut o,
        g,
        3,
        reply(&current, json!({"items":[summary(SESSION,8,&[A])]})),
    );
    notify(&mut o, old_g, 4, "root/sessionRemoved");
    assert_eq!(state(&o, SESSION), Some(&Attention::Working));
}

#[test]
fn invalid_catalogues_fail_closed_atomically() {
    let mut o = observer();
    let g = ready(&mut o, 0);
    let duplicate = summary(SESSION, 24, &[A]);
    let mut missing_status = summary(SESSION, 8, &[A]);
    missing_status.as_object_mut().unwrap().remove("status");
    for body in [
        json!({"items":[duplicate.clone(),duplicate]}),
        json!({"items":[summary("https://example.invalid/one",24,&[A])]}),
        json!({"items":[summary("ahp-session:/",24,&[A])]}),
        json!({"items":[missing_status]}),
        json!({"items":null}),
        json!({}),
        json!({"items":[],"nextCursor":null}),
        json!({"items":[],"nextCursor":"page-2"}),
    ] {
        catalogue(&mut o, g, 1, vec![summary(SESSION, 24, &[A])]);
        let req = o.list(2).unwrap();
        send(&mut o, g, 2, reply(&req, body));
        assert!(o.view().is_none());
        send(
            &mut o,
            g,
            3,
            reply(&req, json!({"items":[summary(SESSION,24,&[A])]})),
        );
        assert!(o.view().is_none());
    }
}

#[test]
fn reverse_requests_and_malformed_frames_invalidate_without_reply() {
    let mut o = observer();
    let g = ready(&mut o, 0);
    catalogue(&mut o, g, 1, vec![summary(SESSION, 24, &[A])]);
    send(
        &mut o,
        g,
        2,
        json!({"jsonrpc":"2.0","id":77,"method":"resource/read","params":{}}),
    );
    assert!(o.view().is_none());
    let req = o.list(2).unwrap();
    o.receive(g, 2, b"{not json}");
    send(
        &mut o,
        g,
        3,
        reply(&req, json!({"items":[summary(SESSION,24,&[A])]})),
    );
    assert!(o.view().is_none());
    let req = o.list(3).unwrap();
    let dup = format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":{},\"id\":{},\"result\":{{\"items\":[]}}}}",
        req["id"], req["id"]
    );
    o.receive(g, 3, dup.as_bytes());
    assert!(o.view().is_none());
}

#[test]
fn expiration_is_checked_at_reply_and_poll_even_without_a_timeout_callback() {
    let mut o = observer();
    let g = ready(&mut o, 0);
    let req = o.list(10).unwrap();
    send(
        &mut o,
        g,
        5010,
        reply(&req, json!({"items":[summary(SESSION,24,&[A])]})),
    );
    assert!(o.view().is_none());
    let req = o.list(5020).unwrap();
    o.expire(10020);
    send(&mut o, g, 10020, reply(&req, json!({"items":[]})));
    assert!(o.view().is_none());
    let req = o.list(10021).unwrap();
    send(
        &mut o,
        g,
        15020,
        reply(&req, json!({"items":[summary(SESSION,24,&[A])]})),
    );
    assert_eq!(state(&o, SESSION), Some(&Attention::NeedsYou));
}

#[test]
fn bounds_for_rows_resources_directories_and_message_bytes() {
    let mut o = observer();
    let g = ready(&mut o, 0);
    let rows: Vec<_> = (0..256)
        .map(|i| summary(&format!("ahp-session:/{i}"), 8, &[A]))
        .collect();
    catalogue(&mut o, g, 1, rows.clone());
    assert_eq!(o.view().unwrap().2.len(), 256);
    let mut over = rows;
    over.push(summary("ahp-session:/256", 8, &[A]));
    catalogue(&mut o, g, 2, over);
    assert!(o.view().is_none());
    let prefix = "ahp-session:/";
    let boundary = format!("{prefix}{}", "x".repeat(1024 - prefix.len()));
    catalogue(&mut o, g, 3, vec![summary(&boundary, 24, &[A])]);
    assert_eq!(state(&o, &boundary), Some(&Attention::NeedsYou));
    catalogue(&mut o, g, 3, vec![summary(&(boundary + "x"), 24, &[A])]);
    assert!(o.view().is_none());
    let directory = format!("file:///C:/{}", "x".repeat(4096 - "file:///C:/".len()));
    o.select(scope("host-a", "workspace-a", &[&directory]));
    let g = ready(&mut o, 4);
    catalogue(&mut o, g, 4, vec![summary(SESSION, 24, &[&directory])]);
    assert_eq!(state(&o, SESSION), Some(&Attention::NeedsYou));
    catalogue(
        &mut o,
        g,
        4,
        vec![summary(SESSION, 24, &[&(directory + "x")])],
    );
    assert!(o.view().is_none());
    let req = o.list(5).unwrap();
    let frame = reply(&req, json!({"items":[]})).to_string();
    let mut bytes = frame.into_bytes();
    bytes.resize(1024 * 1024, b' ');
    o.receive(g, 5, &bytes);
    assert!(o.view().is_some());
    let req = o.list(6).unwrap();
    let mut bytes = reply(&req, json!({"items":[]})).to_string().into_bytes();
    bytes.resize(1024 * 1024 + 1, b' ');
    o.receive(g, 6, &bytes);
    assert!(o.view().is_none());
}

#[test]
fn trusted_mapping_rejects_remote_or_over_budget_scope() {
    assert!(Scope::new("host", "workspace", &["file://other/C:/fixture/A"]).is_none());
    assert!(Scope::new("host", "workspace", &["vscode-remote://other/A"]).is_none());
    assert!(Scope::new("host", "workspace", &[]).is_none());
    assert!(Scope::new("host", "workspace", &[A; 257]).is_none());
}

#[test]
fn non_object_protocol_boundaries_cannot_enable_or_restore_attention() {
    for shape in [0, 1, 2, 3] {
        let mut o = observer();
        let (g, init) = o.connect(0).unwrap();
        let malformed = match shape {
            0 => json!(["2.0", init["id"], {"protocolVersion":"1.1.0"}]),
            1 => reply(&init, json!(["1.1.0"])),
            2 => reply(&init, json!({})),
            _ => reply(&init, json!({"protocolVersion":1})),
        };
        send(&mut o, g, 1, malformed);
        assert!(o.list(1).is_none(), "invalid handshake shape {shape}");
        assert!(o.view().is_none());
    }

    let mut o = observer();
    let g = ready(&mut o, 0);
    for shape in [0, 1, 2, 3] {
        let req = o.list(1).unwrap();
        let row = summary(SESSION, 24, &[A]);
        let reply = match shape {
            0 => json!(["2.0", req["id"], {"items":[row]}]),
            1 => reply(&req, json!([[row]])),
            2 => reply(&req, json!({"items":[[SESSION, "copilot", 24, [A]]]})),
            _ => reply(
                &req,
                json!({"items":[{"resource":SESSION,"provider":"copilot","status":"24","workingDirectories":[A]}]}),
            ),
        };
        send(&mut o, g, 1, reply);
        assert!(o.view().is_none(), "invalid catalogue shape {shape}");
    }

    let (g, init) = o.connect(2).unwrap();
    send(
        &mut o,
        g,
        2,
        json!({"jsonrpc":"2.0","method":"root/sessionAdded","params":["ahp-root://"]}),
    );
    send(
        &mut o,
        g,
        2,
        reply(&init, json!({"protocolVersion":"1.1.0"})),
    );
    assert!(o.list(3).is_none());
}

#[test]
fn uri_shape_is_not_corrected_or_normalized_into_an_identity() {
    let mut o = observer();
    let g = ready(&mut o, 0);
    for resource in [
        "ahp-session:/bad%",
        "ahp-session:/bad%zz",
        "ahp-session:/x/../one",
        "ahp-session:/x/%2e%2e/one",
        "ahp-session://host/one",
        "ahp-session:/one?query",
    ] {
        catalogue(&mut o, g, 1, vec![summary(resource, 24, &[A])]);
        assert!(o.view().is_none(), "accepted malformed resource {resource}");
    }
    catalogue(
        &mut o,
        g,
        2,
        vec![summary("ahp-session:/valid%20id", 24, &[A])],
    );
    assert_eq!(
        state(&o, "ahp-session:/valid%20id"),
        Some(&Attention::NeedsYou)
    );
    for uri in [
        "file:////other/share/A",
        "file:///C:/bad%",
        "file:///C:/bad%zz",
        "file:///C:/fixture/../A",
        "file:///C:/fixture/%2e%2e/A",
    ] {
        assert!(
            Scope::new("host", "workspace", &[uri]).is_none(),
            "accepted bad mapping {uri}"
        );
    }
}

#[test]
fn host_and_workspace_changes_independently_retire_pending_replies() {
    let mut o = observer();
    for (host, workspace, dir) in [("host-b", "workspace-a", A), ("host-b", "workspace-b", B)] {
        let old_g = ready(&mut o, 0);
        let old_request = o.list(1).unwrap();
        o.select(scope(host, workspace, &[dir]));
        assert!(o.view().is_none());
        let g = ready(&mut o, 2);
        let req = o.list(3).unwrap();
        send(
            &mut o,
            old_g,
            3,
            reply(&old_request, json!({"items":[summary(SESSION,24,&[A])]})),
        );
        assert!(o.view().is_none());
        send(
            &mut o,
            g,
            3,
            reply(&req, json!({"items":[summary(SESSION,8,&[dir])]})),
        );
        let (actual_host, actual_workspace, rows) = o.view().unwrap();
        assert_eq!((actual_host, actual_workspace), (host, workspace));
        assert_eq!(rows.get(SESSION), Some(&Attention::Working));
    }
}
