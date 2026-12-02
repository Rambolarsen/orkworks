---
type: Design
title: Terminal color detection for qualified harnesses
description: Proposed launch color hints and replay-safe OSC color replies for embedded terminals.
tags: [orkworks, terminal, appearance, harness]
status: draft
---

# Terminal color detection for qualified harnesses

[Issue #2348](https://github.com/Rambolarsen/orkworks/issues/2348) follows the
[appearance settings change](https://github.com/Rambolarsen/orkworks/pull/2350).
The launch-hint delivery is accepted under
[ADR 0127](../../adr/0127-runtime-terminal-launch-color.md). The fixed OSC
reply exception is accepted under
[ADR 0128](../../adr/0128-live-pty-color-reply-ownership.md). OSC implementation
and the first production qualification remain open.

## Evidence

The pinned xterm.js 6.0.0 browser terminal already answers OSC 10 and 11 from
its current theme service. Its replies use the same `onData` interface as
keystrokes. An isolated native Electron fixture using the renderer at
`ee8a02b3edc9a8540330d62df07c1342b7a893d1` and a simulated WebSocket emitted
zero replies during startup, two exact Phosphor Light replies once interactive,
and two more after reattach replayed the query. A separate local Shell PTY
fixture returned both reply pairs to the same process when the query was
replayed. These tests used supplied color values or the appearance-branch
palette and did not exercise a production sidecar or coding harness.

The sixteen default palette pairs at that head measured at least 7.06:1
foreground-to-background contrast. Explicit dark Phosphor foreground RGB
against light Phosphor background measured 1.49:1. Default palette contrast
alone cannot qualify a harness's truecolor output.

The PTY environment forwards inherited `COLORFGBG` today. The shared terminal
overrides set `TERM` and `COLORTERM`, but they have no embedded palette input.
The [MVP terminal contract](../../../specs/orkworks-mvp.md#session-lifetime)
and [live recovery ADR](../../adr/0121-live-terminal-output-recovery.md)
allow retained output to arrive on both attachment and catch-up. A replay
marker describes transport history. It cannot tell whether the process
already received a reply.

## Launch-hint delivery

Use a launch hint only for harness versions and platforms that demonstrate
that they read it and render readable light output. Start with an empty
qualification list. Preserve the existing manual opt-in and dark default
for other sessions. Leave coding-tool settings alone.

Resolve one effective terminal mode for an eligible launch before the PTY
spawns. Bind it to that runtime generation and use the same mode for its
launch environment, initial xterm palette and reattachment. For a qualified
runtime using the launch hint, apply a later appearance-mode change on its
next launch or resume. Switching selection, reattaching or recovering output
cannot change the mode of the existing process. Sessions outside the
launch-hint path retain the appearance change's manual controls.

Treat `COLORFGBG` as a coarse foreground/background hint for a proven reader.
Use `0;15` for light and `15;0` for dark only where the exact consumer
interprets those values as intended. Replace any inherited value for
qualified launches so it cannot contradict the selected mode. Unknown
versions, custom launch overrides, missing mode data, and known or possible
conflicts with an explicit coding-tool theme receive neither new hint.
Automatic mode stays dark in those cases and the existing environment
policy still applies. Qualify a harness only if the applicable theme
configuration can be established from documented, read-only evidence at
launch, or if the tested supported configurations all honor the hint.
Reject ambiguous configuration and let users keep their explicit theme.

Carry the requested mode through the existing authenticated create and resume
paths as a closed light/dark value. The sidecar validates it against the
resolved launch identity and qualification record before injecting a hint.
Keep the accepted mode with the live runtime. Each successful attachment
returns it in the existing replay-start control message, before the first
output frame, so the same mode is available after desktop restart. Apply it
only to the terminal handle for the socket that received it. A stale or
disposed handle cannot update a replacement. Missing, unsupported or
rejected mode data falls back to dark in automatic mode. The manual opt-in
remains available on the legacy path.

An older desktop sends no mode. A newer desktop confirms sidecar support
before requesting it. Remove runtime-scoped mode data when its runtime ends.
Historical replay keeps using its presentation settings.

## OSC-dependent harnesses

Leave automatic light mode disabled for OSC-dependent harnesses until the
reply path is qualified. Keep xterm's built-in replies on the legacy path.

For the separately reviewed OSC delivery, give one owner per managed runtime
the ability to answer fresh, exact OSC 10/11 queries. The proposed owner is the
sidecar's PTY runtime. It can see queries before the first WebSocket attaches.
Recognize only complete queries in the original live output stream, including
a sequence split across reads and either supported terminator. Enqueue a
bounded reply through the existing serialized PTY writer with runtime identity
and generation checks. Hold no session lock across a write. A stale, ended,
overloaded or failed runtime drops the reply. After an ambiguous write,
avoid a retry that could give the process a second reply. Each new query
from the live process gets its own reply opportunity, even when successive
queries are byte-identical.

For a managed runtime, suppress xterm's OSC 10/11 query replies at the parser
for all renderer input, including replay, recovery and historical data. Let
other OSC behavior continue through xterm. Gate the managed runtime on a
renderer and sidecar that both support the new ownership contract. A mixed or
unknown pair stays on the legacy path with automatic light mode disabled.
The fresh-stream owner must never parse a WebSocket replay or replay checkpoint
as a new request, and renderer suppression must be active before the first
output frame for a managed runtime.

Color-setting and color-reset OSC commands can change the values a query
should return. An OSC implementation plan must specify how the runtime
tracks those commands consistently with xterm, including after gaps, or how
it disables managed replies when the effective colors become unknown.
Readers must never receive a guessed palette from the sidecar. Bound parser
carry-over, queued reply bytes and reply rate. Preserve all original output
bytes, replay cursors and existing recovery behavior. Retain the current
human-input gate.

The owner accepted the narrow terminal-protocol reply exception to the
[MVP input boundary](../../../specs/orkworks-mvp.md#control-boundary).
[ADR 0128](../../adr/0128-live-pty-color-reply-ownership.md) records the
matching live PTY's authority, renderer suppression, and the conditions
for dropping a reply. Production qualification remains empty.

## Qualification and acceptance

For the launch-hint delivery, exercise the real child environment and
renderer attachment with a test-only qualified Shell. Cover both modes,
inherited values, rejected requests, stale sockets, resume, and both
mixed-version directions. Confirm that the production list is empty until
the first harness qualifies. The legacy OSC path stays in service during
this delivery, including the observed replay behavior.

For OSC delivery, use Shell first to exercise exact reply bytes under dark
and light. Emit the query before first attach and during an interactive
attachment. Check both terminators, chunk splits, process exit, stale runtime,
malformed queries, writer backpressure, old-client compatibility, and
close/reopen with retained and evicted output. One original query must
produce at most one reply. Replaying it must produce zero additional replies.

Before enabling a harness in either delivery:
- Record exact harness version, executable, OS, initial theme setting,
  launch or resume path, observed detection mechanism, and readable prompt,
  diff and code output. Vary the launch hint independently of the OSC replies
  to determine which input the harness actually uses. Verify one fixed-theme
  configuration as a negative control. Include Codex, Claude Code, OpenCode,
  Antigravity and Shell. Gemini CLI is retired and remains historical only.
  Other harnesses require their own positive evidence before eligibility.
- Verify dark fallback, existing manual opt-in, display across startup and
  reattach, and palette contrast. Do not infer truecolor readability from
  the configured default foreground. A passing Shell fixture establishes
  transport behavior. It does not qualify a coding harness.
- Update the harness integration contract with each qualified combination
  and the corresponding evidence before enabling it.

### First candidate for live qualification

Codex CLI 0.172.0 on macOS arm64 is the first candidate for an owner-run
trial. The installed Homebrew package manifest identifies version `0.172.0`
and target `aarch64-apple-darwin`. The arm64 executable at
`/opt/homebrew/Caskroom/codex/0.172.0/bin/codex` has SHA-256
`f30a99714dc984876864239ef60563949b1e21421a7c9180422f51fd39186bc6`.
The inventory host runs macOS `27.2.1` build `26B131`. Recheck the executable
path, binary hash, CLI-reported version and OS build in the trial environment.
The upstream source is commit `3d86e43b075adeba2193ec5c22ac92f55afd82e6`.
[Codex CLI 0.172.0 release](https://github.com/openai/codex/releases/tag/rust-v0.172.0)

In the pinned Unix TUI source, initialization enables raw mode before it
runs the startup probe. The probe groups OSC 10 and OSC 11 with other
terminal queries under a shared 250 ms budget, and its color result requires
both replies. The palette cache records the startup result, including a
missing pair. This identifies the behavior to measure in a live process.
[Startup order](https://github.com/openai/codex/blob/3d86e43b075adeba2193ec5c22ac92f55afd82e6/codex-rs/tui/src/tui.rs#L468-L530)
[Raw mode](https://github.com/openai/codex/blob/3d86e43b075adeba2193ec5c22ac92f55afd82e6/codex-rs/tui/src/tui.rs#L242-L260)
[Probe and parser](https://github.com/openai/codex/blob/3d86e43b075adeba2193ec5c22ac92f55afd82e6/codex-rs/tui/src/terminal_probe.rs)
[Palette cache](https://github.com/openai/codex/blob/3d86e43b075adeba2193ec5c22ac92f55afd82e6/codex-rs/tui/src/terminal_palette.rs#L162-L194)

Use the default Codex syntax theme for the signal comparison. In source, the
queried background selects the default syntax theme and the diff fills, and
contributes to the submitted prompt style. A valid `tui.theme` overrides
syntax highlighting. Use `catppuccin-mocha` as the fixed-theme control, and
judge the submitted prompt separately from syntax highlighting in that run.
[Syntax theme selection](https://github.com/openai/codex/blob/3d86e43b075adeba2193ec5c22ac92f55afd82e6/codex-rs/tui/src/render/highlight.rs#L151-L228)
[Diff fills](https://github.com/openai/codex/blob/3d86e43b075adeba2193ec5c22ac92f55afd82e6/codex-rs/tui/src/diff_render.rs#L1034-L1046)
[Submitted prompt style](https://github.com/openai/codex/blob/3d86e43b075adeba2193ec5c22ac92f55afd82e6/codex-rs/tui/src/style.rs#L94-L117)

Start with an operator-owned trial in a controlled Unix PTY. Use a disposable
Codex configuration, a scratch Git repository with one changed line, and a
synthetic transcript with a submitted prompt and a fenced code block. Seed
the transcript with a local fixture response and reuse the same content in
each run. Keep terminal dimensions, the OrkWorks terminal environment and
responses to other terminal queries constant. Confirm that the capture
distinguishes the displayed palette, the `COLORFGBG` value passed to the
process, and OSC reply bytes before running the comparison.

| Comparison | `COLORFGBG` | OSC 10/11 pair | Displayed palette |
| --- | --- | --- | --- |
| No-signal fallback | Unset | Withhold both | Phosphor Dark |
| Hint only | `0;15` and `15;0` | Withhold both | Keep Phosphor Dark for both runs |
| Replies only | Unset | Light and Dark pairs in separate runs | Match the reply pair |
| Conflicting signals | `15;0` with Light replies, then `0;15` with Dark replies | Return both | Match the reply pair |
| Partial light response | Unset | Return OSC 11 only | Phosphor Light |
| Fixed syntax theme | Unset | Light and Dark pairs in separate runs | Match the reply pair |

Compare the emitted colors of the same text spans to distinguish the signals.
For example, if the OSC pair determines the default syntax theme, the
conflicting runs should select the same syntax colors as their corresponding
replies-only runs, regardless of the launch hint. Check readability on the
actual rendered foreground and background of the composer, submitted prompt,
diff additions and removals, and fenced code. Also inspect the existing manual
Light opt-in with no color replies. Preserve any unreadable output as a failed
case even when the detected theme matches the source expectation.

Exercise each comparison on a fresh startup and with `codex resume` on the
synthetic conversation in a new CLI process. Record query and reply bytes,
termios flags at dispatch, elapsed time from the first query to each write,
and evidence that the process consumed the pair. Verify an ordinary
keystroke after the probe. Any uncertain input ownership, echoed reply,
unreadable surface, or silent fallback in a matching reply case leaves that
configuration unqualified.

If the controlled PTY trial passes, use a separately reviewed test-only
OrkWorks build to repeat the matching Light and Dark cases on startup and
resume. Verify the observed probe window against the driver timing and check
zero additional replies when the renderer reattaches to the same live PTY.
Record the OrkWorks source revision, exact launcher and arguments, palette,
and the corresponding captures. The existing production build leaves Codex
on the legacy path.

**Trial status:** The controlled CLI matrix was executed on 2026-12-02.
See the [measured results](#controlled-codex-trial-results). The trial did not
qualify Codex; the diff and embedded reattachment gates remain open. Production
qualification remains empty. Use the [Shell fixture evidence](../plans/2026-11-30-managed-terminal-color-replies.md#fixture-verification)
for the transport baseline and record the live results in the
[harness integration contract](../../agents/harness-integration-contracts.md#managed-terminal-color-replies)
before considering activation.

Run the [synthetic preflight](https://github.com/Rambolarsen/orkworks/blob/main/scripts/qualification/codex_terminal_color_preflight.py)
on a Unix host before preparing the separate CLI trial.

```sh
python3 -B scripts/qualification/codex_terminal_color_preflight.test.py
python3 -B scripts/qualification/codex_terminal_color_preflight.py > terminal-color-preflight.json
```

The preflight uses a Python child on a real PTY. The JSON records the child’s
observed environment and dimensions, the requested display palette and theme,
the captured query and reply bytes, the elapsed time from the child's probe
start, and the child’s received bytes and
post-probe keystroke. The `transcript` object contains the synthetic prompt,
assistant Markdown, and the before/after contents of `status.py` for the
scratch diff. Use those inputs to seed the separate CLI trial. The preflight
establishes independent signal inputs and exact PTY transfer. Codex startup,
native resume, and rendered readability still require live observations.

### Seed the synthetic conversation

Start the [local Responses fixture](https://github.com/Rambolarsen/orkworks/blob/main/scripts/qualification/codex_terminal_color_response.py)
in the separate trial environment. It binds an available IPv4 loopback port
and prints the provider URL, model and exact prompt as JSON. It serves the
preflight's fixed assistant Markdown as one SSE turn. The sender needs no
credentials. Use the release's bundled model catalog for the explicitly
configured model. The pinned Codex SSE decoder and its tests define the event
shapes used here.
[Pinned model catalog](https://github.com/openai/codex/blob/3d86e43b075adeba2193ec5c22ac92f55afd82e6/codex-rs/models-manager/models.json)
[Pinned SSE decoder](https://github.com/openai/codex/blob/3d86e43b075adeba2193ec5c22ac92f55afd82e6/codex-rs/codex-api/src/sse/responses.rs#L752-L854)

```sh
python3 -B scripts/qualification/codex_terminal_color_response.test.py
python3 -B scripts/qualification/codex_terminal_color_response.py
```

In the trial operator's disposable Codex configuration, replace the entire
example `base_url` with the printed URL. Run the CLI in an isolated environment
with external network access blocked and loopback available. Start with a fresh
configuration and environment free of provider credentials.

```toml
model = "gpt-5.5"
model_provider = "terminal-color-fixture"
check_for_update_on_startup = false
web_search = "disabled"

[analytics]
enabled = false

[model_providers.terminal-color-fixture]
name = "Terminal color fixture"
base_url = "http://127.0.0.1:PORT/v1"
wire_api = "responses"
requires_openai_auth = false
supports_websockets = false
```

For startup, submit the printed prompt in the scratch repository and verify
the exact Markdown reply. For native resume, preserve the synthetic session
ID after an orderly exit, then resume that ID in a fresh process. Use the
same one-line scratch diff and the same transcript text across comparisons.
The fixture's HTTP tests verify the message and event sequence. The pinned
CLI's request and native session behavior remain part of the live trial.


### Controlled Codex trial results

On 2026-12-02 the operator ran the fixtures from merged
[PR #2700](https://github.com/Rambolarsen/orkworks/pull/2700), revision
`f76252b6d29071d5548175be760be31f3eae109d`. The executable version, arm64
architecture, hash and macOS build matched the inventory above. All six PTY
unit tests, 11 synthetic comparisons and four Responses fixture tests passed.
The disposable homes contained no provider credentials. An isolated macOS
sandbox allowed IPv4 loopback and rejected a non-loopback connection. The
pinned CLI's default daemon startup failed when it could not invoke `ps`;
all measured runs therefore used `codex --no-daemon` and
`codex --no-daemon resume SESSION_ID` with the local fixture provider,
model `gpt-5.5`, a read-only tool sandbox and never-approve policy. The operator
kept the existing model at the first-run model announcement. Terminal size
was 24 rows by 100 columns, with the preflight environment and palettes.

All 11 comparisons completed startup and native resume (22 processes).
The saved native rollout contained the exact synthetic prompt and assistant
Markdown in each case; resumed output displayed the same transcript. Each
process emitted both color queries (`1b5d31303b3f1b5c` and
`1b5d31313b3f1b5c`) and accepted an ordinary `k` in the composer after the
probe. The operator sent only the selected reply slots, using the 25-byte
preflight ST-terminated reply for each. All 26 writes completed in raw/no-echo
mode, within 0.718 ms of the first query observed at the PTY master, with no
literal reply echo. This measures observation-to-write timing, not the
CLI's internal probe timestamp. Matching and conflicting signal colors
provide behavioral evidence of reply consumption, not an internal parser trace.

The installed xterm.js 6.0.0 buffer replay recovered the actual foreground
and background colors of the synthetic code cells. The following minimum
unadjusted RGB contrasts and syntax colors were identical for startup and
resume. The three foreground values are for `status`, `=`, and `"ready"`.

| Comparison | Display | Syntax foreground RGB | Minimum code contrast |
| --- | --- | --- | --- |
| Fallback | Dark | `#cdd6f4`, `#94e2d5`, `#a6e3a1` | 12.47:1 |
| Hint light only | Dark | Same dark syntax | 12.47:1 |
| Hint dark only | Dark | Same dark syntax | 12.47:1 |
| Light replies only | Light | `#4c4f69`, `#179299`, `#40a02b` | 3.14:1 |
| Dark replies only | Dark | Same dark syntax | 12.47:1 |
| Conflicting hint, light replies | Light | Same light syntax | 3.14:1 |
| Conflicting hint, dark replies | Dark | Same dark syntax | 12.47:1 |
| Partial light reply | Light | Same dark syntax | 1.36:1 |
| Fixed Mocha, light replies | Light | Same dark syntax | 1.36:1 |
| Fixed Mocha, dark replies | Dark | Same dark syntax | 12.47:1 |
| Manual light, no replies | Light | Same dark syntax | 1.36:1 |

The composer keystroke and submitted prompt text measured 11.74:1 on dark
and 14.86:1 on light. A separate native Electron replay of the captured bytes
confirmed the appearance of matching light and dark, fixed Mocha on light,
and manual light on startup and resume. Fixed and manual light controls
visibly washed out the fenced code. The matching light syntax is visibly
adapted, but its string and operator measure 3.14:1 and 3.52:1 respectively,
below a conservative 4.5:1 normal-text comparison. These measurements are
not a formal accessibility conformance test or a live embedded WebGL trial.

The results establish that the complete OSC pair, not the launch hint alone,
selects the default syntax theme for this tested configuration. An incomplete
pair falls back to dark syntax and a fixed theme overrides the adaptation.
All 22 `/diff` invocations reported `not inside a git repository`, despite the
scratch repository containing the intended single-line change. The exact
read-only Git probe run directly inside the same outer sandbox returned true;
a nested restrictive `sandbox-exec` invocation returned `Operation not
permitted`. The latter is evidence of an isolation limitation consistent with
the failure, not a traced diagnosis of the CLI's internal command. Diff
additions and removals therefore have no qualified readability evidence.

**Disposition:** Keep Codex unqualified. The controlled trial did not satisfy
readability and diff gates. The conditional test-only OrkWorks startup,
resume and reattachment trial was not run. No production qualification,
launcher behavior or coding-tool configuration was changed. Raw PTY captures,
query/reply timing, decoded cell spans, native synthetic rollouts and Electron
screenshots were retained in the operator's disposable trial directory.


### Light renderer contrast floor (#2733)

A renderer-only follow-up to the negative trial uses xterm's built-in
`minimumContrastRatio: 4.5` for an effective light terminal and `1` for dark.
It intentionally adjusts displayed foreground colors (including explicit RGB
and ANSI from fixed coding-tool syntax themes). Original output bytes and
coding-tool configuration, palette values, OSC reports, launch hints and
qualification records remain unchanged. This is not a new setting or an
automatic light-mode activation. Manual light opt-in and historical replay
use their resolved presentation; managed attachments use their bound mode
before first output, keeping the floor with the runtime's terminal handle.

The follow-up standalone Electron spike replayed the captured startup/resume
transcripts with xterm.js 6.0.0 and WebGL add-on 0.19.0. The minimum contrasts
for the sampled code cells were:

| Comparison | DOM computed, default → floor | WebGL sampled, default → floor |
| --- | --- | --- |
| Matching light replies | 3.14 → 4.59 | 3.08 → 4.53 |
| Fixed Mocha on light | 1.36 → 4.69 | 1.36 → 4.68 |
| Manual light, no replies | 1.36 → 4.69 | 1.36 → 4.68 |
| Matching dark replies | 12.47 → 12.47 | 12.60 → 12.60 |

The app-level regression reuses the real terminal components with a synthetic
transport: `app-review-replay` tests the current historical presentation with
explicit RGB/ANSI and diff fills; `terminal-launch-color` checks the floor
before first output, frozen managed mode, bound dark mode and stale handles.
The same live scenario samples rendered prompt, code, and synthetic diff
colors without altering the terminal-buffer RGB. Run it with the native WebGL
addon instead of the default DOM test renderer on a GPU-capable host:

```sh
ORKWORKS_SHELL_WEBGL=1 pnpm --dir apps/desktop exec node --experimental-strip-types --test --test-name-pattern='fixed shell: terminal-launch-color$' tests/applicationShell.test.mjs
```

WebGL ratios are based on sampled non-background glyph pixels, not formal
accessibility conformance. Dim styles, non-text graphics and every emitted
color combination are not proven. The renderer change does not resolve the
pinned CLI's isolated `/diff` failure or qualify the live embedded runtime.
Automatic light switching remains disabled for Codex until the remaining
controlled live trial and conditional reattachment gates pass.
