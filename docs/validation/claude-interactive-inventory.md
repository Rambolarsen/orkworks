---
type: Validation Evidence
title: Claude interactive inventory comparison
description: Compare Claude foreground status with Peon while rejecting unbound or ambiguous interactive sessions.
tags: [claude, sessions, peon, qualification]
status: stable
---

# Claude interactive inventory comparison

**Limited to comparison.** [#3758](https://github.com/Rambolarsen/orkworks/issues/3758)
exercises the first Claude adapter in the [rollout plan](../superpowers/plans/2026-12-20-harness-attention.md).
Eligible Apple silicon launches compare foreground status after completion. The decoder also checks
[authenticated clear events](../agents/harness-integration-contracts.md#claude-clear-comparison)
in eligible source builds.
The macOS command fixture runs a temporary script with synthetic rows.
It does not launch Claude, change a binding, publish attention or trigger
cleanup.

## Installed evidence on 2026-12-20

On macOS with the Claude Code 2.1.352 Homebrew installation, a read-only
inventory probe used the documented [agents JSON interface](https://code.claude.com/docs/en/agent-view#list-sessions-as-json).
The sandbox returned an empty array. With process visibility, the probe found
an interactive Claude child of the sidecar. Its foreground status was idle
while Peon's latest state was working. The inventory UUID differed from the
session's saved resume UUID. The decoder returned a mismatch. This is an
unattributed discrepancy, not proof of an incorrect Peon decision or a
license to replace the saved identity. Process ancestry was a diagnostic
cross-check only. No transcript, inventory or private identifiers are
included in these fixtures.

The [saved SDK fixture](claude-saved-review-evidence.md) exercises history
reads. It does not qualify attachment to a running terminal. This command
provides a snapshot, with no request IDs, turn sequence or complete list of
delegated jobs in the observed interactive row. A missing row after a
disconnect establishes neither exit nor readiness.

## Parent and delegated work

The [Claude hook reference](https://code.claude.com/docs/en/hooks#stop-input)
describes a parent-scoped `background_tasks` snapshot on Stop and
[SubagentStop](https://code.claude.com/docs/en/hooks#subagentstop).
The fixtures track started agent IDs separately from snapshot task IDs.
A fresh snapshot replaces the previous task list. No completion decrements
a count. A scheduled wakeup alone does not establish active work.

Run this offline example from the repository root:

```sh
cargo run --quiet --manifest-path crates/orkworksd/Cargo.toml --example claude_jobs < crates/orkworksd/examples/claude_jobs/overlap.jsonl
```

| Frame | Later foreground evidence | Candidate |
| --- | --- | --- |
| First agent starts | Idle | Working |
| Second agent starts | Prompt pending | Needs You |
| First agent stops | Prompt resolved, foreground idle | Working |
| Second agent stops with a shell running | Idle | Working |
| Parent Stop with an empty registry | Missing | Unknown |
| Parent Stop with an empty registry | Parent resumed | Working |
| Parent Stop with an empty registry | Fresh readiness | Idle |

The example reads synthetic JSON lines only. Its fixed UUID, contiguous
sequence starting at one and subsequent foreground samples are fixture
inputs. Claude hook arrival order does not supply this guarantee.
Keep real payloads out of fixtures. The decoder ignores messages, commands,
descriptions and transcript paths. The example has no connection to the
running app. Restart it for a new launch or reset.

A stop callback can be blocked by another hook. A false `stop_hook_active`
flag alone cannot prove completion. The fixture withholds Idle after a
child stop until it sees a parent Stop with an empty registry and a fresh
independent ready sample. Missing task lists, unsupported tasks, ambiguous
IDs and gaps cannot establish readiness. A lost sequence requires a new
stream. These rules compare candidates only. Before activation, qualify
event ordering, interruption, bypassed hooks, background agent lifetimes,
and final parent readiness on both fresh and resumed sessions.

## Authenticated reporter check on 2026-12-21

On macOS the Rust test `claude_jobs_reporter_compares_real_http_with_disposable_data`
executes the bundled Python reporter and routes its request over loopback
to the report handler. Two synthetic child starts, one completion, a
rejected nested Stop, a second completion with a shell still active and an
empty root snapshot exercise the shared membership tracker. The test checks
that fixture content stays out of the request and that the reporter emits
no output. The separate authentication test checks the session credential,
generation, prior binding, reset fence and unchanged session metadata.

This verifies the reporter and receiver with disposable data. It does not
establish Claude delivery, completeness, final readiness or ordering.
[The live comparison](../agents/harness-integration-contracts.md#claude-delegated-work-comparison)
never uses arrival order to publish Idle.

## Matched foreground check on 2026-12-21

One sidecar-owned Claude Code 2.1.352 process matched the hook-bound UUID.
Its local record stayed idle over a 72-second observation while Peon
reported Working. Both status timestamps were about 19 hours old. The
record did not give a count of delegated jobs. No live transition was
established. Four read-only sandboxed listings exceeded the 500 ms budget.
Three separate diagnostic runs with a longer deadline took 2.67–2.69 s.
With an isolated synthetic record the signed CLI preserved idle, busy
and two waiting variants in 55–63 ms. An old synthetic timestamp alone
did not reproduce the delay. Do not extend the synchronous hook deadline
or treat this disagreement as proof of readiness.

## Isolated completion on 2026-12-28

On macOS Claude Code 2.1.352 with no unrelated jobs visible, a parent ran
Stop hooks while waiting for one child. The sidecar reported active three
times and inactive twice. After the answer, the bound local record showed
idle while OrkWorks showed Working from Peon. The earlier run with a
background shell had remained active. These observations establish a
disagreement and the need for a separate foreground sample. They do not
identify the type or ordering of each callback or exercise the new observer.

## Resumed comparison on 2026-12-29

On Apple silicon with Claude Code 2.1.352 and one live Claude session,
the development console reported Jobs inactive followed by Idle after
an ordinary turn. In a separate test the parent waited for one background
agent. The console reported Jobs active three times, then Jobs inactive
and Idle. The bound native status went from idle to busy and back to idle.
Peon reported Working again 27 seconds after native idle. The stored
attention still read Working after 60 seconds.

This run exercised the comparison observer with the verified inventory
image available. It does not establish whether preparation needed a retry.
The labels do not identify individual callbacks. The test began with the
badge already showing Working, so it cannot verify a visible transition
from Idle to Working. See [the remaining checks](#before-activation).

## Resumed interruptions on 2026-12-30

On Apple silicon with Claude Code 2.1.352, the resumed parent reported
one background result while still waiting for the second. The console
showed Jobs active five times, Jobs inactive twice and Idle. The bound
row was busy for 16 seconds. Peon reported Working again 17 seconds
after native idle.

An ordinary answer finished before Escape. The console showed Jobs
inactive and Idle. An immediate interruption restored the draft and
the row returned to idle within the same second. After resubmission,
Escape interrupted a visible answer and the row returned to idle after
11 seconds. Neither interruption produced a distinct additional comparison
label. This does not establish whether Claude sent a completion hook.

This build predates the ambiguous-start guard and the independent Escape
check. Repeat both interruptions on a fresh build and compare the bound
row with the console. Without a qualifying parent Stop, expect Unknown
for an idle row with no prompt or outstanding work. A new turn or job
report can supersede the sample.

## Fresh launch with the Escape observer on 2026-12-30

On Apple silicon at commit `8bb007b8`, Claude Code 2.1.352 completed a
short reply. The observer reported Jobs inactive followed by Idle.
Immediate Escape restored the draft and produced Unknown. Two later
interruptions stopped visible answers and returned the native row to
idle without an observed comparison label. An idle Escape control also
produced no label.

Two overlapping background agents finished in about 2 and 29 seconds.
The parent reported the first result while waiting for the other. The
observer reported Working during the wait and Idle about 4.7 seconds after
the row returned to idle. The visible badge still showed Working at the
next check.

The terminal history contained consecutive 64 KiB partial redraw records.
Replaying the five records preceding each interruption record exceeded
the aggregate metadata limit in both cases. The separate bounded Escape
check allowed both samples while keeping metadata suppressed. This replay
checks classification only. The next check covered live delivery.

## Escape and blocked stops on 2026-12-30

On Apple silicon at `35515c74`, two measured interruptions during large
redraws produced Unknown about 3.4 seconds after Claude Code 2.1.352
returned to idle. A normal reply produced Jobs inactive then Idle.
Escape at an idle prompt produced Unknown.

In a separate disposable session on that build, a test hook blocked one
parent Stop after six seconds. The comparison reported Working while the
hook waited. With an immediate block, only Jobs inactive appeared. Both
automatic continuations finished with an empty registry and
`stop_hook_active: true`. Claude returned to idle each time. Neither
finish produced another comparison. A normal user turn between the runs
produced Idle.

The reporter then skipped both continuing callbacks. Repeat both cases
with the updated reporter. Expect Unknown for an independent idle sample
after a continuing parent Stop, Working for busy evidence and no result
for a superseded read. Check a subsequent ordinary completion separately.

## Parent Stop ordering on 2026-12-30

On `54361f22` with Claude Code 2.1.352 on Apple silicon, a disposable
session repeated the six-second and immediate blocks. Both runs showed
Jobs inactive, Working, then Jobs inactive and Unknown after Claude
returned to idle. A subsequent ordinary turn produced Idle.

A separate disposable reporter trial produced identical empty parent
reports from different turns. A synthetic replay on that build exercised
20 delivery patterns against five foreground and prompt conditions using
the live registry and comparison code. With an idle foreground, no active
footer and no tracked child, an empty Stop after busy or unknown tasks
could produce false Idle. Replaying an earlier empty Stop after busy
tasks did the same. Busy foreground, a pending prompt, an active footer
or missing foreground evidence prevented that result. Losing a tracked
child's finish kept the comparison Working.

The regression tests now require Unknown for disputed empty stops with
an idle foreground. A legitimate same-turn finish can also remain Unknown.
Fresh committed input plus a bound submission allows another comparison
to establish Idle. This boundary cannot prove the order of reports across
submissions or recover work that left no evidence. Repeat the live trial
with this guard before considering publication.

## Prompt identity replay on 2026-12-30

On `e3de9383` a disposable comparison trial ran 32 synthetic scenarios
against five foreground conditions. An empty parent Stop after busy or
unknown tasks yielded Unknown with idle foreground, as did a repeated
empty report after busy tasks. A genuine finish in that turn also yielded
Unknown. After a fresh submission, a delayed empty Stop from the previous
prompt still yielded Idle. Two synthetic prompt UUIDs produced identical
outgoing reports for each of UserPromptSubmit, Stop, SubagentStart and
SubagentStop.

An offline model then checked 20 directed cases and 360 distinct delivery
orders after binding a second prompt. Only its matching empty Stop could
support Idle. The model used symbolic IDs, without hook transport or live
inventory. Two inputs before a delayed submission exposed ambiguity.
Requiring a single input increment can also withhold a legitimate finish
after a permission answer.

Verify the [prompt digest contract](../agents/harness-integration-contracts.md)
with fresh and resumed Claude sessions before publication. Check that the
installed version supplies the same prompt UUID through delegated work.
A never-seen delayed submission can still be mistaken for a newer input.
The UUID alone cannot order stops within the same prompt.

## Automatic submission after delegated work

On Apple silicon, Claude Code 2.1.352 ran one disposable interactive session
with four typed prompts, one background child and an Escape. The reporters
from `97a1b9f1` sent their events to an isolated loopback receiver. The
parent Stop and matched SubagentStop both reported busy tasks. About 80 ms
later Claude sent UserPromptSubmit with a new digest and no typed input.
Its empty Stop used the new digest and the matching inventory row returned
to idle. Escape on another turn returned to idle without a Stop. The driver
needed forced cleanup during shutdown.

An offline Rust replay used stand-in digests, input counts derived from
typed turns, an idle foreground sample and no footer or pending prompt.
The original comparison stayed Working after the automatic prompt ended.
Adding a synthetic input increment changed the result to Idle. The regression
test now requires Idle after the new matching empty Stop at unchanged input.
This exercises the registry and comparison. Live scheduling, installed
reporters, resumed sessions and the visible badge remain unverified.

## Fresh and exact-resume replay on 2026-12-31

One disposable Apple silicon Claude session ran a short reply and one
background child, then repeated those turns on exact resume. The first
PTY stalled at shutdown and required forced cleanup before resume.
The resumed process exited normally. Both inventory rows disappeared.

All eight reports per launch matched the expected session and generation.
The busy parent Stop yielded Working. Automatic submission followed child
completion by about 150 ms fresh and 100 ms resumed. It invalidated the
pending child read. Only the final empty Stop and idle sample yielded Idle.
Offline replay agreed with both live streams.

The trial fed isolated loopback reports and PID-matched inventory readings
to a test adapter around the Rust comparison at `66e76f70`. It used stand-in
digest IDs, typed-turn input counts and a 750 ms sample delay. It did not
exercise production scheduling, persistence or the development desktop.
These results do not qualify a packaged release.

## Reproduce offline

From the repository root with the [Rust test prerequisites](https://github.com/Rambolarsen/orkworks/blob/main/crates/orkworksd/AGENTS.md)
installed, run these filters. The clear fixture needs permission to read the
OS start time of a child it launches.

```sh
cargo test --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd runtime::claude_inventory::
cargo test --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd runtime::claude_comparison::
cargo test --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd runtime::claude_jobs::
cargo test --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd runtime::claude_clear::
```

| Synthetic input | Expected observation |
| --- | --- |
| Busy, idle, permission prompt or explicit input request | Working, Idle, or Needs You candidate for a unique matching interactive process and native UUID |
| Idle foreground with a known background shell | Working until completion and fresh readiness |
| Unresolved prompt during work | Needs You. A snapshot cannot resolve a prompt |
| Missing, ambiguous, mismatched or malformed inventory, unsupported wait or input above 256 KiB | Unavailable. No fallback by name or directory |
| Replaced runtime, changed binding, reset reservation, changed input, output revision or attention write | Discard the pending observation |
| Peon absent, agreeing or disagreeing | Same candidate. Only the comparison result varies |

## Inventory and the owned process

On macOS, the inventory test starts a disposable child and sends synthetic
clear events through the prompt registry. A temporary executable stands in
for [Claude’s JSON listing command](https://code.claude.com/docs/en/agent-view#list-sessions-as-json).
It runs from a disposable home with a cleared environment, fixed arguments,
network and file writes denied, a 500 ms execution budget and a 256 KiB
output limit. A failed command, warning on stderr or invalid result gives
no match. The budget is a fixture parameter. It does not establish that
the installed CLI can meet the hook deadline.

The fixture compares the original binding with the unique interactive row
for the owned PID. It samples the process on both sides of each command.
The replacement must have a different canonical, nonzero UUID, the same
inventory start time and the same live launch and epoch. Other spellings
of a matching UUID make the result ambiguous. A revoked launch cannot
supply a positive match. The comparison leaves the original binding intact.

This test does not read a real account, verify a CLI executable or prove
when a real inventory changes relative to SessionEnd. A newer row already
visible at the end cannot establish the old binding. A failed comparison leaves the existing identity and attention rules intact.

## Signed executable check on 2026-12-21

On Apple silicon with Homebrew 2.1.352, a fresh private copy took about
2.3 seconds to launch. Repeat listings took about 53 ms. A 500 ms cold
probe timed out. Preparing the verified copy with a sandboxed version
check in an empty home let the listing find a synthetic session within
500 ms. Recheck with fresh signed evidence and the qualified installation:

```sh
cargo test --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd claude_sandbox_inventory_smoke -- --ignored
```

This exercises the signed command against disposable data. It does not
establish that a live Claude session still lists the old ID during the end
hook. An untyped start admitted for comparison stays rejected even if a
typed reset begins during the read.

## Before activation

Qualify fresh and resumed identity separately using a disposable profile.
Correlate the launch, accepted hook identity, owned PID and process start
time across restart and reset. The current parser checks for a positive
start timestamp but does not establish ownership from it. Measure visibility
and timing under supported launch permissions. Bound transport time and
output before parsing, serialize sampling and reject samples from a previous
turn. Exercise missed prompts, blocked Stop, interrupts, overlapping jobs,
parent resumption and fast answers against installed versions. Until then,
foreground idle is only a candidate. The [existing hook contract](../agents/harness-integration-contracts.md)
and current Peon behavior remain in force.

## Claude clear identity qualification

[ADR 0154](../adr/0154-claude-clear.md) covers a clear after exact resume.
In the observed session Claude launched with the saved ID. A later clear
created a new conversation. This explains the mismatch but cannot establish
the input bytes or hook delivery. Do not adopt that replacement retroactively.

Run the offline checks with the same prerequisites as above.

```sh
cargo test --locked --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd runtime::claude_clear::
```

The offline experiment assumes authenticated delivery and exclusive ownership
outside typed resets. It checks synthetic [Claude hook payloads](https://code.claude.com/docs/en/hooks#sessionend)
for SessionEnd with reason clear and SessionStart with source clear. The
test injects process identity and time. It cannot establish installed event
ordering, root ownership or authenticity.

### Installed clear pairs on macOS

On 2026-12-20, the owner authorized an isolated interactive probe for
[#3766](https://github.com/Rambolarsen/orkworks/issues/3766). Claude Code
2.1.352 ran in a disposable PTY with a temporary home, project and config,
a synthetic invalid key and network access denied. Only local slash commands
and exit keys were sent. Temporary synchronous user hooks recorded event
order and identity equality. No model prompt, real account, production
reporter or running OrkWorks session participated.

The letters below stand for distinct native IDs within one run. Each clear
row lists the ID on SessionEnd with reason clear, followed by the ID on
SessionStart with source clear. The final column reports the single
interactive inventory row for the direct child after the hooks ran.

| Launch | Input | Hook IDs in receipt order | Inventory ID |
| --- | --- | --- | --- |
| Fresh | Start | startup A | A |
| Fresh | Full `/clear` and Enter after a local rename | A → B | B |
| Fresh | `/clea` and Enter | B → C | C |
| Exact resume | Relaunch with `--resume` for A | resume A | A |
| Exact resume | `/clea` and Enter | A → D | D |
| Exact resume | Full `/clear` and Enter | D → E | E |

Both roots exited with SessionEnd reason prompt_input_exit on their final ID.
No recorded clear event included agent_id or agent_type. The recorder saw
no UserPromptSubmit, UserPromptExpansion or Stop events during these clears.
The abbreviated input reproduces a native clear without the complete typed
command. It cannot establish what the user typed in the earlier incident.

For each launch, the parent kept the child unreaped and sampled its PID and
OS start time with `ps` before and after the clears. Both remained stable.
The [agents JSON inventory](https://code.claude.com/docs/en/agent-view#list-sessions-as-json)
also retained its startedAt value within each process. Each of six samples
had one matching row and a unique session ID. All reported idle. The samples
took 50–69 ms each in this run. This range does not set a timeout or prove
turn readiness. An initial attempt to run ps inside the test sandbox was
denied. The successful run measured the child from its parent while keeping
Claude and the inventory command isolated.

An empty conversation initially failed exact resume. After a local
`/rename` before the first clear, the old A conversation resumed successfully
even after two clears. **Resumability cannot certify the current identity.**
Do not use successful resume as a recovery probe. There was no authenticated
sidecar transport, concurrent writer, nested agent, delivery failure or
overlapping clear in this trial. The result qualifies the observed event
sequence only for this build and setup.

### Current reporter boundary

On 2026-12-20, a read-only inventory of the observed workspace showed a
managed SessionStart registration and no SessionEnd registration. This
was the previous behavior of the [Claude installer](https://github.com/Rambolarsen/orkworks/blob/main/crates/orkworksd/src/harness/integrations/claude.rs).
The source now offers a synchronous clear-only end hook on explicit
installation or reconciliation. See the [comparison contract](../agents/harness-integration-contracts.md#claude-clear-comparison).
The observed workspace was left unchanged.

A synthetic SessionStart invocation with a fake HTTP transport reproduced
the POSIX reporter forwarding a clear claim for a mismatched event name.
The POSIX and PowerShell regression cases now require the
[reporter checks](../agents/harness-integration-contracts.md) before
forwarding replacement fields. They exercise the reporters without
launching Claude or changing the installed integration.

### Owned child and repeated clears

The offline clear fixture starts a copy of the Rust test binary with a pipe
and an isolated environment. It holds the same child handle through two
synthetic clears. Each OS lookup targets the child PID and checks the handle
for exit before and after reading the start time. The inventory timestamp
must remain unchanged across each clear. Its clock is independent of the OS
start time. Neither timestamp alone proves ownership.

The fixture reopens temporary metadata after each retirement and verified
replacement. It also checks that a changed inventory timestamp or child exit
before verification leaves exact resume unavailable. The inventory rows and
hook payloads are synthetic. This exercises the standard process child
through the portable PTY child interface. It does not exercise a real PTY
or Claude.

### Live child comparison on macOS

The [clear comparison](../agents/harness-integration-contracts.md#claude-clear-comparison)
samples the OS process record for the direct child while the existing waiter
owns the process handle. Only the waiter collects exit status. The macOS
fixture runs a disposable shell in a PTY with synthetic clear observations
and verifies that the waiter delivers exit code 37 and that a sample held
across delivery cannot count as a match. Run it with process visibility.

```sh
cargo test --manifest-path crates/orkworksd/Cargo.toml --bin orkworksd claude_root_comparison_tracks_waiter_without_reaping
```

This fixture covers the waiter and comparison logic. It does not exercise
Claude hook delivery, correlate an inventory row, or establish that a
wrapper is the interactive Claude process. Other platforms still lack live
process comparison.

### Recovery experiment

With a verified live binding, persist unavailable resume state and disable
latest fallback **before** admitting native clears. If preparation fails,
the experiment cannot accept a clear. The end must match the prepared ID,
generation and epoch. A failed retirement can leave the original ID on disk.
Both the chooser and launch validator must reject it after orphan recovery.
A verified replacement can restore exact resume.

The Rust test starts a disposable copy of its own test binary and exits
during retirement before file sync and, on Unix, after replacement before
directory sync. The parent reopens the record, applies orphan recovery and
checks automatic and explicit resume. These are process exits on a live
filesystem. They do not simulate power loss.

The record immediately after preparation can be identical in two histories.
One process exits before any clear. Another clears and exits before the
retirement write publishes. Reading that record alone cannot safely recover
the first case while rejecting the second. Claude documents that
[SessionEnd cannot block termination](https://code.claude.com/docs/en/hooks#sessionend).
A missing end receipt cannot establish that no clear occurred. Keep ordinary
resume unchanged while evaluating independent evidence for these cases.

**Automatic replacement remains blocked.** The experiment can disable resume after a
crash even when no clear occurred. Before rollout, decide how to preserve
ordinary resume, fence other metadata writers and cover repeated clears.
Qualify typed reservation exclusion, prompt tuple clearing, managed hook
authentication and ordering. Exercise nested agents, overlapping clears and delayed
or missing events through the managed integration. Verify root ownership
and lifetime in the sidecar on each supported platform. The disposable
probe did not change installed OrkWorks hooks or live sessions.
