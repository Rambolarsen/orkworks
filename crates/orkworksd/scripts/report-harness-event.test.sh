#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "$0")" && pwd)"
reporter="$script_dir/report-harness-event.sh"
temp_dir="$(mktemp -d)"
real_python3="$(command -v python3)"
trap 'rm -rf "$temp_dir"' EXIT

python3 - "$script_dir/report-harness-event.ps1" <<'PY'
from pathlib import Path
import sys

guard = "$data.timestamp -is [ValueType] -and $data.timestamp -isnot [bool] -and $data.timestamp -isnot [DateTime]"
source = Path(sys.argv[1]).read_text()
if source.count(guard) != 2:
    raise SystemExit("PowerShell reporter must reject DateTime-parsed string timestamps in both lifecycle and notification events")
for field, expected in (("session_id", 2), ("sessionId", 1)):
    if source.count(f"Test-SafeHookString $data.{field}") != expected:
        raise SystemExit(f"PowerShell reporter must accept {field} only as a string")
PY

mkdir -p "$temp_dir/bin" "$temp_dir/home"
cat > "$temp_dir/bin/curl" <<'CURL'
#!/usr/bin/env bash
set -euo pipefail
output_path=""
request_body=""
config_stdin=""
while [ $# -gt 0 ]; do
  if [ "$1" = "--output" ] && [ $# -ge 2 ]; then
    output_path="$2"
    shift 2
  elif [ "$1" = "--config" ] && [ "$2" = "-" ]; then
    config_stdin="$(cat)"
    shift 2
  elif [ "$1" = "-d" ] && [ $# -ge 2 ]; then
    request_body="$2"
    shift 2
  else
    shift
  fi
done
if [ -n "${TEST_RESPONSE_BODY:-}" ] && [ "$output_path" != "/dev/null" ]; then
  printf '%s' "$TEST_RESPONSE_BODY"
fi
if [ -n "${TEST_CURL_BODIES_FILE:-}" ]; then
  printf '%s\n' "$request_body" >> "$TEST_CURL_BODIES_FILE"
fi
if [ -n "${TEST_CURL_CONFIGS_FILE:-}" ]; then
  printf '%s\n---\n' "$config_stdin" >> "$TEST_CURL_CONFIGS_FILE"
fi
if [ -n "${TEST_CURL_SEQUENCE_FILE:-}" ]; then
  response_status=$(head -n 1 "$TEST_CURL_SEQUENCE_FILE")
  sed '1d' "$TEST_CURL_SEQUENCE_FILE" > "$TEST_CURL_SEQUENCE_FILE.next"
  mv "$TEST_CURL_SEQUENCE_FILE.next" "$TEST_CURL_SEQUENCE_FILE"
  printf '%s' "$response_status"
else
  printf '%s' "${TEST_HTTP_STATUS:-204}"
fi
if [ "${TEST_CURL_EXIT:-0}" -ne 0 ]; then
  printf '%s\n' "${TEST_CURL_STDERR:-curl fixture failure}" >&2
fi
exit "${TEST_CURL_EXIT:-0}"
CURL
chmod +x "$temp_dir/bin/curl"
cat > "$temp_dir/bin/python3" <<'PYTHON'
#!/usr/bin/env bash
set -euo pipefail
if [ -n "${PYTHON3_CALLS_FILE:-}" ]; then
  printf 'call\n' >> "$PYTHON3_CALLS_FILE"
fi
exec "$REAL_PYTHON3" "$@"
PYTHON
chmod +x "$temp_dir/bin/python3"

run_reporter() {
  local reporter_harness="${2:-codex}"
  env -u ORKWORKS_CODEX_SESSION_REPORT_DIR PATH="$temp_dir/bin:$PATH" HOME="$temp_dir/home" \
    ORKWORKS_SESSION_ID="${3:-orkworks-session-secret}" \
    ORKWORKS_PORT='4567' \
    ORKWORKS_REPORT_TOKEN='report-token-secret' \
    ORKWORKS_PROMPT_HOOK_GENERATION='generation-secret' \
    attention_curl_exit=73 \
    session_curl_exit=74 \
    PYTHON3_CALLS_FILE="$temp_dir/python3-calls" \
    REAL_PYTHON3="$real_python3" \
    TEST_RESPONSE_BODY='response-body-secret' \
    TEST_CURL_STDERR='curl fixture failure' \
    TEST_HTTP_STATUS="${TEST_HTTP_STATUS:-204}" \
    TEST_CURL_EXIT="${TEST_CURL_EXIT:-0}" \
    TEST_CURL_BODIES_FILE="${TEST_CURL_BODIES_FILE:-}" \
    TEST_CURL_CONFIGS_FILE="${TEST_CURL_CONFIGS_FILE:-}" \
    bash "$reporter" --marker "orkworks:harness-integration:$reporter_harness" --event "$1"
}

diagnostic_file="$temp_dir/home/.orkworks/hook-scripts/report-harness-event-diagnostic.json"

printf '%s' '{"session_id":"codex-session-secret","source":"startup"}' |
  run_reporter SessionStart

printf '%s' '{"hook_event_name":"PermissionRequest","permission_mode":"default","turn_id":"turn-1","tool_name":"Bash","tool_use_id":"call-123","tool_input":{"command":"private-command-text"}}' |
  TEST_CURL_BODIES_FILE="$temp_dir/codex-posts" run_reporter PermissionRequest
printf '%s' '{"hook_event_name":"PostToolUse","permission_mode":"default","turn_id":"turn-1","tool_name":"Bash","tool_use_id":"call-123","tool_response":"private-response"}' |
  TEST_CURL_BODIES_FILE="$temp_dir/codex-posts" run_reporter PostToolUse
printf '%s' '{"session_id":"private-id","tool_input":"private-input"}' |
  TEST_CURL_BODIES_FILE="$temp_dir/codex-posts" run_reporter PreToolUse

python3 - "$temp_dir/codex-posts" <<'PY'
import json, pathlib, sys

post, = pathlib.Path(sys.argv[1]).read_text().splitlines()
body = json.loads(post)
assert body["event"] == "PermissionRequest"
assert body["status"] == "waiting_for_input"
assert body["source"] == "codex_hook"
assert set(body) == {"status", "observedAt", "source", "event"}
PY

test ! -e "$diagnostic_file"
mkdir -p "$(dirname "$diagnostic_file")"
printf 'legacy private evidence' > "$diagnostic_file"
touch -t 200101010101 "$diagnostic_file"
cp -p "$diagnostic_file" "$temp_dir/before-stop.json"
for owner in a b; do
  mkdir "$temp_dir/workspace-$owner"
  (
    cd "$temp_dir/workspace-$owner"
    printf '{"session_id":"private-native-%s","turn_id":"turn-%s","cwd":"workspace-%s"}' "$owner" "$owner" "$owner" |
      run_reporter PostToolUse codex "private-owner-$owner"
  )
done
printf '%s' '{"session_id":"private-native-b"}' | run_reporter Stop codex private-owner-b

python3 - <<'PY' | run_reporter PostToolUse
import json
print(json.dumps({"tool_use_id": "x" * 129}))
PY

printf '%s' '{not-json' | run_reporter PermissionRequest

printf '%s' '{"hook_event_name":"PostToolUse","turn_id":"turn-new"}' |
  run_reporter PostToolUse

: > "$temp_dir/python3-calls"
printf '%s' '{"session_id":"codex-session-secret"}' |
  run_reporter UserPromptSubmit
python_calls="$(wc -l < "$temp_dir/python3-calls")"
if [ "$python_calls" -ne 3 ]; then
  printf 'Expected 3 Python startups for a Codex turn hook, got %s\n' "$python_calls" >&2
  exit 1
fi

TEST_HTTP_STATUS=403 TEST_CURL_EXIT=0 \
  printf '%s' '{"session_id":"codex-session-secret"}' |
  TEST_HTTP_STATUS=403 TEST_CURL_EXIT=0 run_reporter UserPromptSubmit

TEST_HTTP_STATUS=000 TEST_CURL_EXIT=7 \
  printf '%s' '{"session_id":"codex-session-secret"}' |
  TEST_HTTP_STATUS=000 TEST_CURL_EXIT=7 run_reporter UserPromptSubmit

printf '%s' '{"event":"SessionStart","session_id":17}' |
  run_reporter SessionStart

printf '%s' '{"session_id":"codex-session-secret"}' |
  env -u ORKWORKS_SESSION_ID -u ORKWORKS_PORT -u ORKWORKS_REPORT_TOKEN \
    PATH="$temp_dir/bin:$PATH" HOME="$temp_dir/home" REAL_PYTHON3="$real_python3" \
    bash "$reporter" --marker 'orkworks:harness-integration:codex' --event Stop

cmp "$diagnostic_file" "$temp_dir/before-stop.json"
test ! "$diagnostic_file" -nt "$temp_dir/before-stop.json"
test ! -e "$temp_dir/home/.orkworks/hook-scripts/report-harness-event-diagnostic.lock"
codex_stderr="$(printf '%s' '{"session_id":"codex-session-secret"}' |
  TEST_HTTP_STATUS=000 TEST_CURL_EXIT=7 run_reporter UserPromptSubmit codex 2>&1)"
if [ -n "$codex_stderr" ]; then
  printf 'Codex curl errors should stay silent, got: %s\n' "$codex_stderr" >&2
  exit 1
fi

expected_errors='curl fixture failure'
claude_stderr="$(printf '%s' '{"hook_event_name":"Notification","session_id":"claude-session-secret","notification_type":"permission_prompt"}' |
  TEST_HTTP_STATUS=000 TEST_CURL_EXIT=7 run_reporter Notification claude-code 2>&1)"
if [ "$claude_stderr" != "$expected_errors" ]; then
  printf 'Claude curl errors should remain visible, got: %s\n' "$claude_stderr" >&2
  exit 1
fi

copilot_stderr="$(printf '%s' '{"sessionId":"copilot-session-secret","notificationType":"permission_prompt"}' |
  TEST_HTTP_STATUS=000 TEST_CURL_EXIT=7 run_reporter notification copilot 2>&1)"
