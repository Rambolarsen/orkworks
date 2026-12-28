// Run only as an appended test in Codex's disposable failure_policy_tests.rs.
#[tokio::test]
async fn native_approval_probe() {
    let temp = tempdir().unwrap();
    let deny = "echo denied >&2; exit 2";
    use HookRunStatus::{Blocked, Completed, Failed};
    const FLAT: &str = "collaborationspawn_agent";
    #[rustfmt::skip]
    let cases = [
        ("deny", "spawn_agent", deny, "continue", Some(Blocked)),
        ("alias", "Agent", deny, "continue", Some(Blocked)),
        ("empty", "spawn_agent", "exit 0", "block", Some(Completed)),
        ("timeout", "spawn_agent", "exec sleep 10", "continue", Some(Failed)),
        ("strict_timeout", "spawn_agent", "exec sleep 10", "block", Some(Blocked)),
        ("flat_exact", FLAT, deny, "block", Some(Blocked)),
        ("flat_bare", "spawn_agent", deny, "block", None),
        ("flat_alias", "Agent", deny, "block", None),
        ("other", FLAT, deny, "block", None),
        ("absent", "", deny, "block", None),
    ];
    for (case, matcher, command, policy, expected_status) in cases {
        let blocked = expected_status == Some(Blocked);
        let (tool, aliases) = if case.starts_with("flat_") {
            (FLAT, vec![])
        } else {
            ("spawn_agent", vec!["Agent".into()])
        };
        let groups = if matcher.is_empty() {
            json!([])
        } else {
            json!([{"matcher":matcher, "hooks":[{
                "type":"command", "command":command, "timeout":1, "onFailure":policy,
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
                session_id: ThreadId::new(),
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
        println!(
            "{case} events={} blocked={blocked}",
            outcome.hook_events.len()
        );
    }
}
