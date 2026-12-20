#!/usr/bin/env bash
# Comparison only. Never send this event through native ID registration.
exec 2>/dev/null
[[ "$1" == --marker && "$2" == *:claude-code && "$3" == --event && "$4" == SessionEnd ]] || exit 0
[[ -n "$ORKWORKS_REPORT_TOKEN" && -n "$ORKWORKS_PROMPT_HOOK_GENERATION" &&
   -n "$ORKWORKS_SESSION_ID" && -n "$ORKWORKS_PORT" ]] || exit 0

payload=$(python3 -c '
import json, os, sys
data = json.load(sys.stdin)
sid = data.get("session_id")
if (data.get("hook_event_name") != "SessionEnd" or data.get("reason") != "clear"
    or any(key in data for key in ("agent_id", "agent_type", "source"))
    or not isinstance(sid, str) or not sid.strip() or not sid.isprintable()):
    sys.exit(1)
print(json.dumps(dict(harnessSessionId=sid.strip(), source="claude_clear_end",
    confidence=0.98, promptHookGeneration=os.environ["ORKWORKS_PROMPT_HOOK_GENERATION"])))
') || exit 0
printf 'header = "Authorization: Bearer %s"\n' "$ORKWORKS_REPORT_TOKEN" |
  curl -q --config - --noproxy '*' --silent --max-time 1 --output /dev/null \
    -H 'Content-Type: application/json' -d "$payload" \
    "http://127.0.0.1:$ORKWORKS_PORT/sessions/$ORKWORKS_SESSION_ID/harness-session" >/dev/null || true