if [ "$copilot_stderr" != "$expected_errors" ]; then
  printf 'Copilot curl errors should remain visible, got: %s\n' "$copilot_stderr" >&2
  exit 1
fi

request_bodies_file="$temp_dir/prompt-request-bodies.jsonl"
curl_configs_file="$temp_dir/curl-configs.txt"
printf '%s' '{"hook_event_name":"Notification","session_id":"claude-session-secret","notification_type":"permission_prompt","cwd":"/harness-reported/claude"}' |
  TEST_HTTP_STATUS=202 TEST_CURL_BODIES_FILE="$request_bodies_file" TEST_CURL_CONFIGS_FILE="$curl_configs_file" run_reporter Notification claude-code
printf '%s' '{"sessionId":"copilot-session-secret","notification_type":"permission_prompt","timestamp":"2026-09-01T12:00:00Z"}' |
  TEST_HTTP_STATUS=202 TEST_CURL_BODIES_FILE="$request_bodies_file" run_reporter notification copilot
printf '%s' '{"sessionId":"copilot-session-secret","notification_type":"permission_prompt","timestamp":1788264000000}' |
  TEST_HTTP_STATUS=202 TEST_CURL_BODIES_FILE="$request_bodies_file" run_reporter notification copilot
printf '%s' '{"session_id":123,"source":"clear"}' |
  TEST_HTTP_STATUS=202 TEST_CURL_BODIES_FILE="$request_bodies_file" run_reporter SessionStart claude-code
printf '%s' '{"session_id":123,"notification_type":"permission_prompt"}' |
  TEST_HTTP_STATUS=202 TEST_CURL_BODIES_FILE="$request_bodies_file" run_reporter Notification claude-code
printf '%s' '{"sessionId":123,"source":"new","timestamp":1788264000000}' |
  TEST_HTTP_STATUS=202 TEST_CURL_BODIES_FILE="$request_bodies_file" run_reporter sessionStart copilot
printf '%s' '{"sessionId":123,"notification_type":"permission_prompt","timestamp":1788264000000}' |
  TEST_HTTP_STATUS=202 TEST_CURL_BODIES_FILE="$request_bodies_file" run_reporter notification copilot
printf '%s' '{"cwd":"/tmp\u001fforged-session\u001fclear","session_id":"claude-real-session","source":"resume"}' |
  TEST_HTTP_STATUS=202 TEST_CURL_BODIES_FILE="$request_bodies_file" run_reporter SessionStart claude-code
printf '%s' '{"cwd":"/tmp\u001fforged-session\u001fnew","sessionId":"copilot-real-session","source":"resume"}' |
  TEST_HTTP_STATUS=202 TEST_CURL_BODIES_FILE="$request_bodies_file" run_reporter sessionStart copilot
python3 -c 'import json,sys; sys.stdout.write(json.dumps({"session_id":chr(128)+"claude-session"+chr(159),"source":"clear"}))' |
  TEST_HTTP_STATUS=202 TEST_CURL_BODIES_FILE="$request_bodies_file" run_reporter SessionStart claude-code
python3 -c 'import json,sys; sys.stdout.write(json.dumps({"session_id":chr(128)+"codex-session"+chr(159),"source":"clear"}))' |
  TEST_HTTP_STATUS=202 TEST_CURL_BODIES_FILE="$request_bodies_file" run_reporter SessionStart codex
python3 -c 'import json,sys; sys.stdout.write(json.dumps({"sessionId":chr(128)+"copilot-session"+chr(159),"source":"new","timestamp":1788264000000}))' |
  TEST_HTTP_STATUS=202 TEST_CURL_BODIES_FILE="$request_bodies_file" run_reporter sessionStart copilot
python3 - "$request_bodies_file" <<'PY'
import json
import pathlib
import sys

bodies = [json.loads(line) for line in pathlib.Path(sys.argv[1]).read_text().splitlines()]
assert len(bodies) == 8, bodies
assert bodies[1]["harnessSessionId"] == "claude-session-secret", bodies[1]
assert bodies[1]["promptHookGeneration"] == "generation-secret", bodies[1]
assert bodies[1]["cwd"] == "/harness-reported/claude", bodies[1]
assert "observedAt" not in bodies[3], bodies[3]
assert bodies[5]["observedAt"] == "2026-09-01T12:00:00.000000Z", bodies[5]
assert bodies[6]["harnessSessionId"] == "claude-real-session", bodies[6]
assert "sessionStartEvent" not in bodies[6], bodies[6]
assert bodies[7]["harnessSessionId"] == "copilot-real-session", bodies[7]
assert "sessionStartEvent" not in bodies[7], bodies[7]
PY
python3 - "$curl_configs_file" <<'PY'
import pathlib
import sys

configs = pathlib.Path(sys.argv[1]).read_text()
assert configs.count('Authorization: Bearer report-token-secret') == 2, configs
assert 'Content-Type: application/json' in configs, configs
PY
python3 - "$script_dir/report-harness-event.ps1" <<'PY'
from pathlib import Path
import sys

source = Path(sys.argv[1]).read_text()
claude_guard = '$data.source -is [string] -and'
claude_clear = '[string]::Equals($data.source, "clear", [StringComparison]::Ordinal)'
copilot_guard = '(Test-SafeHookString $data.source) -and $data.source -ceq "new"'
if not 0 <= source.find(claude_guard) < source.find(claude_clear):
    raise SystemExit("PowerShell must check the Claude source type before comparing it exactly")
if copilot_guard not in source:
    raise SystemExit("PowerShell must reject array-valued Copilot lifecycle sources")
PY

printf 'Codex hook reporter diagnostic tests passed.\n'

