// Run only as an appended test in Codex's disposable failure_policy_tests.rs.
#[tokio::test]
async fn native_approval_probe() {
    use HookRunStatus::{Blocked, Completed, Failed};
    use std::fs;

    // The shell records the reporter's actual exit even when the mailbox is absent.
    let reporter = format!(
        r#"env -i PATH=/usr/bin:/bin HOME="$PWD" ORKWORKS_SESSION_ID=session \
            ORKWORKS_REPORT_TOKEN=fixture ORKWORKS_CODEX_NATIVE_APPROVAL=1 \
            ORKWORKS_CODEX_SESSION_REPORT_DIR="$PWD/mailbox" \
            /bin/bash reporter.sh --marker orkworks:harness-integration:v2:codex \
            --event PreToolUse --hook-fingerprint {}
        result=$?
        printf '%s' "$result" > reporter.status
        exit "$result""#,
        "a".repeat(64)
    );
    let deny = "echo denied >&2; exit 2";
    const FLAT: &str = "collaborationspawn_agent";
    #[rustfmt::skip]
    let cases = [
        ("deny", "spawn_agent", deny, "continue", Some(Blocked)),
        ("alias", "Agent", deny, "continue", Some(Blocked)),
        ("empty", "spawn_agent", "exit 0", "block", Some(Completed)),
        ("timeout", "spawn_agent", "exec sleep 10", "continue", Some(Failed)),
        ("strict_timeout", "spawn_agent", "exec sleep 10", "block", Some(Blocked)),
        ("flat_exact", FLAT, deny, "block", Some(Blocked)),
        ("flat_writable", FLAT, reporter.as_str(), "block", Some(Completed)),
        ("flat_missing", FLAT, reporter.as_str(), "block", Some(Completed)),
        ("flat_full", FLAT, reporter.as_str(), "block", Some(Completed)),
        ("flat_bare", "spawn_agent", deny, "block", None),
        ("flat_alias", "Agent", deny, "block", None),
        ("other", FLAT, deny, "block", None),
        ("absent", "", deny, "block", None),
    ];
    for (case, matcher, command, policy, expected_status) in cases {
        let temp = tempdir().unwrap();
        let mailbox = temp.path().join("mailbox");
        let session_id = ThreadId::new();
        let slot = |index: usize| mailbox.join(format!("approval-{index:02}.json"));
        let is_reporter = command == reporter;
        if is_reporter {
            fs::copy(
                std::env::var_os("PROBE_REPORTER").expect("set PROBE_REPORTER"),
                temp.path().join("reporter.sh"),
            )
            .unwrap();
            if case != "flat_missing" {
                fs::create_dir(&mailbox).unwrap();
            }
            if case == "flat_full" {
                for index in 0..64 {
                    fs::write(slot(index), "occupied").unwrap();
                }
            }
        }
        let blocked = expected_status == Some(Blocked);
        let (tool, aliases) = if case.starts_with("flat_") {
            (FLAT, vec![])
        } else {
            ("spawn_agent", vec!["Agent".into()])
        };
        let timeout = if is_reporter { 10 } else { 1 };
        let groups = if matcher.is_empty() {
            json!([])
        } else {
            json!([{"matcher":matcher, "hooks":[{
                "type":"command", "command":command, "timeout":timeout, "onFailure":policy,
            }]}])
        };
        let hooks = serde_json::from_value(json!({"PreToolUse": groups})).unwrap();
        let stack = required_hooks_stack(
            ManagedHooksRequirementsToml {
                hooks,
                ..Default::default()
            },
            RequirementSource::LegacyManagedConfigTomlFromMdm,
        );
        let hooks = ClaudeHooksEngine::new(
            true,
            false,
            Some(&stack),
            vec![],
            vec![],
            command_runtime(CommandShell {
                program: "/bin/sh".into(),
                args: vec!["-c".into()],
            }),
            mcp_executor(),
        );
        assert!(hooks.required_load_errors().is_empty(), "{case}");
        assert!(hooks.warnings().is_empty(), "{case}");
        assert_eq!(hooks.handlers.len(), usize::from(!matcher.is_empty()));
        let outcome = hooks
            .run_pre_tool_use(PreToolUseRequest {
                session_id,
                turn_id: "turn".into(),
                subagent: None,
                cwd: AbsolutePathBuf::try_from(temp.path()).unwrap(),
                tool_cwd: None,
                tool_target_is_remote: None,
                transcript_path: None,
                model: "fixture".into(),
                permission_mode: "default".into(),
                tool_name: tool.into(),
                matcher_aliases: aliases,
                tool_use_id: "call".into(),
                parent_tool_use_id: None,
                tool_input: json!({"message":"fixture"}),
                review_only: false,
            })
            .await;
        assert_eq!(
            outcome.hook_events.len(),
            usize::from(expected_status.is_some())
        );
        if let Some(status) = expected_status {
            let event = &outcome.hook_events[0];
            assert_eq!(event.run.status, status, "{case}");
            if case.ends_with("timeout") {
                assert!(
                    event
                        .run
                        .entries
                        .iter()
                        .any(|entry| entry.text.contains("timed out")),
                    "{case}"
                );
            }
        }
        assert_eq!(outcome.should_block, blocked, "{case}");
        assert_eq!(outcome.block_reason.is_some(), blocked, "{case}");
        assert!(outcome.updated_input.is_none());
        if is_reporter {
            assert_eq!(
                fs::read_to_string(temp.path().join("reporter.status")).unwrap(),
                "0",
                "{case}"
            );
            match case {
                "flat_writable" => {
                    assert_eq!(fs::read_dir(&mailbox).unwrap().count(), 1);
                    let report: Value =
                        serde_json::from_slice(&fs::read(slot(0)).unwrap()).unwrap();
                    let observed = report["approval"]["observedAt"].as_str().unwrap();
                    assert!(observed.ends_with('Z'));
                    assert_eq!(
                        report,
                        json!({"approval":{
                            "event":"PreToolUse", "rootId":session_id.to_string(),
                            "turnId":"turn", "toolUseId":"call", "observedAt":observed,
                            "hookFingerprint":"a".repeat(64)
                        }})
                    );
                }
                "flat_missing" => assert!(!mailbox.try_exists().unwrap()),
                "flat_full" => {
                    assert_eq!(fs::read_dir(&mailbox).unwrap().count(), 64);
                    for index in 0..64 {
                        assert_eq!(fs::read_to_string(slot(index)).unwrap(), "occupied");
                    }
                }
                _ => unreachable!(),
            }
        }
        println!(
            "{case} events={} blocked={blocked}",
            outcome.hook_events.len()
        );
    }
}
