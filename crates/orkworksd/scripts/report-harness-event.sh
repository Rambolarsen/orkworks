#!/usr/bin/env bash
set -u

marker=""
status=""
hook_fingerprint=""
event=""
# Plan-path mode (ADR 0038): set by an installed hook entry passing
# `--report-plan-path` (currently Claude's PostToolUse Write|Edit). In this
# mode the reporter forwards the harness payload's `tool_input.file_path`
# to `/sessions/:id/plan-path` and skips the generic attention + harness-
# session POSTs entirely — the sidecar canonicalizes/rejects the path.
report_plan_path="no"
# Rate-limits mode: set by Claude's installed statusLine command passing
# `--report-rate-limits`. Forwards validated `rate_limits` windows
# (five_hour / seven_day) to `/sessions/:id/rate-limits`, then delegates the
# exact stdin payload to any lower-precedence project/user `statusLine` command
# (`.claude/settings.json` or `${CLAUDE_CONFIG_DIR:-~/.claude}/settings.json`).
report_rate_limits="no"
while [ $# -gt 0 ]; do
  case "$1" in
    --marker)
      if [ $# -ge 2 ]; then
        marker="$2"
        shift 2
      else
        # No value follows; drop the flag alone so the loop still terminates.
        shift 1
      fi
      ;;
    --status)
      if [ $# -ge 2 ]; then
        status="$2"
        shift 2
      else
        shift 1
      fi
      ;;
    --report-plan-path)
      report_plan_path="yes"
      shift 1
      ;;
    --report-rate-limits)
      report_rate_limits="yes"
      shift 1
      ;;
    --hook-fingerprint)
      if [ $# -ge 2 ]; then
        hook_fingerprint="$2"
        shift 2
      else
        shift 1
      fi
      ;;
    --event)
      if [ $# -ge 2 ]; then
        event="$2"
        shift 2
      else
        shift 1
      fi
      ;;
    *)
      shift
      ;;
  esac
done