# Synthetic Copilot camelCase fixtures, matching the immutable primary contract
# recorded in docs/agents/harness-integration-contracts.md. They are transport
# checks, not live CLI/version qualification. Never forward prompt contents.
copilot_bodies="$temp_dir/copilot-turn-bodies.jsonl"
printf '%s' '{"sessionId":"copilot-session-secret","timestamp":1788264000000,"prompt":"private-prompt","cwd":"/copilot/cwd"}' |
  TEST_HTTP_STATUS=200 TEST_CURL_BODIES_FILE="$copilot_bodies" run_reporter userPromptSubmitted copilot
python3 - "$copilot_bodies" <<'PY'
import json, pathlib, sys
bodies = [json.loads(line) for line in pathlib.Path(sys.argv[1]).read_text().splitlines()]
assert len(bodies) == 2, bodies
assert bodies[0]['harnessSessionId'] == 'copilot-session-secret'
assert bodies[1] == {
    'status': 'working', 'source': 'copilot_hook', 'event': 'userPromptSubmitted',
    'harnessSessionId': 'copilot-session-secret', 'promptHookGeneration': 'generation-secret',
    'observedAt': '2026-09-01T12:00:00.000000Z', 'cwd': '/copilot/cwd',
}, bodies[1]
assert 'private-prompt' not in json.dumps(bodies)
PY
# Failed identity registration aborts attention; invalid source timestamps and
# unapproved completion/tool events never generate a working/idle transition.
for event in userPromptSubmitted agentStop postToolUse; do
  printf '%s' '{"sessionId":"copilot-session-secret","timestamp":1788264000000}' |
    TEST_HTTP_STATUS=403 TEST_CURL_BODIES_FILE="$copilot_bodies" run_reporter "$event" copilot
done
for timestamp in null true '"2026-09-01T12:00:00Z"' '"1788264000000"'; do
  printf '{"sessionId":"copilot-session-secret","timestamp":%s}' "$timestamp" |
    TEST_HTTP_STATUS=200 TEST_CURL_BODIES_FILE="$copilot_bodies" run_reporter userPromptSubmitted copilot
done
for kind in agent_idle agent_completed shell_completed shell_detached_completed unknown; do
  printf '{"sessionId":"copilot-session-secret","timestamp":1788264000000,"notification_type":"%s"}' "$kind" |
    TEST_HTTP_STATUS=200 TEST_CURL_BODIES_FILE="$copilot_bodies" run_reporter notification copilot
done
python3 - "$copilot_bodies" <<'PY'
import json, pathlib, sys
bodies = [json.loads(line) for line in pathlib.Path(sys.argv[1]).read_text().splitlines()]
assert sum('status' in body for body in bodies) == 1, bodies
PY

# Claude mapping transport is a synthetic match to ADR 0073. It is not a
# captured live payload or installed-version verification.
claude_bodies="$temp_dir/claude-turn-bodies.jsonl"
for kind in permission_prompt elicitation_dialog elicitation_url_dialog idle_prompt elicitation_response elicitation_complete; do
  printf '{"hook_event_name":"Notification","session_id":"claude-native","notification_type":"%s","message":"private-question"}' "$kind" |
    TEST_HTTP_STATUS=200 TEST_CURL_BODIES_FILE="$claude_bodies" run_reporter Notification claude-code
done
printf '%s' '{"hook_event_name":"UserPromptSubmit","session_id":"claude-native","prompt":"private-submission","prompt_id":"01234567-89AB-4CDE-8123-456789ABCDEF"}' |
  TEST_HTTP_STATUS=200 TEST_CURL_BODIES_FILE="$claude_bodies" run_reporter UserPromptSubmit claude-code
python3 - "$claude_bodies" <<'CLAUDE'
import json, pathlib, sys
bodies=[json.loads(line) for line in pathlib.Path(sys.argv[1]).read_text().splitlines()]
attention=[b for b in bodies if 'status' in b]
assert [b['status'] for b in attention] == ['waiting_for_input']*3+['idle','working','working','working'], attention
assert len(bodies) == 14, bodies
for i in range(0,len(bodies),2):
    assert bodies[i]['harnessSessionId'] == 'claude-native'
    assert bodies[i+1]['harnessSessionId'] == 'claude-native'
    assert bodies[i+1]['promptHookGeneration'] == 'generation-secret'
assert 'private-question' not in json.dumps(bodies)
assert 'private-submission' not in json.dumps(bodies)
import hashlib
prompt = '01234567-89ab-4cde-8123-456789abcdef'
digest = hashlib.sha256(b'orkworks:claude-prompt:v1\0generation-secret\0' + prompt.encode()).hexdigest()
assert prompt not in json.dumps(bodies).lower()
assert bodies[-1]['claudePromptDigest'] == digest
assert all('claudePromptDigest' not in b for b in bodies[:-1])
CLAUDE
for payload in \
  '{"session_id":"claude-native","notification_type":"permission_prompt"}' \
  '{"hook_event_name":"Stop","session_id":"claude-native","notification_type":"permission_prompt"}' \
  '{"hook_event_name":42,"session_id":"claude-native","notification_type":"permission_prompt"}' \
  '{"hook_event_name":"Notification","session_id":"claude-native","notification_type":42}' \
  '{"hook_event_name":"Notification","session_id":"claude-native","notification_type":"agent_needs_input"}' \
  '{"hook_event_name":"Notification","session_id":"claude-native","notification_type":"unknown"}'; do
  printf '%s' "$payload" | TEST_HTTP_STATUS=200 TEST_CURL_BODIES_FILE="$claude_bodies" run_reporter Notification claude-code
done
for event in PreToolUse PostToolUse Stop; do
  printf '{"hook_event_name":"%s","session_id":"claude-native"}' "$event" |
    TEST_HTTP_STATUS=200 TEST_CURL_BODIES_FILE="$claude_bodies" run_reporter "$event" claude-code
done
printf '%s' '{"hook_event_name":"UserPromptSubmit","session_id":"claude-native"}' |
  TEST_HTTP_STATUS=403 TEST_CURL_BODIES_FILE="$claude_bodies" run_reporter UserPromptSubmit claude-code
python3 - "$claude_bodies" <<'CLAUDE'
import json, pathlib, sys
bodies=[json.loads(line) for line in pathlib.Path(sys.argv[1]).read_text().splitlines()]
assert sum('status' in b for b in bodies) == 7, bodies
CLAUDE

# A clear end is only an observation. It must never fall through to registration.
end_bodies="$temp_dir/clear-end"
for payload in \
  '{"hook_event_name":"SessionEnd","session_id":"claude-native","reason":"clear","cwd":"private"}' \
  '{"hook_event_name":"SessionEnd","session_id":"claude-native","reason":"resume"}' \
  '{"hook_event_name":"SessionStart","session_id":"claude-native","reason":"clear"}' \
  '{"hook_event_name":"SessionEnd","session_id":"claude-native","reason":"clear","agent_id":null}' \
  '{"hook_event_name":"SessionEnd","session_id":"claude-native","reason":"clear","source":"clear"}'; do
  printf '%s' "$payload" | TEST_HTTP_STATUS=202 TEST_CURL_BODIES_FILE="$end_bodies" reporter="$script_dir/report-claude-clear-end.sh" run_reporter SessionEnd claude-code
done
python3 - "$end_bodies" <<'CLAUDE'
import json, pathlib, sys
bodies=[json.loads(line) for line in pathlib.Path(sys.argv[1]).read_text().splitlines()]
assert bodies == [dict(harnessSessionId="claude-native", source="claude_clear_end", confidence=0.98,
                      promptHookGeneration="generation-secret")], "invalid clear-end observation"
CLAUDE

