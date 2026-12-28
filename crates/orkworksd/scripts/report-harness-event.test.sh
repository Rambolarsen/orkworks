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

python3 - "$diagnostic_file" <<'PY'
import json
import pathlib
import sys

record = json.loads(pathlib.Path(sys.argv[1]).read_text())
assert record == {
    "event": "SessionStart",
    "harnessSessionIdParsed": True,
    "orkworksSessionIdPresent": True,
    "portPresent": True,
    "reportTokenPresent": True,
    "attentionPost": {"result": "not_applicable"},
    "harnessSessionPost": {"curlExit": 0, "httpStatus": "204"},
    "codexPayloadCapture": [],
}, record
serialized = json.dumps(record)
for secret in ("codex-session-secret", "orkworks-session-secret", "report-token-secret", "response-body-secret"):
    assert secret not in serialized
PY

printf '%s' '{"hook_event_name":"PermissionRequest","permission_mode":"default","turn_id":"turn-1","tool_name":"Bash","tool_use_id":"call-123","tool_input":{"command":"private-command-text"}}' |
  run_reporter PermissionRequest
printf '%s' '{"hook_event_name":"PostToolUse","permission_mode":"default","turn_id":"turn-1","tool_name":"Bash","tool_use_id":"call-123","tool_response":"private-response"}' |
  run_reporter PostToolUse

python3 - "$diagnostic_file" <<'PY'
import json
import pathlib
import sys

record = json.loads(pathlib.Path(sys.argv[1]).read_text())
captures = record["codexPayloadCapture"]
assert [capture["event"] for capture in captures] == ["PermissionRequest", "PostToolUse"], captures
assert captures[0]["payloadScalars"]["tool_use_id"] == "call-123", captures
assert captures[1]["payloadScalars"]["tool_use_id"] == "call-123", captures
assert "tool_use_id" in captures[0]["payloadKeys"], captures
assert "tool_use_id" in captures[1]["payloadKeys"], captures
for secret in ("private-command-text", "private-response"):
    assert secret not in json.dumps(record), secret
PY

# The account file spans workspaces. A fresh mtime does not date its rows.
for owner in a b; do
  mkdir "$temp_dir/workspace-$owner"
  (
    cd "$temp_dir/workspace-$owner"
    printf '{"session_id":"private-native-%s","turn_id":"turn-%s","cwd":"workspace-%s"}' "$owner" "$owner" "$owner" |
      run_reporter PostToolUse codex "private-owner-$owner"
  )
done
python3 - "$diagnostic_file" <<'PY'
import os, sys, time
old = time.time() - 10 * 86400
os.utime(sys.argv[1], (old, old))
PY
cp -p "$diagnostic_file" "$temp_dir/before-stop.json"
printf '%s' '{"session_id":"private-native-b"}' | run_reporter Stop codex private-owner-b
python3 - "$diagnostic_file" "$temp_dir/before-stop.json" <<'PY'
import json, pathlib, stat, sys
current, previous = map(pathlib.Path, sys.argv[1:])
record = json.loads(current.read_text())
rows = record["codexPayloadCapture"]
assert record["event"] == "Stop"
assert [row["payloadScalars"]["turn_id"] for row in rows[-2:]] == ["turn-a", "turn-b"]
assert rows == json.loads(previous.read_text())["codexPayloadCapture"]
assert current.stat().st_mtime - previous.stat().st_mtime > 9 * 86400
assert stat.S_IMODE(current.stat().st_mode) == 0o600
for marker in ("private-native-", "private-owner-", "workspace-a", "workspace-b"):
    assert marker not in current.read_text()
PY

python3 - <<'PY' | run_reporter PostToolUse
import json
print(json.dumps({"tool_use_id": "x" * 129}))
PY
python3 - "$diagnostic_file" <<'PY'
import json
import pathlib
import sys

record = json.loads(pathlib.Path(sys.argv[1]).read_text())
assert "tool_use_id" not in record["codexPayloadCapture"][-1]["payloadScalars"], record
PY

printf '%s' '{not-json' | run_reporter PermissionRequest
python3 - "$diagnostic_file" <<'PY'
import json
import pathlib
import sys

record = json.loads(pathlib.Path(sys.argv[1]).read_text())
assert record["event"] == "PermissionRequest", record
assert record["codexPayloadCapture"][-1]["event"] == "PermissionRequest", record
assert record["codexPayloadCapture"][-1]["payloadKeys"] == [], record
assert record["codexPayloadCapture"][-1]["payloadScalars"] == {}, record
PY

python3 - "$diagnostic_file" <<'PY'
import json
import pathlib
import sys

path = pathlib.Path(sys.argv[1])
record = json.loads(path.read_text())
record["codexPayloadCapture"] = [
    {
        "event": "PermissionRequest" if index % 2 == 0 else "PostToolUse",
        "payloadKeys": ["hook_event_name", "session_id"],
        "payloadScalars": {"turn_id": f"turn-{index}", "cwd": "/private/path"},
        "attentionPost": {"result": "posted"},
        "harnessSessionPost": {"result": "posted"},
    }
    for index in range(20)
]
path.write_text(json.dumps(record))
PY
printf '%s' '{"hook_event_name":"PostToolUse","turn_id":"turn-new"}' |
  run_reporter PostToolUse