# Rate-limits mode: read stdin verbatim (preserving trailing newlines), extract
# validated `rate_limits.five_hour` / `seven_day` and resolve any shadowed
# project/user `statusLine` command (preferring python3, falling back to node
# or a strict POSIX awk JSON parser for chaining-only when python3 and node are
# absent from PATH), POST rate limits if inside an OrkWorks session, and
# delegate to the upstream `statusLine` command with OrkWorks auth tokens
# stripped.
if [ "$report_rate_limits" = "yes" ]; then
  payload=""
  IFS= read -r -d '' payload || true
  rl_and_cmd=""
  if command -v python3 >/dev/null 2>&1; then
    IFS= read -r -d '' rl_and_cmd < <(printf '%s' "$payload" | \
      python3 -c 'import json, os, sys

MAX_SETTINGS_BYTES = 256 * 1024
OWNED_TOKENS = (
    "orkworks:harness-integration:",
    "--report-rate-limits",
    "-ReportRateLimits",
)

try:
    data = json.load(sys.stdin)
except Exception:
    data = None

rl_json = ""
if isinstance(data, dict):
    rl = data.get("rate_limits")
    if isinstance(rl, dict):
        out = {}
        for src, dst in (("five_hour", "fiveHour"), ("seven_day", "sevenDay")):
            entry = rl.get(src)
            if not isinstance(entry, dict):
                continue
            used = entry.get("used_percentage")
            if isinstance(used, bool) or not isinstance(used, (int, float)):
                continue
            item = {"usedPercentage": used}
            resets = entry.get("resets_at")
            if not isinstance(resets, bool) and isinstance(resets, (int, float, str)):
                item["resetsAt"] = resets
            out[dst] = item
        if out:
            rl_json = json.dumps(out, separators=(",", ":"))

upstream_cmd = ""
if os.environ.get("ORKWORKS_STATUSLINE_CHAINING") != "1":
    project_dir = os.environ.get("CLAUDE_PROJECT_DIR") or ""
    if not project_dir and isinstance(data, dict):
        ws = data.get("workspace")
        if isinstance(ws, dict) and isinstance(ws.get("project_dir"), str) and ws["project_dir"]:
            project_dir = ws["project_dir"]
        elif isinstance(data.get("cwd"), str) and data["cwd"]:
            project_dir = data["cwd"]
    if not project_dir:
        try:
            project_dir = os.getcwd()
        except OSError:
            project_dir = ""

    candidates = []
    if project_dir:
        candidates.append(os.path.join(project_dir, ".claude", "settings.json"))
    cfg_dir = os.environ.get("CLAUDE_CONFIG_DIR") or ""
    if cfg_dir:
        candidates.append(os.path.join(cfg_dir, "settings.json"))
    else:
        home = os.environ.get("HOME") or ""
        if home:
            candidates.append(os.path.join(home, ".claude", "settings.json"))

    for path in candidates:
        try:
            with open(path, "rb") as fh:
                raw = fh.read(MAX_SETTINGS_BYTES + 1)
            if len(raw) > MAX_SETTINGS_BYTES:
                continue
            doc = json.loads(raw.decode("utf-8"))
        except Exception:
            continue
        if not isinstance(doc, dict) or "statusLine" not in doc:
            continue
        sl = doc["statusLine"]
        if sl is None:
            break
        if not isinstance(sl, dict):
            continue
        cmd = sl.get("command")
        if isinstance(cmd, str) and any(tok in cmd for tok in OWNED_TOKENS):
            continue
        if sl.get("type") == "command" and isinstance(cmd, str) and cmd.strip():
            upstream_cmd = cmd
            break

sys.stdout.write(rl_json + "\n" + upstream_cmd)' 2>/dev/null) || true
  elif command -v node >/dev/null 2>&1; then
    IFS= read -r -d '' rl_and_cmd < <(printf '%s' "$payload" | \
      node -e '
const fs = require("fs");
const path = require("path");
const MAX_BYTES = 256 * 1024;
const OWNED = ["orkworks:harness-integration:", "--report-rate-limits", "-ReportRateLimits"];
let data = null;
try { data = JSON.parse(fs.readFileSync(0, "utf8")); } catch {}
let rlJson = "";
if (data && typeof data === "object" && !Array.isArray(data) && data.rate_limits && typeof data.rate_limits === "object" && !Array.isArray(data.rate_limits)) {
  const out = {};
  for (const [src, dst] of [["five_hour", "fiveHour"], ["seven_day", "sevenDay"]]) {
    const entry = data.rate_limits[src];
    if (!entry || typeof entry !== "object" || Array.isArray(entry)) continue;
    const used = entry.used_percentage;
    if (typeof used !== "number" || !Number.isFinite(used)) continue;
    const item = { usedPercentage: used };
    const resets = entry.resets_at;
    if ((typeof resets === "number" && Number.isFinite(resets)) || typeof resets === "string") item.resetsAt = resets;
    out[dst] = item;
  }
  if (Object.keys(out).length > 0) rlJson = JSON.stringify(out);
}
let upstreamCmd = "";
if (process.env.ORKWORKS_STATUSLINE_CHAINING !== "1") {
  let projectDir = process.env.CLAUDE_PROJECT_DIR || "";
  if (!projectDir && data && typeof data === "object" && !Array.isArray(data)) {
    if (data.workspace && typeof data.workspace === "object" && typeof data.workspace.project_dir === "string" && data.workspace.project_dir) {
      projectDir = data.workspace.project_dir;
    } else if (typeof data.cwd === "string" && data.cwd) {
      projectDir = data.cwd;
    }
  }
  if (!projectDir) { try { projectDir = process.cwd(); } catch {} }
  const candidates = [];
  if (projectDir) candidates.push(path.join(projectDir, ".claude", "settings.json"));
  if (process.env.CLAUDE_CONFIG_DIR) candidates.push(path.join(process.env.CLAUDE_CONFIG_DIR, "settings.json"));
  else if (process.env.HOME) candidates.push(path.join(process.env.HOME, ".claude", "settings.json"));
  for (const filePath of candidates) {
    let doc = null;
    try {
      const fd = fs.openSync(filePath, "r");
      try {
        const buf = Buffer.alloc(MAX_BYTES + 1);
        const bytesRead = fs.readSync(fd, buf, 0, MAX_BYTES + 1, 0);
        if (bytesRead > MAX_BYTES) continue;
        doc = JSON.parse(buf.subarray(0, bytesRead).toString("utf8"));
      } finally { fs.closeSync(fd); }
    } catch { continue; }
    if (!doc || typeof doc !== "object" || Array.isArray(doc) || !Object.prototype.hasOwnProperty.call(doc, "statusLine")) continue;
    const sl = doc.statusLine;
    if (sl === null) break;
    if (!sl || typeof sl !== "object" || Array.isArray(sl)) continue;
    const cmd = typeof sl.command === "string" ? sl.command : "";
    if (cmd && OWNED.some((tok) => cmd.includes(tok))) continue;
    if (sl.type === "command" && cmd.trim()) { upstreamCmd = cmd; break; }
  }
}
process.stdout.write(rlJson + "\n" + upstreamCmd);
' 2>/dev/null) || true
  elif [ "${ORKWORKS_STATUSLINE_CHAINING:-}" != "1" ] && command -v awk >/dev/null 2>&1; then
    awk_candidates=()
    awk_project_dir="${CLAUDE_PROJECT_DIR:-${PWD:-}}"
    if [ -n "$awk_project_dir" ]; then
      awk_candidates+=("$awk_project_dir/.claude/settings.json")
    fi
    if [ -n "${CLAUDE_CONFIG_DIR:-}" ]; then
      awk_candidates+=("$CLAUDE_CONFIG_DIR/settings.json")
    elif [ -n "${HOME:-}" ]; then
      awk_candidates+=("$HOME/.claude/settings.json")
    fi
    for awk_cand in "${awk_candidates[@]}"; do
      if [ ! -f "$awk_cand" ] || [ ! -r "$awk_cand" ]; then
        continue
      fi
      awk_out=""
      IFS= read -r -d '' awk_out < <(LC_ALL=C awk '
function skip_ws() {
  while (pos <= slen) {
    c = substr(src, pos, 1)
    if (c == " " || c == "\t" || c == "\r" || c == "\n") pos++
    else break
  }
}
function hex_val(ch, idx) {
  idx = index("0123456789abcdefABCDEF", ch)
  if (idx == 0) return -1
  if (idx > 16) return idx - 7
  return idx - 1
}
function read_hex4(   h1, h2, h3, h4) {
  if (pos + 3 > slen) return -1
  h1 = hex_val(substr(src, pos, 1))
  h2 = hex_val(substr(src, pos + 1, 1))
  h3 = hex_val(substr(src, pos + 2, 1))
  h4 = hex_val(substr(src, pos + 3, 1))
  if (h1 < 0 || h2 < 0 || h3 < 0 || h4 < 0) return -1
  pos += 4
  return ((h1 * 16 + h2) * 16 + h3) * 16 + h4
}
function utf8_encode(cp) {
  if (cp <= 127) return sprintf("%c", cp)
  if (cp <= 2047) return sprintf("%c%c", 192 + int(cp / 64), 128 + (cp % 64))
  if (cp <= 65535) return sprintf("%c%c%c", 224 + int(cp / 4096), 128 + (int(cp / 64) % 64), 128 + (cp % 64))
  return sprintf("%c%c%c%c", 240 + int(cp / 262144), 128 + (int(cp / 4096) % 64), 128 + (int(cp / 64) % 64), 128 + (cp % 64))
}
function parse_string(   out, c, e, code, low, cp) {
  if (substr(src, pos, 1) != "\"") return 0
  pos++
  out = ""
  while (pos <= slen) {
    c = substr(src, pos, 1)
    pos++
    if (c == "\"") { str_val = out; return 1 }
    if (c == "\\") {
      if (pos > slen) return 0
      e = substr(src, pos, 1)
      pos++
      if (e == "\"" || e == "\\" || e == "/") out = out e
      else if (e == "b") out = out "\b"
      else if (e == "f") out = out "\f"
      else if (e == "n") out = out "\n"
      else if (e == "r") out = out "\r"
      else if (e == "t") out = out "\t"
      else if (e == "u") {
        code = read_hex4()
        if (code < 0) return 0
        if (code >= 55296 && code <= 56319) {
          if (substr(src, pos, 2) != "\\u") return 0
          pos += 2
          low = read_hex4()
          if (low < 56320 || low > 57343) return 0
          cp = 65536 + (code - 55296) * 1024 + (low - 56320)
          out = out utf8_encode(cp)
        } else if (code >= 56320 && code <= 57343) {
          return 0
        } else if (code > 0) {
          out = out utf8_encode(code)
        }
      } else return 0
    } else {
      out = out c
    }
  }
  return 0
}
function skip_number(   c, digits) {
  if (substr(src, pos, 1) == "-") pos++
  if (pos > slen) return 0
  c = substr(src, pos, 1)
  if (c == "0") { pos++ }
  else if (c >= "1" && c <= "9") {
    while (pos <= slen) {
      c = substr(src, pos, 1)
      if (c >= "0" && c <= "9") pos++
      else break
    }
  } else return 0
  if (substr(src, pos, 1) == ".") {
    pos++; digits = 0
    while (pos <= slen) {
      c = substr(src, pos, 1)
      if (c >= "0" && c <= "9") { pos++; digits++ }
      else break
    }
    if (digits == 0) return 0
  }
  c = substr(src, pos, 1)
  if (c == "e" || c == "E") {
    pos++
    c = substr(src, pos, 1)
    if (c == "+" || c == "-") pos++
    digits = 0
    while (pos <= slen) {
      c = substr(src, pos, 1)
      if (c >= "0" && c <= "9") { pos++; digits++ }
      else break
    }
    if (digits == 0) return 0
  }
  return 1
}
function skip_value(depth,   c) {
  if (depth > 64) return 0
  skip_ws()
  if (pos > slen) return 0
  c = substr(src, pos, 1)
  if (c == "\"") return parse_string()
  if (c == "{") {
    pos++; skip_ws()
    if (substr(src, pos, 1) == "}") { pos++; return 1 }
    while (1) {
      skip_ws()
      if (!parse_string()) return 0
      skip_ws()
      if (substr(src, pos, 1) != ":") return 0
      pos++
      if (!skip_value(depth + 1)) return 0
      skip_ws()
      c = substr(src, pos, 1)
      if (c == ",") { pos++; continue }
      if (c == "}") { pos++; return 1 }
      return 0
    }
  }
  if (c == "[") {
    pos++; skip_ws()
    if (substr(src, pos, 1) == "]") { pos++; return 1 }
    while (1) {
      if (!skip_value(depth + 1)) return 0
      skip_ws()
      c = substr(src, pos, 1)
      if (c == ",") { pos++; continue }
      if (c == "]") { pos++; return 1 }
      return 0
    }
  }
  if (substr(src, pos, 4) == "true") { pos += 4; return 1 }
  if (substr(src, pos, 5) == "false") { pos += 5; return 1 }
  if (substr(src, pos, 4) == "null") { pos += 4; return 1 }
  if (c == "-" || (c >= "0" && c <= "9")) return skip_number()
  return 0
}
function parse_status_line_obj(   key, c) {
  pos++; skip_ws()
  if (substr(src, pos, 1) == "}") { pos++; return 1 }
  while (1) {
    skip_ws()
    if (!parse_string()) return 0
    key = str_val
    skip_ws()
    if (substr(src, pos, 1) != ":") return 0
    pos++; skip_ws()
    if (key == "type" && substr(src, pos, 1) == "\"") {
      if (!parse_string()) return 0
      sl_type = str_val
    } else if (key == "command" && substr(src, pos, 1) == "\"") {
      if (!parse_string()) return 0
      sl_cmd = str_val
    } else {
      if (!skip_value(2)) return 0
    }
    skip_ws()
    c = substr(src, pos, 1)
    if (c == ",") { pos++; continue }
    if (c == "}") { pos++; return 1 }
    return 0
  }
}
{
  src = (NR == 1 ? $0 : src "\n" $0)
  if (length(src) > 262144) { too_big = 1; exit 0 }
}
END {
  if (too_big) exit 0
  slen = length(src)
  if (slen == 0) exit 0
  pos = 1
  skip_ws()
  if (substr(src, pos, 1) != "{") exit 0
  pos++; skip_ws()
  if (substr(src, pos, 1) != "}") {
    while (1) {
      skip_ws()
      if (!parse_string()) exit 0
      key = str_val
      skip_ws()
      if (substr(src, pos, 1) != ":") exit 0
      pos++; skip_ws()
      if (key == "statusLine") {
        sl_null = 0; sl_type = ""; sl_cmd = ""
        if (substr(src, pos, 4) == "null") {
          pos += 4; sl_null = 1
        } else if (substr(src, pos, 1) == "{") {
          if (!parse_status_line_obj()) exit 0
        } else {
          if (!skip_value(1)) exit 0
        }
      } else {
        if (!skip_value(1)) exit 0
      }
      skip_ws()
      c = substr(src, pos, 1)
      if (c == ",") { pos++; continue }
      if (c == "}") { pos++; break }
      exit 0
    }
  } else {
    pos++
  }
  skip_ws()
  if (pos <= slen) exit 0
  if (sl_null) { printf "NULL\n"; exit 0 }
  if (sl_type == "command") {
    trimmed = sl_cmd
    gsub(/^[ \t\r\n]+|[ \t\r\n]+$/, "", trimmed)
    if (trimmed == "") exit 0
    if (index(sl_cmd, "orkworks:harness-integration:") || index(sl_cmd, "--report-rate-limits") || index(sl_cmd, "-ReportRateLimits")) exit 0
    printf "CMD\n%s", sl_cmd
  }
}' "$awk_cand" 2>/dev/null) || true
      awk_kind="${awk_out%%$'\n'*}"
      if [ "$awk_kind" = "NULL" ]; then
        break
      elif [ "$awk_kind" = "CMD" ] && [ "$awk_out" != "$awk_kind" ]; then
        rl_and_cmd=$'\n'"${awk_out#*$'\n'}"
        break
      fi
    done
  fi

  rate_limits_payload="${rl_and_cmd%%$'\n'*}"
  if [ "$rl_and_cmd" = "$rate_limits_payload" ]; then
    upstream_status_line=""
  else
    upstream_status_line="${rl_and_cmd#*$'\n'}"
  fi

  if [ -n "${ORKWORKS_SESSION_ID:-}" ] && [ -n "${ORKWORKS_PORT:-}" ] && [ -n "$rate_limits_payload" ]; then
    printf '%s\n' "header = \"Authorization: Bearer ${ORKWORKS_REPORT_TOKEN:-}\"" |
    curl --config - -sS --max-time 5 --connect-timeout 2 -X POST \
      "http://127.0.0.1:$ORKWORKS_PORT/sessions/$ORKWORKS_SESSION_ID/rate-limits" \
      -H "Content-Type: application/json" \
      -d "$rate_limits_payload" >/dev/null 2>&1 || true
  fi

  if [ -n "$upstream_status_line" ] && [ "${ORKWORKS_STATUSLINE_CHAINING:-}" != "1" ]; then
    printf '%s' "$payload" | env -u ORKWORKS_REPORT_TOKEN -u ORKWORKS_PROMPT_HOOK_GENERATION \
      ORKWORKS_STATUSLINE_CHAINING=1 \
      sh -c "$upstream_status_line"
    exit $?
  fi
  exit 0
fi

# Capture once, before parsing or network I/O. UUID filenames carry no order.
diagnostic_observed=""
if [ "${ORKWORKS_CODEX_DIAGNOSTIC_PROTOCOL:-}" = "1" ]; then
  case "$marker/$event" in
    *:codex/PreToolUse|*:codex/PermissionRequest|*:codex/PostToolUse)
      diagnostic_observed=$(python3 -I -B -c 'import time;print(time.time_ns()//1000)' 2>/dev/null) || true ;;
  esac
fi
native_observed_at=""
if [ "${ORKWORKS_CODEX_NATIVE_APPROVAL:-}" = "1" ]; then
  native_observed_at="$(python3 -c 'from datetime import datetime,timezone; print(datetime.now(timezone.utc).isoformat(timespec="microseconds").replace("+00:00","Z"))' 2>/dev/null)" || true
fi

payload="$(cat || true)"

# Plan-path mode is its own exit path: extract the harness-written file path
# from the JSON stdin payload (`tool_input.file_path` — Claude's shape), apply
# a cheap lexical whitelist that defers real validation to the sidecar, POST
# once to /sessions/:id/plan-path, and exit before any attention or harness-
# session flow runs. The cheap filter exists only to keep unrelated Write/Edit
# calls from spamming the route; report_session_plan_path canonicalizes,
# rejects non-Markdown, workspace-escaping, symlink-pivoting, and missing
# files — the filter here is never the authority.
if [ "$report_plan_path" = "yes" ]; then
  if [ -n "${ORKWORKS_SESSION_ID:-}" ] && [ -n "${ORKWORKS_PORT:-}" ]; then
    file_path="$(printf '%s' "$payload" | \
      python3 -c 'import json,sys;
data = json.load(sys.stdin) if sys.stdin else {}
ti = data.get("tool_input") if isinstance(data, dict) else None
print(((ti.get("file_path") if isinstance(ti, dict) else None) or "") if isinstance(data, dict) else "")' 2>/dev/null)" || true
    case "$file_path" in
      # Markdown only — the sidecar rejects anything else, but skip the
      # round-trip here.
      *.md)
        # Recognized plan/spec roots: `*/specs/*`, `*/docs/superpowers/plans/*`,
        # `*/docs/superpowers/specs/*`. Bash case patterns anchor each segment
        # with a `/` so a directory like `myspecs/` or `docs/specs/` does not
        # match.
        case "$file_path" in
          */specs/*|*/docs/superpowers/plans/*|*/docs/superpowers/specs/*)
            # sed's `[\\"]` escaping only covers backslashes/quotes; POSIX
            # filenames may legally contain newlines or other control
            # characters, which would otherwise land unescaped inside the
            # JSON string literal. json.dumps escapes the full set.
            plan_path_payload="$(python3 -c 'import json,sys; print(json.dumps({"planPath": sys.argv[1]}, separators=(",", ":")))' "$file_path" 2>/dev/null)" || true
            if [ -n "$plan_path_payload" ]; then
              # The token travels on stdin so it never appears in argv.
              printf '%b' "header = \"Authorization: Bearer ${ORKWORKS_REPORT_TOKEN:-}\"\n" |
              curl --config - -sS --max-time 5 --connect-timeout 2 -X POST \
                "http://127.0.0.1:$ORKWORKS_PORT/sessions/$ORKWORKS_SESSION_ID/plan-path" \
                -H "Content-Type: application/json" \
                -d "$plan_path_payload" >/dev/null || true
            fi
            ;;
        esac
        ;;
    esac
  fi
  exit 0
fi

# Claude Code's hook JSON includes both "cwd" (its own current working
# directory — issue #241) and "session_id" on every event; extract both from
# one parse of the same payload rather than spawning python3 twice. Codex's
# SessionStart payload carries other fields too (cwd, hook_event_name,
# source, ...). The native ID may be recovered from any owned Codex hook;
# SessionStart alone supplies lifecycle metadata used by the replacement guard.
# Codex documents subagent hook IDs as the owning parent session ID. Copilot's
# notification payload uses camelCase "sessionId" (not "session_id") per
# https://docs.github.com/en/copilot/reference/hooks-reference, alongside its
# own "cwd". `session_source` doubles as
# the harness-session "source" field below and as the marker for "this event
# isn't a needs-input signal" further down — one extraction point instead of
# matching "$marker" a second and third time.
reported_cwd=""
harness_session_id=""
session_start_source=""
session_start_event=""
session_start_observed_at=""
session_source=""
prompt_notification_type=""
claude_prompt_event_valid="no"
prompt_observed_at=""
codex_attention="no"
codex_capture_only="no"
attention_post_kind="not_applicable"
attention_curl_exit=""
attention_http_status=""
harness_session_post_kind="skipped_no_harness_session_id"
session_curl_exit=""
session_http_status=""
native_registration_accepted="no"

# Keep Codex delivery failures silent. Other harnesses retain curl stderr.
reporter_curl() {
  if [ "$session_source" = "codex_hook" ]; then
    curl "$@" 2>/dev/null
  else
    curl "$@"
  fi
}

case "$marker" in
  *:claude-code)
    # Single line delimited by the ASCII unit separator (0x1F), not two
    # lines: `mapfile`/`readarray` are bash 4+ only and macOS ships bash 3.2
    # by default. A whitespace delimiter (tab/space) would silently strip a
    # leading empty field via `read`'s IFS-whitespace-collapsing behavior
    # (e.g. an absent cwd would shift session_id into the cwd variable) — 0x1F
    # is non-whitespace, so `read` preserves empty fields correctly.
    claude_fields="$(
      printf '%s' "$payload" |
      python3 -c '
import hashlib, json, os, re, sys
def fields(pairs):
    result = dict(pairs)
    if len(result) != len(pairs):
        result.pop("prompt_id", None)
    return result
data = json.load(sys.stdin, object_pairs_hook=fields)
event = sys.argv[1]
def safe(value):
    return value if isinstance(value, str) and not any(ord(c) < 32 or 127 <= ord(c) <= 159 for c in value) else ""
matches = data.get("hook_event_name") == event
# Registration and permission to replace a binding have different requirements.
clear = (matches and event == "SessionStart" and data.get("source") == "clear"
         and not any(key in data for key in ("agent_id", "agent_type", "reason")))
valid = matches and event in ("Notification", "UserPromptSubmit")
notification = safe(data.get("notification_type")) if event == "Notification" and valid else ""
digest = ""
prompt = safe(data.get("prompt_id"))
if matches and event == "UserPromptSubmit" and re.fullmatch(
        r"[0-9a-fA-F]{8}(?:-[0-9a-fA-F]{4}){3}-[0-9a-fA-F]{12}", prompt):
    generation = os.environ.get("ORKWORKS_PROMPT_HOOK_GENERATION", "")
    material = f"orkworks:claude-prompt:v1\0{generation}\0{prompt.lower()}"
    digest = hashlib.sha256(material.encode()).hexdigest()
print("\x1f".join((safe(data.get("cwd")), safe(data.get("session_id")).strip(),
                   "clear" if clear else "", notification, "yes" if valid else "no", digest)))
' "$event" 2>/dev/null
    )" || true
    IFS=$'\x1f' read -r reported_cwd harness_session_id session_start_source prompt_notification_type claude_prompt_event_valid claude_prompt_digest <<< "$claude_fields"
    if [ "$event" = "SessionStart" ] && [ "$session_start_source" = "clear" ]; then
      session_start_event="SessionStart"
    fi
    session_source="claude_hook"
    ;;
  *:codex)
    codex_fields="$(
      printf '%s' "$payload" |
      python3 -c 'import json,sys; data=json.load(sys.stdin); is_start=sys.argv[1] == "SessionStart"; safe=lambda value: value if isinstance(value,str) and not any(ord(char) < 32 or 127 <= ord(char) <= 159 for char in value) else ""; source=safe(data.get("source")) if is_start else ""; session_id=safe(data.get("session_id")); print("%s\x1f%s" % (session_id, source if source in {"startup", "resume", "clear", "compact"} else ""))' "$event" 2>/dev/null
    )" || true
    IFS=$'\x1f' read -r harness_session_id session_start_source <<< "$codex_fields"
    if [ -n "$session_start_source" ]; then
      session_start_event="SessionStart"
    fi
    session_source="codex_hook"
    case "$event" in
      UserPromptSubmit)
        status="working"
        codex_attention="yes"
        ;;
      PermissionRequest)
        status="waiting_for_input"
        codex_attention="yes"
        ;;
      Stop)
        status="idle"
        codex_attention="yes"
        ;;
      SessionStart)
        ;;
      PreToolUse|PostToolUse)
        codex_capture_only="yes"
        attention_post_kind="skipped_capture_only"
        harness_session_post_kind="skipped_capture_only"
        ;;
    esac
    ;;
  *:copilot)
    copilot_fields="$(
      printf '%s' "$payload" |
        python3 -c 'import datetime,json,sys; data=json.load(sys.stdin); event=sys.argv[1]; safe=lambda value: value if isinstance(value,str) and not any(ord(char) < 32 or 127 <= ord(char) <= 159 for char in value) else ""; source=safe(data.get("source")) if event == "sessionStart" else ""; notification=safe(data.get("notification_type")) if event == "notification" else ""; timestamp=data.get("timestamp") if event in ("notification","userPromptSubmitted") else ""; start_ts=data.get("timestamp") if event == "sessionStart" else ""; session_id=safe(data.get("sessionId")).strip();
def iso(value):
 if isinstance(value,(int,float)) and not isinstance(value,bool): return datetime.datetime.fromtimestamp(value/1000,datetime.timezone.utc).isoformat(timespec="microseconds").replace("+00:00","Z")
 return ""
print("%s\x1f%s\x1f%s\x1f%s\x1f%s\x1f%s" % (safe(data.get("cwd")), session_id, source if source == "new" else "", notification, iso(timestamp), iso(start_ts)))' "$event" 2>/dev/null
    )" || true
    IFS=$'\x1f' read -r reported_cwd harness_session_id session_start_source prompt_notification_type prompt_observed_at session_start_observed_at <<< "$copilot_fields"
    if [ "$event" = "sessionStart" ] && [ "$session_start_source" = "new" ]; then
      session_start_event="sessionStart"
    fi
    session_source="copilot_hook"
    ;;
  *:antigravity)
    # Antigravity hook payloads are camelCase: `conversationId` and `cwd` on
    # every event, `invocationNum` on PreInvocation and `fullyIdle` on Stop
    # (https://antigravity.google/docs/hooks.md). One parse, 0x1F-delimited
    # for the same empty-field reason as the Claude branch above.
    antigravity_fields="$(
      printf '%s' "$payload" |
        python3 -c 'import json,sys
try: data=json.load(sys.stdin)
except Exception: data={}
data=data if isinstance(data,dict) else {}
safe=lambda value: value if isinstance(value,str) and not any(ord(char) < 32 or 127 <= ord(char) <= 159 for char in value) else ""
invocation=data.get("invocationNum")
print("%s\x1f%s\x1f%s\x1f%s" % (safe(data.get("cwd")), safe(data.get("conversationId")).strip(), "yes" if invocation == 0 and not isinstance(invocation,bool) else "no", "yes" if data.get("fullyIdle") is True else "no"))' 2>/dev/null
    )" || true
    IFS=$'\x1f' read -r reported_cwd harness_session_id antigravity_first_invocation antigravity_fully_idle <<< "$antigravity_fields"
    session_source="antigravity_hook"
    ;;
esac

# Antigravity reports identity once per conversation (SessionStart, or the
# first PreInvocation if that report was lost) and attention from PreInvocation
# (working, every model call) and a fully idle Stop. Its hooks may print JSON
# that steers the agent, so the reporter prints nothing. Needs-You is not a
# hook signal, so no waiting status is ever reported here.
if [ "$session_source" = "antigravity_hook" ]; then
  # Receipts are opt-in diagnostics, never attention or permission authority.
  antigravity_capture="${ORKWORKS_ANTIGRAVITY_RECEIPT_DIR:-}"
  harness_session_post_kind="not_applicable"
  if [ "$event" = "SessionStart" ] || { [ "$event" = "PreInvocation" ] && [ "$antigravity_first_invocation" = "yes" ]; }; then
    harness_session_post_kind="missing_identity"
    if [ -n "$harness_session_id" ]; then harness_session_post_kind="missing_environment"; fi
  fi
  case "$event" in
    PreInvocation) attention_post_kind="missing_environment" ;;
    Stop) [ "$antigravity_fully_idle" = "yes" ] && attention_post_kind="missing_environment" ;;
  esac
  if [ -n "${ORKWORKS_SESSION_ID:-}" ] && [ -n "${ORKWORKS_PORT:-}" ]; then
    antigravity_curl_config=""
    if [ -n "${ORKWORKS_REPORT_TOKEN:-}" ]; then
      antigravity_curl_config="header = \"Authorization: Bearer $ORKWORKS_REPORT_TOKEN\"\nheader = \"Content-Type: application/json\"\n"
    fi
    antigravity_post() {
      antigravity_result_args=(--output /dev/null)
      if [ -n "$antigravity_capture" ]; then
        antigravity_result_args+=(--write-out '%{http_code}')
      fi
      antigravity_curl_exit=0
      antigravity_http_status=$(printf '%b' "$antigravity_curl_config" |
        curl --config - -sS --max-time 5 --connect-timeout 2 -X POST \
          "http://127.0.0.1:$ORKWORKS_PORT/sessions/$ORKWORKS_SESSION_ID/$1" \
          -H "Content-Type: application/json" -d "$2" "${antigravity_result_args[@]}") || antigravity_curl_exit=$?
    }
    if [ -n "$harness_session_id" ] && { [ "$event" = "SessionStart" ] || { [ "$event" = "PreInvocation" ] && [ "$antigravity_first_invocation" = "yes" ]; }; }; then
      antigravity_post harness-session "$(python3 -c 'import json,sys; data={"harnessSessionId":sys.argv[1],"source":"antigravity_hook","confidence":0.98}
if sys.argv[2]: data["cwd"]=sys.argv[2]
print(json.dumps(data,separators=(",",":")))' "$harness_session_id" "$reported_cwd")"
      harness_session_post_kind="posted"
      session_curl_exit="${antigravity_curl_exit:-}"
      session_http_status="${antigravity_http_status:-}"
    fi
    antigravity_status=""
    case "$event" in
      PreInvocation) antigravity_status="working" ;;
      Stop) [ "$antigravity_fully_idle" = "yes" ] && antigravity_status="idle" ;;
    esac
    if [ -n "$antigravity_status" ]; then attention_post_kind="missing_token"; fi
    if [ -n "$antigravity_status" ] && [ -n "${ORKWORKS_REPORT_TOKEN:-}" ]; then
      antigravity_post attention "$(python3 -c 'import json,sys
from datetime import datetime, timezone
data={"status":sys.argv[1],"source":"antigravity_hook","event":sys.argv[2],"observedAt":datetime.now(timezone.utc).isoformat(timespec="microseconds").replace("+00:00","Z")}
if sys.argv[3]: data["cwd"]=sys.argv[3]
print(json.dumps(data,separators=(",",":")))' "$antigravity_status" "$event" "$reported_cwd")"
      attention_post_kind="posted"
      attention_curl_exit="${antigravity_curl_exit:-}"
      attention_http_status="${antigravity_http_status:-}"
    fi
  fi
  if [ -n "$antigravity_capture" ]; then
    # Never read old receipts, share Codex diagnostics, or emit hook output.
    # Walk with directory descriptors: reject symlinks in every component and
    # validate the opened leaf, not a pathname that could have been replaced.
    python3 -c '
import json, os, re, stat, sys, uuid
from datetime import datetime, timezone
path, event = sys.argv[1:3]
if event not in ("SessionStart", "PreInvocation", "Stop"):
    raise SystemExit(0)
parts = path.split("/")
if not path.startswith("/") or any(p in ("", ".", "..") for p in parts[1:]):
    raise SystemExit(0)

def result(kind, code, status):
    if kind == "posted":
        if not re.fullmatch(r"[0-9]{1,3}", code) or not re.fullmatch(r"[0-9]{3}", status):
            raise ValueError("invalid transport result")
        return {"curlExit": int(code), "httpStatus": status}
    if kind not in ("not_applicable", "missing_identity", "missing_environment", "missing_token"):
        raise ValueError("invalid skip")
    return {"result": kind}

record = {
    "schemaVersion": 1, "receiptId": uuid.uuid4().hex,
    "observedAt": datetime.now(timezone.utc).isoformat(timespec="microseconds").replace("+00:00", "Z"),
    "event": event,
    "harnessSessionPost": result(*sys.argv[3:6]),
    "attentionPost": result(*sys.argv[6:9]),
}
encoded = (json.dumps(record, separators=(",", ":")) + "\n").encode()
if len(encoded) > 1024:
    raise SystemExit(0)
flags = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW
folder = os.open("/", flags)
temporary = None
try:
    for part in parts[1:]:
        child = os.open(part, flags, dir_fd=folder)
        os.close(folder)
        folder = child
    info = os.fstat(folder)
    if info.st_uid != os.geteuid() or stat.S_IMODE(info.st_mode) & 0o077:
        raise SystemExit(0)
    pending = ".pending-" + uuid.uuid4().hex
    fd = os.open(pending, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o600, dir_fd=folder)
    temporary = pending
    with os.fdopen(fd, "wb") as output:
        output.write(encoded)
        output.flush()
        os.fsync(output.fileno())
    for slot in range(32):
        try:
            os.link(temporary, "receipt-%02d.json" % slot,
                    src_dir_fd=folder, dst_dir_fd=folder, follow_symlinks=False)
            break
        except FileExistsError:
            continue
finally:
    if temporary is not None:
        os.unlink(temporary, dir_fd=folder)
    os.close(folder)
' "$antigravity_capture" "$event" \
      "$harness_session_post_kind" "$session_curl_exit" "$session_http_status" \
      "$attention_post_kind" "$attention_curl_exit" "$attention_http_status" >/dev/null 2>&1 || true
  fi
  exit 0
fi

# Native Pre/Post are correlation only. Suppress a permission HTTP wait only
# after a complete, bounded scalar envelope has been atomically published.
native_approval_spooled="no"
if [ "$session_source" = "codex_hook" ] && [ "${ORKWORKS_CODEX_NATIVE_APPROVAL:-}" = "1" ] && \
   [ -n "${ORKWORKS_CODEX_SESSION_REPORT_DIR:-}" ] && [ -n "${ORKWORKS_REPORT_TOKEN:-}" ] && \
   [ -n "${ORKWORKS_SESSION_ID:-}" ] && [ -n "$native_observed_at" ]; then
  case "$event" in
    PreToolUse|PermissionRequest|PostToolUse|Stop|UserPromptSubmit)
      if printf '%s' "$payload" | python3 -c '
import json, os, re, sys, tempfile
raw = json.load(sys.stdin)
valid_id = lambda v: isinstance(v,str) and re.fullmatch(r"[A-Za-z0-9_-]{1,128}",v) is not None
if not isinstance(raw,dict) or not valid_id(raw.get("session_id")) or not re.fullmatch(r"[a-f0-9]{64}",sys.argv[3]):
    raise SystemExit(2)
report = {"rootId":raw["session_id"], "event":sys.argv[1], "observedAt":sys.argv[2], "hookFingerprint":sys.argv[3]}
for source,target in (("turn_id","turnId"),("tool_use_id","toolUseId")):
    value = raw.get(source)
    report[target] = value if valid_id(value) else None
encoded = json.dumps({"approval":report},separators=(",",":")).encode()
if len(encoded) > 4096: raise SystemExit(2)
directory = sys.argv[4]
fd, temporary = tempfile.mkstemp(prefix=".pending-",dir=directory)
try:
    with os.fdopen(fd,"wb") as output:
        output.write(encoded)
        output.flush()
        os.fsync(output.fileno())
    for slot in range(64):
        published = os.path.join(directory,"approval-%02d.json" % slot)
        try:
            os.link(temporary,published)
        except FileExistsError:
            continue
        os.unlink(temporary)
        temporary = None
        break
    else:
        raise RuntimeError("native approval mailbox is full")
except Exception:
    try:
        if temporary: os.unlink(temporary)
    except OSError: pass
    raise
' "$event" "$native_observed_at" "$hook_fingerprint" "$ORKWORKS_CODEX_SESSION_REPORT_DIR" 2>/dev/null; then
        if [ "$event" = "PermissionRequest" ]; then
          native_approval_spooled="yes"
          attention_post_kind="enqueued"
        fi
      fi
      ;;
  esac
fi

# Codex's SessionStart event captures identity only. Turn events carry their
# explicit normalized status and provenance so the sidecar can validate the
# deterministic signal without trusting mutable payload text.
if [ "$native_approval_spooled" != "yes" ] && [ "$codex_capture_only" != "yes" ] && [ "$session_source" = "codex_hook" ] && [ -n "${ORKWORKS_SESSION_ID:-}" ] && [ -n "${ORKWORKS_PORT:-}" ] && \
  { [ "$session_source" != "codex_hook" ] || [ "$codex_attention" = "yes" ]; }; then
  observed_at="$native_observed_at"
  if [ -z "$observed_at" ]; then observed_at="$(python3 -c 'from datetime import datetime, timezone; print(datetime.now(timezone.utc).isoformat(timespec="microseconds").replace("+00:00", "Z"))')"; fi
  attention_payload="$(python3 -c '
import json, sys
payload = {"status":sys.argv[1], "observedAt":sys.argv[2]}
cwd, source, event_name, fingerprint = sys.argv[3:]
if cwd:
    payload["cwd"] = cwd
if source == "codex_hook":
    payload["source"] = source
    payload["event"] = event_name
    if fingerprint:
        payload["hookFingerprint"] = fingerprint
print(json.dumps(payload))
' "$status" "$observed_at" "$reported_cwd" "$session_source" "$event" "$hook_fingerprint")"
  attention_post_kind="posted"
  attention_curl_exit=0
  attention_http_status=$(printf '%b' "header = \"Authorization: Bearer ${ORKWORKS_REPORT_TOKEN:-}\"\n" |
    reporter_curl --config - -sS --max-time 5 --connect-timeout 2 -X POST "http://127.0.0.1:$ORKWORKS_PORT/sessions/$ORKWORKS_SESSION_ID/attention" \
    -H "Content-Type: application/json" \
    -d "$attention_payload" --output /dev/null --write-out '%{http_code}') || attention_curl_exit=$?
elif [ "$native_approval_spooled" != "yes" ] && [ "$session_source" = "codex_hook" ] && [ "$codex_attention" = "yes" ]; then
  attention_post_kind="skipped_missing_environment"
fi

if [ "$codex_capture_only" != "yes" ] && [ -n "${ORKWORKS_SESSION_ID:-}" ] && [ -n "${ORKWORKS_PORT:-}" ] && [ -n "$harness_session_id" ] && [ -n "$session_source" ] && \
  { [ "$session_source" = "codex_hook" ] || { [ -n "${ORKWORKS_REPORT_TOKEN:-}" ] && [ -n "${ORKWORKS_PROMPT_HOOK_GENERATION:-}" ]; }; }; then
  escaped_session_id=$(printf '%s' "$harness_session_id" | sed 's/[\\"]/\\&/g')
  if [ "$session_source" = "claude_hook" ] || [ "$session_source" = "copilot_hook" ]; then
    session_payload="$(python3 -c 'import json,sys; data={"harnessSessionId":sys.argv[1],"source":sys.argv[2],"confidence":0.98,"promptHookGeneration":sys.argv[3]}; event,source,observed_at,cwd=sys.argv[4:];
if event and source:
 data["sessionStartEvent"]=event; data["sessionStartSource"]=source
 if source == "new": data["sessionStartObservedAt"]=observed_at
if cwd: data["cwd"]=cwd
print(json.dumps(data,separators=(",",":")))' "$harness_session_id" "$session_source" "$ORKWORKS_PROMPT_HOOK_GENERATION" "$session_start_event" "$session_start_source" "$session_start_observed_at" "$reported_cwd")"
  elif [ "$session_source" = "codex_hook" ] && [ -n "$hook_fingerprint" ]; then
    escaped_fingerprint=$(printf '%s' "$hook_fingerprint" | sed 's/[\\"]/\\&/g')
    session_payload=$(printf '{"harnessSessionId":"%s","source":"%s","confidence":0.98,"hookFingerprint":"%s"}' "$escaped_session_id" "$session_source" "$escaped_fingerprint")
  else
    session_payload=$(printf '{"harnessSessionId":"%s","source":"%s","confidence":0.98}' "$escaped_session_id" "$session_source")
  fi
  if [ "$session_source" = "codex_hook" ] && [ -n "$session_start_source" ] && [ "$session_start_event" = "SessionStart" ]; then
    session_payload="${session_payload%?},\"sessionStartSource\":\"$session_start_source\",\"sessionStartEvent\":\"$session_start_event\"}"
  fi
  session_curl_config=""
  if [ -n "${ORKWORKS_REPORT_TOKEN:-}" ]; then
    session_curl_config="header = \"Authorization: Bearer $ORKWORKS_REPORT_TOKEN\"\n"
  fi
  harness_session_post_kind="posted"
  session_curl_exit=""
  session_http_status=""
  report_spooled="no"
  if [ "$session_source" = "codex_hook" ] && [ -n "${ORKWORKS_CODEX_SESSION_REPORT_DIR:-}" ]; then
    if python3 -c '
import json, os, sys, tempfile, uuid
report = json.loads(sys.argv[1])
encoded = json.dumps({"report": report}, separators=(",", ":")).encode()
if len(encoded) > 4096:
    raise SystemExit(2)
directory = sys.argv[2]
fd, temporary = tempfile.mkstemp(prefix=".pending-", dir=directory)
try:
    with os.fdopen(fd, "wb") as output:
        output.write(encoded)
        output.flush()
        os.fsync(output.fileno())
    os.replace(temporary, os.path.join(directory, uuid.uuid4().hex + ".json"))
except Exception:
    try:
        os.unlink(temporary)
    except OSError:
        pass
    raise
' "$session_payload" "$ORKWORKS_CODEX_SESSION_REPORT_DIR" 2>/dev/null; then
      report_spooled="yes"
      harness_session_post_kind="enqueued"
    fi
  fi
  if [ "$report_spooled" != "yes" ]; then
    session_attempts=1
    session_timeout=5
    if [ "$session_source" = "claude_hook" ] && [ "$event" = "SessionStart" ]; then
      session_attempts=3
      session_timeout=2
    fi
    session_attempt=1
    while :; do
      session_curl_exit=0
      session_http_status=$(printf '%b' "$session_curl_config" |
        reporter_curl --config - -sS --max-time "$session_timeout" --connect-timeout 2 -X POST "http://127.0.0.1:$ORKWORKS_PORT/sessions/$ORKWORKS_SESSION_ID/harness-session" \
          -H "Content-Type: application/json" \
          -d "$session_payload" --output /dev/null --write-out '%{http_code}') || session_curl_exit=$?
      if [ "$session_attempt" -ge "$session_attempts" ]; then break; fi
      # Only transient startup/transport failure retries. Rejected authority
      # (400/401/403/409) must not be reinterpreted as a startup delay.
      if [ "$session_curl_exit" = "0" ] && [ "$session_http_status" != "503" ]; then break; fi
      session_attempt=$((session_attempt + 1))
      sleep 0.2
    done
  fi
  if { [ "$session_source" = "claude_hook" ] || [ "$session_source" = "copilot_hook" ]; }; then
    if [ "$session_curl_exit" = "0" ] && {
      [ "$session_http_status" = "200" ] || [ "$session_http_status" = "202" ];
    }; then
      native_registration_accepted="yes"
    else
      harness_session_post_kind="failed"
    fi
  fi
elif [ "$session_source" = "codex_hook" ] && [ "$codex_capture_only" != "yes" ]; then
  if [ -z "$harness_session_id" ]; then
    harness_session_post_kind="skipped_no_harness_session_id"
  else
    harness_session_post_kind="skipped_missing_environment"
  fi
elif { [ "$session_source" = "claude_hook" ] || [ "$session_source" = "copilot_hook" ]; } && [ "$codex_capture_only" != "yes" ]; then
  if [ -z "$harness_session_id" ]; then
    harness_session_post_kind="skipped_no_harness_session_id"
  else
    harness_session_post_kind="skipped_missing_authority_environment"
  fi
fi

# Register native identity before reporting a prompt or Copilot submission.
# The sidecar keeps submissions inert until prompt authority has activated.
prompt_notification_allowed="no"
prompt_status="waiting_for_input"
if [ "$session_source" = "claude_hook" ] && [ "$event" = "Notification" ] && [ "$claude_prompt_event_valid" = "yes" ]; then
  case "$prompt_notification_type" in
    permission_prompt|elicitation_dialog|elicitation_url_dialog) prompt_notification_allowed="yes" ;;
    idle_prompt) prompt_notification_allowed="yes"; prompt_status="idle" ;;
    elicitation_response|elicitation_complete) prompt_notification_allowed="yes"; prompt_status="working" ;;
  esac
elif [ "$session_source" = "claude_hook" ] && [ "$event" = "UserPromptSubmit" ] && [ "$claude_prompt_event_valid" = "yes" ]; then
  prompt_notification_allowed="yes"
  prompt_status="working"
elif [ "$session_source" = "copilot_hook" ] && [ "$event" = "notification" ]; then
  case "$prompt_notification_type" in
    permission_prompt|elicitation_dialog) prompt_notification_allowed="yes" ;;
  esac
elif [ "$session_source" = "copilot_hook" ] && [ "$event" = "userPromptSubmitted" ] && [ -n "$prompt_observed_at" ]; then
  prompt_notification_allowed="yes"
  prompt_status="working"
fi
if [ "$native_registration_accepted" = "yes" ] && [ "$prompt_notification_allowed" = "yes" ]; then
  attention_payload="$(printf '%s' "${claude_prompt_digest:-}" | python3 -c 'import json,sys; d={"status":sys.argv[8],"source":sys.argv[1],"event":sys.argv[2],"harnessSessionId":sys.argv[5],"promptHookGeneration":sys.argv[4]};
if sys.argv[1] == "claude_hook" and sys.argv[2] == "UserPromptSubmit":
    digest = sys.stdin.read()
    if digest: d["claudePromptDigest"] = digest
if sys.argv[3]: d["notificationType"]=sys.argv[3]
if sys.argv[1] == "copilot_hook" and sys.argv[6]: d["observedAt"]=sys.argv[6]
if sys.argv[7]: d["cwd"]=sys.argv[7]
print(json.dumps(d,separators=(",",":")))' "$session_source" "$event" "$prompt_notification_type" "$ORKWORKS_PROMPT_HOOK_GENERATION" "$harness_session_id" "$prompt_observed_at" "$reported_cwd" "$prompt_status")"
  attention_curl_config="header = \"Authorization: Bearer $ORKWORKS_REPORT_TOKEN\"\nheader = \"Content-Type: application/json\"\n"
  attention_curl_exit=0
  attention_http_status=$(printf '%b' "$attention_curl_config" |
    reporter_curl --config - -sS --max-time 5 --connect-timeout 2 -X POST "http://127.0.0.1:$ORKWORKS_PORT/sessions/$ORKWORKS_SESSION_ID/attention" \
      -d "$attention_payload" --output /dev/null --write-out '%{http_code}') || attention_curl_exit=$?
  if [ "$attention_curl_exit" = "0" ] && {
    [ "$attention_http_status" = "200" ] || [ "$attention_http_status" = "202" ];
  }; then
    attention_post_kind="posted"
  else
    attention_post_kind="failed"
  fi
fi

# Normal reporting is complete. A refused ticket never receives payload fields.
if [ "$session_source" = "codex_hook" ] && [ -n "$diagnostic_observed" ]; then
  if [ "$attention_post_kind" = "posted" ] && { [ "$attention_curl_exit" != "0" ] || [[ "$attention_http_status" != 2?? ]]; }; then
    attention_post_kind=failed
  fi
  { printf '%s' "$payload" | python3 -I -B "$(dirname -- "${BASH_SOURCE[0]}")/session-metadata.py" \
      hook-diagnostic "$event" "$attention_post_kind" "$diagnostic_observed"; } >/dev/null 2>&1 || true
fi

# Worktree-only reporting is independent of the qualified general metadata gate.
if [ "$session_source" = "codex_hook" ] && [ "$event" = "SessionStart" ]; then
  metadata_helper="$(dirname -- "${BASH_SOURCE[0]}")/session-metadata.py"
  if [ "${ORKWORKS_SESSION_METADATA_API_VERSION:-}" = "1" ] || [ "${ORKWORKS_SESSION_STORAGE_PROTOCOL+x}" = "x" ]; then
    python3 "$metadata_helper" instructions
  else
    python3 "$metadata_helper" worktree-instructions
  fi
elif [ "$session_source" = "claude_hook" ] && [ "$event" = "SessionStart" ]; then
  # Only the narrow location instructions are qualified for these adapters.
  python3 "$(dirname -- "${BASH_SOURCE[0]}")/session-metadata.py" worktree-instructions
elif [ "$session_source" = "copilot_hook" ] && [ "$event" = "sessionStart" ]; then
  # Copilot consumes additionalContext at the root, unlike Claude/Codex.
  python3 "$(dirname -- "${BASH_SOURCE[0]}")/session-metadata.py" worktree-instructions |
    python3 -c 'import json,sys; raw=sys.stdin.read(); data=json.loads(raw) if raw else None
if data: print(json.dumps({"additionalContext":data["hookSpecificOutput"]["additionalContext"]},separators=(",",":")))'
fi