# Native approval transport keeps scalar evidence private; legacy attention is
# the fallback whenever the owned marker/proof or atomic publish is absent.
mkdir -p "$temp_dir/native-mailbox"
run_native_reporter() {
  env PATH="$temp_dir/bin:$PATH" HOME="$temp_dir/home" \
    REAL_PYTHON3="$real_python3" ORKWORKS_SESSION_ID='orkworks-session-secret' \
    ORKWORKS_PORT=4567 ORKWORKS_REPORT_TOKEN='report-token-secret' \
    ORKWORKS_CODEX_NATIVE_APPROVAL="${NATIVE_MARKER:-1}" \
    ORKWORKS_CODEX_SESSION_REPORT_DIR="${NATIVE_MAILBOX:-$temp_dir/native-mailbox}" \
    TEST_CURL_BODIES_FILE="$temp_dir/native-http" \
    bash "$reporter" --marker 'orkworks:harness-integration:v2:codex' \
      --event "$1" --hook-fingerprint "${NATIVE_FINGERPRINT:-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa}"
}
for event in PreToolUse PermissionRequest PostToolUse; do
  printf '%s' '{"session_id":"root-1","turn_id":"turn-1","tool_use_id":"tool-1","tool_input":{"command":"command-secret"},"tool_response":"response-secret"}' | run_native_reporter "$event"
done
python3 - "$temp_dir/native-mailbox" "$temp_dir/native-http" <<'NATIVE'
import json, pathlib, re, sys
files = list(pathlib.Path(sys.argv[1]).glob('*.json'))
records = [json.loads(p.read_text()) for p in files]
approvals = [r['approval'] for r in records if 'approval' in r]
assert len(approvals) == 3, records
assert not pathlib.Path(sys.argv[2]).exists(), 'native permission must not POST immediate attention'
assert {a['event'] for a in approvals} == {'PreToolUse', 'PermissionRequest', 'PostToolUse'}
for a in approvals:
    assert set(a) == {'rootId','turnId','toolUseId','event','observedAt','hookFingerprint'}, a
    assert a['rootId'] == 'root-1' and a['turnId'] == 'turn-1' and a['toolUseId'] == 'tool-1'
    assert re.fullmatch(r'\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{6}Z', a['observedAt']), a
assert len({a['observedAt'] for a in approvals}) == 3
for p in files:
    assert p.stat().st_size <= 4096
    for secret in ('report-token-secret', 'command-secret', 'response-secret', 'orkworks-session-secret'):
        assert secret not in p.read_text(), secret
NATIVE
# Missing correlation is transported as null; required invalid proof falls back.
printf '%s' '{"session_id":"root-1","turn_id":{},"tool_use_id":"bad id"}' | run_native_reporter PermissionRequest
python3 - "$temp_dir/native-mailbox" <<'NATIVE'
import json, pathlib, sys
records = [json.loads(p.read_text()).get('approval') for p in pathlib.Path(sys.argv[1]).glob('*.json')]
assert any(r and r['event'] == 'PermissionRequest' and r['turnId'] is None and r['toolUseId'] is None for r in records)
NATIVE
for mode in missing-mailbox invalid-root invalid-fingerprint no-marker; do
  case "$mode" in
    missing-mailbox) printf '%s' '{"session_id":"root-1"}' | NATIVE_MAILBOX="$temp_dir/absent" run_native_reporter PermissionRequest ;;
    invalid-root) printf '%s' '{"session_id":"bad root"}' | run_native_reporter PermissionRequest ;;
    invalid-fingerprint) printf '%s' '{"session_id":"root-1"}' | NATIVE_FINGERPRINT=bad run_native_reporter PermissionRequest ;;
    no-marker) printf '%s' '{"session_id":"root-1"}' | NATIVE_MARKER=0 run_native_reporter PermissionRequest ;;
  esac
done
python3 - "$temp_dir/native-http" <<'NATIVE'
import json, pathlib, sys
bodies = [json.loads(l) for l in pathlib.Path(sys.argv[1]).read_text().splitlines()]
waits = [b for b in bodies if b.get('status') == 'waiting_for_input']
assert len(waits) == 4, bodies
assert all(b['event'] == 'PermissionRequest' for b in waits)
NATIVE
# A full bounded approval mailbox must leave PermissionRequest on the existing
# authenticated HTTP attention path instead of publishing another file.
mkdir -p "$temp_dir/full-native-mailbox"
python3 - "$temp_dir/full-native-mailbox" <<'NATIVE'
import pathlib, sys
directory = pathlib.Path(sys.argv[1])
for slot in range(64):
    (directory / f"approval-{slot:02}.json").write_text("occupied")
NATIVE
printf '%s' '{"session_id":"root-full"}' | NATIVE_MAILBOX="$temp_dir/full-native-mailbox" run_native_reporter PermissionRequest
python3 - "$temp_dir/full-native-mailbox" "$temp_dir/native-http" <<'NATIVE'
import json, pathlib, sys
directory = pathlib.Path(sys.argv[1])
assert len(list(directory.glob('approval-*.json'))) == 64
assert not any('approval' in json.loads(path.read_text()) for path in directory.glob('*.json') if not path.name.startswith('approval-'))
assert not list(directory.glob('.pending-*')), 'full slots must clean up staged envelopes'
bodies = [json.loads(line) for line in pathlib.Path(sys.argv[2]).read_text().splitlines()]
waits = [body for body in bodies if body.get('status') == 'waiting_for_input' and body.get('event') == 'PermissionRequest']
assert len(waits) == 5, bodies
NATIVE

for event in Stop UserPromptSubmit; do
  printf '%s' '{"session_id":"root-1","turn_id":"turn-1"}' | run_native_reporter "$event"
done
python3 - "$temp_dir/native-mailbox" "$temp_dir/native-http" <<'NATIVE'
import json,pathlib,sys
records=[json.loads(p.read_text()).get('approval') for p in pathlib.Path(sys.argv[1]).glob('*.json')]
assert {r['event'] for r in records if r and r['event'] in ('Stop','UserPromptSubmit')} == {'Stop','UserPromptSubmit'}
bodies=[json.loads(l) for l in pathlib.Path(sys.argv[2]).read_text().splitlines()]
for event,status in (('Stop','idle'),('UserPromptSubmit','working')):
    assert any(b.get('event') == event and b.get('status') == status for b in bodies)
NATIVE

# A startup-busy response must preserve the exact report and retry it.
printf '503\n503\n200\n' > "$temp_dir/startup-responses"
printf '%s' '{"session_id":"claude-startup-id"}' |
  TEST_CURL_SEQUENCE_FILE="$temp_dir/startup-responses" TEST_CURL_BODIES_FILE="$temp_dir/startup-bodies" run_reporter SessionStart claude-code
python3 - "$temp_dir/startup-bodies" <<'RETRY'
import json,pathlib,sys
reports=[json.loads(line) for line in pathlib.Path(sys.argv[1]).read_text().splitlines()]
assert len(reports) == 3, reports
assert reports[0] == reports[1] == reports[2]
assert reports[0]['harnessSessionId'] == 'claude-startup-id'
RETRY

# Rejected authority is permanent; do not retry it as startup.
printf '400\n200\n' > "$temp_dir/rejected-responses"
printf '%s' '{"session_id":"claude-startup-id"}' |
  TEST_CURL_SEQUENCE_FILE="$temp_dir/rejected-responses" TEST_CURL_BODIES_FILE="$temp_dir/rejected-bodies" run_reporter SessionStart claude-code
[ "$(wc -l < "$temp_dir/rejected-bodies" | tr -d ' ')" = 1 ]

# Exhausted startup retries stay bounded, with no false successful identity.
printf '503\n503\n503\n503\n' > "$temp_dir/exhausted-responses"
printf '%s' '{"session_id":"claude-startup-id"}' |
  TEST_CURL_SEQUENCE_FILE="$temp_dir/exhausted-responses" TEST_CURL_BODIES_FILE="$temp_dir/exhausted-bodies" run_reporter SessionStart claude-code
[ "$(wc -l < "$temp_dir/exhausted-bodies" | tr -d ' ')" = 3 ]
[ "$(wc -l < "$temp_dir/exhausted-responses" | tr -d ' ')" = 1 ]