python3 - "$diagnostic_file" <<'PY'
import json
import pathlib
import sys

record = json.loads(pathlib.Path(sys.argv[1]).read_text())
captures = record["codexPayloadCapture"]
assert len(captures) == 16, captures
assert captures[0]["payloadScalars"]["turn_id"] == "turn-5", captures
assert captures[-1]["event"] == "PostToolUse", captures
assert captures[-1]["payloadScalars"]["turn_id"] == "turn-new", captures
serialized = json.dumps(record)
assert "session_id" not in serialized and "/private/path" not in serialized
PY

: > "$temp_dir/python3-calls"
printf '%s' '{"session_id":"codex-session-secret"}' |
  run_reporter UserPromptSubmit
python_calls="$(wc -l < "$temp_dir/python3-calls")"
if [ "$python_calls" -ne 4 ]; then
  printf 'Expected 4 Python startups for a Codex turn hook, got %s\n' "$python_calls" >&2
  exit 1
fi

python3 - "$diagnostic_file" <<'PY'
import json
import pathlib
import sys

record = json.loads(pathlib.Path(sys.argv[1]).read_text())
assert record["attentionPost"] == {"curlExit": 0, "httpStatus": "204"}, record
assert record["harnessSessionPost"] == {"curlExit": 0, "httpStatus": "204"}, record
PY

TEST_HTTP_STATUS=403 TEST_CURL_EXIT=0 \
  printf '%s' '{"session_id":"codex-session-secret"}' |
  TEST_HTTP_STATUS=403 TEST_CURL_EXIT=0 run_reporter UserPromptSubmit

python3 - "$diagnostic_file" <<'PY'
import json
import pathlib
import sys

record = json.loads(pathlib.Path(sys.argv[1]).read_text())
assert record["event"] == "UserPromptSubmit", record
assert record["harnessSessionIdParsed"] is True, record
assert record["attentionPost"] == {"curlExit": 0, "httpStatus": "403"}, record
assert record["harnessSessionPost"] == {"curlExit": 0, "httpStatus": "403"}, record
PY

TEST_HTTP_STATUS=000 TEST_CURL_EXIT=7 \
  printf '%s' '{"session_id":"codex-session-secret"}' |
  TEST_HTTP_STATUS=000 TEST_CURL_EXIT=7 run_reporter UserPromptSubmit

python3 - "$diagnostic_file" <<'PY'
import json
import pathlib
import sys

record = json.loads(pathlib.Path(sys.argv[1]).read_text())
assert record["event"] == "UserPromptSubmit", record
assert record["attentionPost"] == {"curlExit": 7, "httpStatus": "000"}, record
assert record["harnessSessionPost"] == {"curlExit": 7, "httpStatus": "000"}, record
PY

printf '%s' '{"event":"SessionStart","session_id":17}' |
  run_reporter SessionStart

python3 - "$diagnostic_file" <<'PY'
import json
import pathlib
import sys

record = json.loads(pathlib.Path(sys.argv[1]).read_text())
assert record["event"] == "SessionStart"
assert record["harnessSessionIdParsed"] is False
assert record["harnessSessionPost"] == {"result": "skipped_no_harness_session_id"}
PY

printf '%s' '{"session_id":"codex-session-secret"}' |
  env -u ORKWORKS_SESSION_ID -u ORKWORKS_PORT -u ORKWORKS_REPORT_TOKEN \
    PATH="$temp_dir/bin:$PATH" HOME="$temp_dir/home" REAL_PYTHON3="$real_python3" \
    bash "$reporter" --marker 'orkworks:harness-integration:codex' --event Stop

python3 - "$diagnostic_file" <<'PY'
import json
import pathlib
import sys

record = json.loads(pathlib.Path(sys.argv[1]).read_text())
assert record["harnessSessionIdParsed"] is True, record
assert record["orkworksSessionIdPresent"] is False, record
assert record["portPresent"] is False, record
assert record["reportTokenPresent"] is False, record
assert record["attentionPost"] == {"result": "skipped_missing_environment"}, record
assert record["harnessSessionPost"] == {"result": "skipped_missing_environment"}, record
PY

codex_stderr="$(printf '%s' '{"session_id":"codex-session-secret"}' |
  TEST_HTTP_STATUS=000 TEST_CURL_EXIT=7 run_reporter UserPromptSubmit codex 2>&1)"
if [ -n "$codex_stderr" ]; then
  printf 'Codex curl errors should be captured by the redacted diagnostic, got: %s\n' "$codex_stderr" >&2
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
printf '%s' '{"hook_event_name":"UserPromptSubmit","session_id":"claude-native","prompt":"private-submission"}' |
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
  printf '%s' "$input_json" | env -u ORKWORKS_CODEX_SESSION_REPORT_DIR \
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