# Aider's completion callback has no structured prompt lifecycle. Even a
# question-shaped response or a supplied status must not produce any request.
aider_requests="$temp_dir/aider-requests"
for aider_status in '' working waiting_for_input idle; do
  for aider_payload in '' '{"message":"Response complete"}' '{"message":"Should I proceed?"}'; do
    printf '%s' "$aider_payload" |
      env PATH="$temp_dir/bin:$PATH" HOME="$temp_dir/home" \
        REAL_PYTHON3="$real_python3" \
        ORKWORKS_SESSION_ID='aider-fixture-session' ORKWORKS_PORT='4567' \
        ORKWORKS_REPORT_TOKEN='aider-fixture-token' \
        ORKWORKS_PROMPT_HOOK_GENERATION='aider-fixture-generation' \
        TEST_CURL_BODIES_FILE="$aider_requests" \
        bash "$reporter" --marker 'orkworks:harness-integration:v2:aider' --status "$aider_status"
  done
done
if [ -e "$aider_requests" ]; then
  echo 'Aider completion callbacks must not post attention or identity' >&2
  exit 1
fi

# Antigravity hooks (docs: https://antigravity.google/docs/hooks.md, live agy
# fixture recorded 2026-11-20) carry `conversationId` and `cwd` on every event.
# Identity is reported once per conversation start; PreInvocation reports
# working on every model call and only a fully idle Stop reports idle.
run_antigravity() {
  local name="$1" event="$2" payload="$3" stdout_file="$temp_dir/antigravity-$1-stdout"
  rm -f "$temp_dir/antigravity-$name-bodies" "$temp_dir/antigravity-$name-configs"
  printf '%s' "$payload" |
    TEST_HTTP_STATUS=200 \
    TEST_CURL_BODIES_FILE="$temp_dir/antigravity-$name-bodies" \
    TEST_CURL_CONFIGS_FILE="$temp_dir/antigravity-$name-configs" \
    run_reporter "$event" antigravity > "$stdout_file"
  if [ -s "$stdout_file" ]; then
    printf 'Antigravity reporter must not write hook output for %s, got: %s\n' "$event" "$(cat "$stdout_file")" >&2
    exit 1
  fi
}

check_antigravity() {
  python3 - "$temp_dir/antigravity-$1-bodies" "$temp_dir/antigravity-$1-configs" "$2" <<'PY'
import json, os, sys
bodies_path, configs_path, expected = sys.argv[1], sys.argv[2], json.loads(sys.argv[3])
bodies = [json.loads(line) for line in open(bodies_path).read().splitlines() if line] if os.path.exists(bodies_path) else []
observed = []
for body in bodies:
    body = dict(body)
    if "observedAt" in body:
        assert isinstance(body.pop("observedAt"), str) and body.get("status"), body
    observed.append(body)
assert observed == expected, (observed, expected)
if expected:
    configs = open(configs_path).read()
    assert configs.count("Authorization: Bearer report-token-secret") == len(expected), configs
PY
}

conversation='{"conversationId":"agy-conversation-1","cwd":"/work/repo","hookEventName":"SessionStart"}'
run_antigravity start SessionStart "$conversation"
check_antigravity start '[{"harnessSessionId":"agy-conversation-1","source":"antigravity_hook","confidence":0.98,"cwd":"/work/repo"}]'

run_antigravity first-invocation PreInvocation '{"conversationId":"agy-conversation-1","cwd":"/work/repo","invocationNum":0}'
check_antigravity first-invocation '[{"harnessSessionId":"agy-conversation-1","source":"antigravity_hook","confidence":0.98,"cwd":"/work/repo"},{"status":"working","source":"antigravity_hook","event":"PreInvocation","cwd":"/work/repo"}]'

run_antigravity later-invocation PreInvocation '{"conversationId":"agy-conversation-1","cwd":"/work/repo","invocationNum":1}'
check_antigravity later-invocation '[{"status":"working","source":"antigravity_hook","event":"PreInvocation","cwd":"/work/repo"}]'

run_antigravity busy-stop Stop '{"conversationId":"agy-conversation-1","cwd":"/work/repo","fullyIdle":false,"terminationReason":"TOOL_CALL"}'
check_antigravity busy-stop '[]'

run_antigravity idle-stop Stop '{"conversationId":"agy-conversation-1","cwd":"/work/repo","fullyIdle":true,"terminationReason":"NO_TOOL_CALL"}'
check_antigravity idle-stop '[{"status":"idle","source":"antigravity_hook","event":"Stop","cwd":"/work/repo"}]'

run_antigravity unsafe-id SessionStart '{"conversationId":"agy\u001fforged","cwd":"/work/repo"}'
check_antigravity unsafe-id '[]'

run_antigravity numeric-id SessionStart '{"conversationId":17,"cwd":"/work/repo"}'
check_antigravity numeric-id '[]'

run_antigravity missing-id PreInvocation '{"cwd":"/work/repo","invocationNum":0}'
check_antigravity missing-id '[{"status":"working","source":"antigravity_hook","event":"PreInvocation","cwd":"/work/repo"}]'

run_antigravity unknown-event PostInvocation "$conversation"
check_antigravity unknown-event '[]'

# Real curl/HTTP coverage for the opt-in Antigravity receipt boundary.
python3 "$script_dir/antigravity-receipts.test.py"

# Claude statusLine `--report-rate-limits` mode: forwards only validated
# `five_hour` / `seven_day` windows, strips unrelated fields, rejects booleans,
# sends the report token via curl stdin config, and stays silent on stdout/stderr.
run_claude_rate_limits() {
  local name="$1"
  local input_json="$2"
  local bodies_file="$temp_dir/claude-rl-$name.bodies"
  local configs_file="$temp_dir/claude-rl-$name.configs"
  local stdout_file="$temp_dir/claude-rl-$name.out"
  local stderr_file="$temp_dir/claude-rl-$name.err"
  : > "$bodies_file"
  : > "$configs_file"
  printf '%s' "$input_json" | env -u ORKWORKS_CODEX_SESSION_REPORT_DIR -u CLAUDE_PROJECT_DIR -u CLAUDE_CONFIG_DIR \
    PATH="$temp_dir/bin:$PATH" HOME="$temp_dir/home" \
    ORKWORKS_SESSION_ID='orkworks-session-secret' \
    ORKWORKS_PORT='4567' \
    ORKWORKS_REPORT_TOKEN='report-token-secret' \
    REAL_PYTHON3="$real_python3" \
    TEST_HTTP_STATUS='204' \
    TEST_CURL_BODIES_FILE="$bodies_file" \
    TEST_CURL_CONFIGS_FILE="$configs_file" \
    bash "$reporter" --marker "orkworks:harness-integration:v2:claude-code" \
      --event StatusLine --report-rate-limits >"$stdout_file" 2>"$stderr_file"
  test ! -s "$stdout_file"
  test ! -s "$stderr_file"
}

run_claude_rate_limits valid '{"prompt":"secret-prompt","account":{"email":"x@y.test"},"rate_limits":{"five_hour":{"used_percentage":12.5,"resets_at":1800000000},"seven_day":{"used_percentage":24.0,"resets_at":"2026-12-22T07:13:31Z"}}}'
python3 - "$temp_dir/claude-rl-valid.bodies" "$temp_dir/claude-rl-valid.configs" <<'PY'
import json, sys
bodies = [json.loads(line) for line in open(sys.argv[1]) if line.strip()]
assert bodies == [{
    "fiveHour": {"usedPercentage": 12.5, "resetsAt": 1800000000},
    "sevenDay": {"usedPercentage": 24.0, "resetsAt": "2026-12-22T07:13:31Z"},
}], bodies
raw = open(sys.argv[1]).read()
assert "secret-prompt" not in raw and "x@y.test" not in raw, raw
configs = open(sys.argv[2]).read()
assert configs.count("Authorization: Bearer report-token-secret") == 1, configs
PY

run_claude_rate_limits booleans '{"rate_limits":{"five_hour":{"used_percentage":true,"resets_at":1800000000},"seven_day":{"used_percentage":50,"resets_at":false}}}'
python3 - "$temp_dir/claude-rl-booleans.bodies" <<'PY'
import json, sys
bodies = [json.loads(line) for line in open(sys.argv[1]) if line.strip()]
assert bodies == [{"sevenDay": {"usedPercentage": 50}}], bodies
PY

run_claude_rate_limits missing '{"model":"claude-opus-5-5"}'
test ! -s "$temp_dir/claude-rl-missing.bodies"

run_claude_rate_limits invalid 'not-json'
test ! -s "$temp_dir/claude-rl-invalid.bodies"

# Claude statusLine chaining: when project `.claude/settings.json` or user
# `~/.claude/settings.json` (`CLAUDE_CONFIG_DIR`) defines a custom `statusLine`,
# `--report-rate-limits` still forwards `rate_limits` AND delegates the exact
# stdin payload to the upstream command while stripping OrkWorks auth tokens.
sl_root="$temp_dir/statusline-chain"
mkdir -p "$sl_root/home/.claude" "$sl_root/config" "$sl_root/project/.claude" "$sl_root/other-project/.claude"

cat > "$sl_root/echo-statusline.py" <<'PY'
import os, sys
raw = sys.stdin.read()
label = sys.argv[1]
capture = os.environ.get("TEST_SL_CAPTURE")
if capture:
    with open(capture, "w") as fh:
        fh.write(
            f"label={label}\n"
            f"chaining={os.environ.get('ORKWORKS_STATUSLINE_CHAINING', '')}\n"
            f"token={os.environ.get('ORKWORKS_REPORT_TOKEN', '')}\n"
            f"gen={os.environ.get('ORKWORKS_PROMPT_HOOK_GENERATION', '')}\n"
            f"stdin_repr={raw!r}\n"
        )
sys.stdout.write(f"[{label}] ok")
PY

cat > "$sl_root/home/.claude/settings.json" <<JSON
{"statusLine":{"type":"command","command":"$real_python3 $sl_root/echo-statusline.py user"}}
JSON
cat > "$sl_root/config/settings.json" <<JSON
{"statusLine":{"type":"command","command":"$real_python3 $sl_root/echo-statusline.py config-dir"}}
JSON
cat > "$sl_root/project/.claude/settings.json" <<JSON
{"statusLine":{"type":"command","command":"$real_python3 $sl_root/echo-statusline.py project"}}
JSON

# 1. User-level ~/.claude/settings.json chains while still POSTing rate_limits
#    and preserving trailing newline in stdin + stripping auth env vars.
sl_user_bodies="$sl_root/user.bodies"
sl_user_capture="$sl_root/user.capture"
sl_user_out="$sl_root/user.out"
sl_user_err="$sl_root/user.err"
: > "$sl_user_bodies"
printf '%s\n' '{"model":{"display_name":"Opus"},"rate_limits":{"five_hour":{"used_percentage":33.0,"resets_at":1800000000}}}' |
  env -u ORKWORKS_CODEX_SESSION_REPORT_DIR -u CLAUDE_PROJECT_DIR -u CLAUDE_CONFIG_DIR \
    PATH="$temp_dir/bin:$PATH" HOME="$sl_root/home" \
    ORKWORKS_SESSION_ID='orkworks-session-secret' \
    ORKWORKS_PORT='4567' \
    ORKWORKS_REPORT_TOKEN='report-token-secret' \
    ORKWORKS_PROMPT_HOOK_GENERATION='generation-secret' \
    REAL_PYTHON3="$real_python3" \
    TEST_HTTP_STATUS='204' \
    TEST_CURL_BODIES_FILE="$sl_user_bodies" \
    TEST_SL_CAPTURE="$sl_user_capture" \
    bash "$reporter" --marker "orkworks:harness-integration:v2:claude-code" \
      --event StatusLine --report-rate-limits >"$sl_user_out" 2>"$sl_user_err"
test ! -s "$sl_user_err"
test "$(cat "$sl_user_out")" = "[user] ok"
python3 - "$sl_user_bodies" "$sl_user_capture" <<'PY'
import json, pathlib, sys
bodies = [json.loads(line) for line in pathlib.Path(sys.argv[1]).read_text().splitlines() if line.strip()]
assert bodies == [{"fiveHour": {"usedPercentage": 33.0, "resetsAt": 1800000000}}], bodies
cap = pathlib.Path(sys.argv[2]).read_text()
assert "label=user\n" in cap, cap
assert "chaining=1\n" in cap, cap
assert "token=\n" in cap, cap
assert "gen=\n" in cap, cap
assert '"display_name":"Opus"' in cap and cap.endswith("\\n'\n"), cap
PY

# 2. CLAUDE_CONFIG_DIR overrides ~/.claude/settings.json.
sl_cfg_out="$(printf '%s' '{"model":"Sonnet"}' |
  env -u ORKWORKS_CODEX_SESSION_REPORT_DIR -u CLAUDE_PROJECT_DIR \
    PATH="$temp_dir/bin:$PATH" HOME="$sl_root/home" CLAUDE_CONFIG_DIR="$sl_root/config" \
    ORKWORKS_SESSION_ID='orkworks-session-secret' ORKWORKS_PORT='4567' \
    ORKWORKS_REPORT_TOKEN='report-token-secret' REAL_PYTHON3="$real_python3" \
    bash "$reporter" --marker "orkworks:harness-integration:v2:claude-code" \
      --event StatusLine --report-rate-limits)"
test "$sl_cfg_out" = "[config-dir] ok"

# 3. Project .claude/settings.json takes precedence over user settings via
#    CLAUDE_PROJECT_DIR and via JSON workspace.project_dir fallback.
sl_proj_out="$(printf '%s' '{"model":"Sonnet"}' |
  env -u ORKWORKS_CODEX_SESSION_REPORT_DIR -u CLAUDE_CONFIG_DIR \
    PATH="$temp_dir/bin:$PATH" HOME="$sl_root/home" CLAUDE_PROJECT_DIR="$sl_root/project" \
    ORKWORKS_SESSION_ID='orkworks-session-secret' ORKWORKS_PORT='4567' \
    ORKWORKS_REPORT_TOKEN='report-token-secret' REAL_PYTHON3="$real_python3" \
    bash "$reporter" --marker "orkworks:harness-integration:v2:claude-code" \
      --event StatusLine --report-rate-limits)"
test "$sl_proj_out" = "[project] ok"

sl_ws_out="$(printf '{"workspace":{"project_dir":"%s"}}' "$sl_root/project" |
  env -u ORKWORKS_CODEX_SESSION_REPORT_DIR -u CLAUDE_PROJECT_DIR -u CLAUDE_CONFIG_DIR \
    PATH="$temp_dir/bin:$PATH" HOME="$sl_root/home" \
    ORKWORKS_SESSION_ID='orkworks-session-secret' ORKWORKS_PORT='4567' \
    ORKWORKS_REPORT_TOKEN='report-token-secret' REAL_PYTHON3="$real_python3" \
    bash "$reporter" --marker "orkworks:harness-integration:v2:claude-code" \
      --event StatusLine --report-rate-limits)"
test "$sl_ws_out" = "[project] ok"

# 4. Explicit `"statusLine": null` in project settings suppresses user fallback.
printf '%s' '{"statusLine":null}' > "$sl_root/other-project/.claude/settings.json"
sl_null_out="$(printf '%s' '{"model":"Sonnet"}' |
  env -u ORKWORKS_CODEX_SESSION_REPORT_DIR -u CLAUDE_CONFIG_DIR \
    PATH="$temp_dir/bin:$PATH" HOME="$sl_root/home" CLAUDE_PROJECT_DIR="$sl_root/other-project" \
    ORKWORKS_SESSION_ID='orkworks-session-secret' ORKWORKS_PORT='4567' \
    ORKWORKS_REPORT_TOKEN='report-token-secret' REAL_PYTHON3="$real_python3" \
    bash "$reporter" --marker "orkworks:harness-integration:v2:claude-code" \
      --event StatusLine --report-rate-limits)"
test -z "$sl_null_out"

# 5. Outside OrkWorks (no ORKWORKS_SESSION_ID/PORT): skips POST, still delegates.
sl_outside_bodies="$sl_root/outside.bodies"
: > "$sl_outside_bodies"
sl_outside_out="$(printf '%s' '{"rate_limits":{"five_hour":{"used_percentage":10}}}' |
  env -u ORKWORKS_SESSION_ID -u ORKWORKS_PORT -u ORKWORKS_REPORT_TOKEN -u CLAUDE_PROJECT_DIR -u CLAUDE_CONFIG_DIR \
    PATH="$temp_dir/bin:$PATH" HOME="$sl_root/home" REAL_PYTHON3="$real_python3" \
    TEST_CURL_BODIES_FILE="$sl_outside_bodies" \
    bash "$reporter" --marker "orkworks:harness-integration:v2:claude-code" \
      --event StatusLine --report-rate-limits)"
test "$sl_outside_out" = "[user] ok"
test ! -s "$sl_outside_bodies"

# 6. Sidecar down (curl failure): stays silent on stderr and still delegates.
sl_down_err="$sl_root/down.err"
sl_down_out="$(printf '%s' '{"rate_limits":{"five_hour":{"used_percentage":10}}}' |
  env -u ORKWORKS_CODEX_SESSION_REPORT_DIR -u CLAUDE_PROJECT_DIR -u CLAUDE_CONFIG_DIR \
    PATH="$temp_dir/bin:$PATH" HOME="$sl_root/home" \
    ORKWORKS_SESSION_ID='orkworks-session-secret' ORKWORKS_PORT='4567' \
    ORKWORKS_REPORT_TOKEN='report-token-secret' REAL_PYTHON3="$real_python3" \
    TEST_HTTP_STATUS='000' TEST_CURL_EXIT='7' \
    bash "$reporter" --marker "orkworks:harness-integration:v2:claude-code" \
      --event StatusLine --report-rate-limits 2>"$sl_down_err")"
test "$sl_down_out" = "[user] ok"
test ! -s "$sl_down_err"

# 7. Recursion guards: ORKWORKS_STATUSLINE_CHAINING=1 and owned markers never loop.
sl_guard_out="$(printf '%s' '{"rate_limits":{"five_hour":{"used_percentage":10}}}' |
  env -u ORKWORKS_CODEX_SESSION_REPORT_DIR -u CLAUDE_PROJECT_DIR -u CLAUDE_CONFIG_DIR \
    PATH="$temp_dir/bin:$PATH" HOME="$sl_root/home" \
    ORKWORKS_STATUSLINE_CHAINING='1' \
    ORKWORKS_SESSION_ID='orkworks-session-secret' ORKWORKS_PORT='4567' \
    ORKWORKS_REPORT_TOKEN='report-token-secret' REAL_PYTHON3="$real_python3" \
    bash "$reporter" --marker "orkworks:harness-integration:v2:claude-code" \
      --event StatusLine --report-rate-limits)"
test -z "$sl_guard_out"

mkdir -p "$sl_root/loop-project/.claude"
printf '%s' '{"statusLine":{"type":"command","command":"/tmp/report-harness-event.sh --marker orkworks:harness-integration:v2:claude-code --event StatusLine --report-rate-limits"}}' \
  > "$sl_root/loop-project/.claude/settings.json"
sl_loop_out="$(printf '%s' '{"model":"Sonnet"}' |
  env -u ORKWORKS_CODEX_SESSION_REPORT_DIR -u CLAUDE_CONFIG_DIR \
    PATH="$temp_dir/bin:$PATH" HOME="$sl_root/home" CLAUDE_PROJECT_DIR="$sl_root/loop-project" \
    ORKWORKS_SESSION_ID='orkworks-session-secret' ORKWORKS_PORT='4567' \
    ORKWORKS_REPORT_TOKEN='report-token-secret' REAL_PYTHON3="$real_python3" \
    bash "$reporter" --marker "orkworks:harness-integration:v2:claude-code" \
      --event StatusLine --report-rate-limits)"
test "$sl_loop_out" = "[user] ok"

# 8. Malformed or oversized (>256 KiB) settings fail safe silently.
mkdir -p "$sl_root/bad-home/.claude"
printf '{broken-json' > "$sl_root/bad-home/.claude/settings.json"
sl_bad_err="$sl_root/bad.err"
sl_bad_out="$(printf '%s' '{"model":"Sonnet"}' |
  env -u ORKWORKS_CODEX_SESSION_REPORT_DIR -u CLAUDE_PROJECT_DIR -u CLAUDE_CONFIG_DIR \
    PATH="$temp_dir/bin:$PATH" HOME="$sl_root/bad-home" \
    ORKWORKS_SESSION_ID='orkworks-session-secret' ORKWORKS_PORT='4567' \
    ORKWORKS_REPORT_TOKEN='report-token-secret' REAL_PYTHON3="$real_python3" \
    bash "$reporter" --marker "orkworks:harness-integration:v2:claude-code" \
      --event StatusLine --report-rate-limits 2>"$sl_bad_err")"
test -z "$sl_bad_out"
test ! -s "$sl_bad_err"

python3 - "$sl_root/bad-home/.claude/settings.json" "$real_python3" "$sl_root/echo-statusline.py" <<'PY'
import json, pathlib, sys
pathlib.Path(sys.argv[1]).write_text(json.dumps({
    "padding": "x" * (260 * 1024),
    "statusLine": {"type": "command", "command": f"{sys.argv[2]} {sys.argv[3]} huge"},
}))
PY
sl_huge_out="$(printf '%s' '{"model":"Sonnet"}' |
  env -u ORKWORKS_CODEX_SESSION_REPORT_DIR -u CLAUDE_PROJECT_DIR -u CLAUDE_CONFIG_DIR \
    PATH="$temp_dir/bin:$PATH" HOME="$sl_root/bad-home" \
    ORKWORKS_SESSION_ID='orkworks-session-secret' ORKWORKS_PORT='4567' \
    ORKWORKS_REPORT_TOKEN='report-token-secret' REAL_PYTHON3="$real_python3" \
    bash "$reporter" --marker "orkworks:harness-integration:v2:claude-code" \
      --event StatusLine --report-rate-limits)"
test -z "$sl_huge_out"

# 9. Parser fallbacks when python3 is absent from PATH:
#    - With `node` available, both rate-limits POST and statusLine chaining work.
#    - With a shell-only PATH (no python3/node/jq/perl), POSIX awk still
#      discovers and chains custom statusLine commands while enforcing
#      token stripping, recursion guards, explicit null stop, and 256 KiB cap.
shell_only_bin="$sl_root/shell-only-bin"
mkdir -p "$shell_only_bin"
for tool in sh bash env awk wc printf cat; do
  tool_path="$(command -v "$tool" || true)"
  if [ -n "$tool_path" ]; then
    ln -sf "$tool_path" "$shell_only_bin/$tool"
  fi
done
mkdir -p "$sl_root/no-py-home/.claude" "$sl_root/no-py-proj/.claude"
printf '%s' '{"other":{"statusLine":{"type":"command","command":"printf wrong"}},"statusLine":{"type":"command","command":"printf '\''%s|%s|%s|%s'\'' \"${ORKWORKS_STATUSLINE_CHAINING:-}\" \"${ORKWORKS_REPORT_TOKEN:-}\" \"${ORKWORKS_PROMPT_HOOK_GENERATION:-}\" \"$(cat)\""}}' \
  > "$sl_root/no-py-home/.claude/settings.json"

sl_nopy_err="$sl_root/nopy.err"
sl_nopy_out="$(printf '%s' '{"model":"Opus"}' |
  env -u ORKWORKS_SESSION_ID -u ORKWORKS_PORT -u CLAUDE_PROJECT_DIR -u CLAUDE_CONFIG_DIR \
    PATH="$shell_only_bin" HOME="$sl_root/no-py-home" \
    ORKWORKS_REPORT_TOKEN='report-token-secret' \
    ORKWORKS_PROMPT_HOOK_GENERATION='generation-secret' \
    bash "$reporter" --marker "orkworks:harness-integration:v2:claude-code" \
      --event StatusLine --report-rate-limits 2>"$sl_nopy_err")"
test ! -s "$sl_nopy_err"
test "$sl_nopy_out" = '1|||{"model":"Opus"}'

# Explicit `"statusLine": null` in project settings suppresses user fallback in shell-only PATH.
printf '%s' '{"statusLine":null}' > "$sl_root/no-py-proj/.claude/settings.json"
sl_nopy_null="$(printf '%s' '{"model":"Opus"}' |
  env -u ORKWORKS_SESSION_ID -u ORKWORKS_PORT -u CLAUDE_CONFIG_DIR \
    PATH="$shell_only_bin" HOME="$sl_root/no-py-home" CLAUDE_PROJECT_DIR="$sl_root/no-py-proj" \
    bash "$reporter" --marker "orkworks:harness-integration:v2:claude-code" \
      --event StatusLine --report-rate-limits)"
test -z "$sl_nopy_null"

# Owned marker in project settings falls through to user settings in shell-only PATH.
printf '%s' '{"statusLine":{"type":"command","command":"report-harness-event.sh --marker orkworks:harness-integration:v2:claude-code --report-rate-limits"}}' \
  > "$sl_root/no-py-proj/.claude/settings.json"
sl_nopy_loop="$(printf '%s' '{"model":"Opus"}' |
  env -u ORKWORKS_SESSION_ID -u ORKWORKS_PORT -u CLAUDE_CONFIG_DIR \
    PATH="$shell_only_bin" HOME="$sl_root/no-py-home" CLAUDE_PROJECT_DIR="$sl_root/no-py-proj" \
    bash "$reporter" --marker "orkworks:harness-integration:v2:claude-code" \
      --event StatusLine --report-rate-limits)"
test "$sl_nopy_loop" = '1|||{"model":"Opus"}'

# Escaped quotes and backslashes in JSON command decode cleanly in shell-only PATH.
printf '%s' '{"statusLine":{"type":"command","command":"printf '\''custom \"quoted\" ok'\''"}}' \
  > "$sl_root/no-py-proj/.claude/settings.json"
sl_nopy_esc="$(printf '%s' '{"model":"Opus"}' |
  env -u ORKWORKS_SESSION_ID -u ORKWORKS_PORT -u CLAUDE_CONFIG_DIR \
    PATH="$shell_only_bin" HOME="$sl_root/no-py-home" CLAUDE_PROJECT_DIR="$sl_root/no-py-proj" \
    bash "$reporter" --marker "orkworks:harness-integration:v2:claude-code" \
      --event StatusLine --report-rate-limits)"
test "$sl_nopy_esc" = 'custom "quoted" ok'

# Unicode escapes (\u00e9, surrogate pairs) in unrelated fields AND in command decode cleanly in shell-only PATH.
printf '%s' '{"language":"\u00e9","statusLine":{"type":"command","command":"printf '\''caf\u00e9 \uD83D\uDE80'\''"}}' \
  > "$sl_root/no-py-proj/.claude/settings.json"
sl_nopy_uni="$(printf '%s' '{"model":"Opus"}' |
  env -u ORKWORKS_SESSION_ID -u ORKWORKS_PORT -u CLAUDE_CONFIG_DIR \
    PATH="$shell_only_bin" HOME="$sl_root/no-py-home" CLAUDE_PROJECT_DIR="$sl_root/no-py-proj" \
    bash "$reporter" --marker "orkworks:harness-integration:v2:claude-code" \
      --event StatusLine --report-rate-limits)"
test "$sl_nopy_uni" = 'café 🚀'

# Oversized (>256 KiB) settings file is skipped in shell-only PATH.
python3 - "$sl_root/no-py-proj/.claude/settings.json" <<'PY'
import json, pathlib, sys
pathlib.Path(sys.argv[1]).write_text(json.dumps({
    "padding": "x" * (260 * 1024),
    "statusLine": {"type": "command", "command": "printf huge"},
}))
PY
sl_nopy_huge="$(printf '%s' '{"model":"Opus"}' |
  env -u ORKWORKS_SESSION_ID -u ORKWORKS_PORT -u CLAUDE_CONFIG_DIR \
    PATH="$shell_only_bin" HOME="$sl_root/bad-home" CLAUDE_PROJECT_DIR="$sl_root/no-py-proj" \
    bash "$reporter" --marker "orkworks:harness-integration:v2:claude-code" \
      --event StatusLine --report-rate-limits)"
test -z "$sl_nopy_huge"

# Malformed JSON in shell-only PATH fails safe silently.
printf '{broken-json' > "$sl_root/no-py-proj/.claude/settings.json"
sl_nopy_bad_err="$sl_root/nopy-bad.err"
sl_nopy_bad_out="$(printf '%s' '{"model":"Opus"}' |
  env -u ORKWORKS_SESSION_ID -u ORKWORKS_PORT -u CLAUDE_CONFIG_DIR \
    PATH="$shell_only_bin" HOME="$sl_root/bad-home" CLAUDE_PROJECT_DIR="$sl_root/no-py-proj" \
    bash "$reporter" --marker "orkworks:harness-integration:v2:claude-code" \
      --event StatusLine --report-rate-limits 2>"$sl_nopy_bad_err")"
test -z "$sl_nopy_bad_out"
test ! -s "$sl_nopy_bad_err"

# When node is available (without python3), both rate_limits POST and chaining work.
if command -v node >/dev/null 2>&1; then
  node_only_bin="$sl_root/node-only-bin"
  mkdir -p "$node_only_bin"
  for tool in sh bash env printf cat; do
    tool_path="$(command -v "$tool" || true)"
    if [ -n "$tool_path" ]; then
      ln -sf "$tool_path" "$node_only_bin/$tool"
    fi
  done
  ln -sf "$(command -v node)" "$node_only_bin/node"
  ln -sf "$temp_dir/bin/curl" "$node_only_bin/curl"
  sl_node_bodies="$sl_root/node.bodies"
  : > "$sl_node_bodies"
  sl_node_out="$(printf '%s' '{"rate_limits":{"five_hour":{"used_percentage":42.5,"resets_at":1800000000}}}' |
    env -u ORKWORKS_CODEX_SESSION_REPORT_DIR -u CLAUDE_PROJECT_DIR -u CLAUDE_CONFIG_DIR \
      PATH="$node_only_bin" HOME="$sl_root/no-py-home" \
      ORKWORKS_SESSION_ID='orkworks-session-secret' ORKWORKS_PORT='4567' \
      ORKWORKS_REPORT_TOKEN='report-token-secret' \
      TEST_HTTP_STATUS='204' TEST_CURL_BODIES_FILE="$sl_node_bodies" \
      bash "$reporter" --marker "orkworks:harness-integration:v2:claude-code" \
        --event StatusLine --report-rate-limits)"
  test "$sl_node_out" = '1|||{"rate_limits":{"five_hour":{"used_percentage":42.5,"resets_at":1800000000}}}'
  python3 - "$sl_node_bodies" <<'PY'
import json, pathlib, sys
bodies = [json.loads(line) for line in pathlib.Path(sys.argv[1]).read_text().splitlines() if line.strip()]
assert bodies == [{"fiveHour": {"usedPercentage": 42.5, "resetsAt": 1800000000}}], bodies
PY
fi

# 10. PowerShell reporter static contract check for statusLine chaining & guards.
python3 - "$script_dir/report-harness-event.ps1" <<'PY'
from pathlib import Path
import sys
source = Path(sys.argv[1]).read_text()
for required in (
    "ORKWORKS_STATUSLINE_CHAINING",
    "CLAUDE_PROJECT_DIR",
    "CLAUDE_CONFIG_DIR",
    "CLAUDE_CODE_GIT_BASH_PATH",
    "Format-Win32Arg",
    "-EncodedCommand",
    'Environment.Remove("ORKWORKS_REPORT_TOKEN")',
    'Environment.Remove("ORKWORKS_PROMPT_HOOK_GENERATION")',
):
    if required not in source:
        raise SystemExit(f"PowerShell reporter missing statusLine chaining guard: {required}")
PY
