---
type: Validation Record
title: Antigravity native terminal status qualification
description: Native terminal traces and source-build desktop startup attention evidence with explicit coverage and cleanup limits.
tags: [orkworks, antigravity, attention, validation]
status: draft
---

# Antigravity native terminal status qualification

Supports [the approved design](../superpowers/specs/2026-11-24-antigravity-native-attention-design.md)
and [#1996](https://github.com/Rambolarsen/orkworks/issues/1996).
For separate headless resume identity captures and the interrupted interactive
resume probe, see [resume identity evidence](antigravity-resume-identity.md).
Those trials do not qualify resumed native attention.

The owner accepted the limited 1.5.16 and 1.5.17 macOS arm64 profiles below for
source activation on 2026-11-26. The untested cases remain unqualified.

## Owner-authorized first run, 2026-11-24

The owner authorized exactly one disposable interactive Antigravity probe,
capped at 180 seconds and three fixture prompts. The installed native binary
reported version 1.5.15 on macOS arm64. A temporary PTY relay retained no raw
native output. It requested native OSC emission and brief status messages;
it forwarded no OrkWorks reporting capabilities or inherited model/proxy
credentials. Native saved login and global configuration still applied.

The initial command wrapper refused before launching a native process because
stdout was not a TTY. A dummy-only check established that behavior, then a
PTY relay passed an offline TTY/output-omission check before the native start.
Exactly one actual native start followed. The owner-authorized run ended after
about 37 seconds rather than consuming its full time budget.

Retained [derived status data](antigravity-native-status-2026-11-24.json):

| Elapsed seconds | State | App | Kind |
| --- | --- | --- | --- |
| 0.209 | blocked | antigravity | auth |
| 1.442 | blocked | antigravity | permission |
| 36.125 | idle | antigravity | absent |

All three frames had no nonempty child-record ID. The blocked frames carried
message fields, whose values were neither decoded nor retained. Root native
process exit was confirmed. Raw PTY bytes, native IDs, account information,
message/title bodies and user answers were not retained.

The first question fixture was sent while a startup wait was outstanding.
The relay never observed its fixed Alpha/Beta marker in native output. No
question lifecycle or ordinary command approval was established. Escape was
sent without an approval, and the native process returned idle and exited.
The exact startup dialog type beyond its native kind remains unverified;
this record must not identify it as a workspace-trust prompt or a successful
tool-permission test. Native model-call usage was not measured.

## First-run disposition

This establishes emitted `app=antigravity`, root blocked auth/permission and
idle-after-cancellation shape for one artifact. It does not establish question,
working/done, approved/denied command, negative automatic execution, child
aggregation, terminal negotiation, Windows or version-wide behavior.
The original three-minute/one-start allowance is consumed; unused time does
not authorize another start. A separately authorized second start is recorded
below; this first-run record alone granted no further execution.

The capture has since been extended to retain payload byte counts and safe
field names, so a later authorized run can set the parser bound/allowlist from
evidence. Do not retroactively add those missing measurements to this trace.

## Separately authorized second run

The owner approved one further 180-second probe from the existing checkout,
again limited to three fixture prompts and no persistent permission grants or
hook changes. It used the same native 1.5.15 artifact. The native process exited
with cleanup confirmation at the deadline. All thirteen derived frames and
safe field names/byte counts are retained in the
[second derived trace](antigravity-native-status-second-2026-11-24.json).

Startup moved from blocked/auth to idle. After the first fixture was submitted,
the native sequence was working (41.069s), blocked/question (45.836s), working
after selecting the default fixture answer (65.647s), then done (68.932s).
The second fixture requested a harmless printf command and produced working
(88.068s) then done (96.118s), with no blocked frame. Its actual tool result was
not retained, so this is a no-blocked native-turn observation rather than
independent proof of command execution. The third fixture requested an explicit
permission for that same harmless command; it also returned done without a
manual permission dialog. No approval or persistent grant was sent.

The final fixture was adjusted within the approved three-prompt scope to request
permission instead of a second question. Accordingly, question cancellation and
manual tool-permission denial remain unqualified. Model-call accounting was
not measured; exactly three fixture prompts were submitted. Terminal output
was not retained. The relay's marker-presence observation includes echoed input
and must not by itself be cited as proof of a native dialog or tool execution.

All observed frames used app/state, with kind/msg on blocked states and msg on
done; no id/title field was observed. Payloads were 31–73 bytes. The source
consumer can retain Codex's 256-byte bound, accept native msg only to discard
it, and reject all child/id and unobserved fields. Forced emission is proven
for this artifact; terminal negotiation, ordinary permission denial, errors,
clear/unknown, children, other versions/platforms and all-client behavior remain
limits. No full qualification row is enabled by this partial record.


## Separately authorized 1.5.16 trials, 2026-11-26

The owner authorized one 180-second native session with at most three prompts.
That attempt exited in under a second, before any prompt was sent or any OSC
status was retained. Its root process exit was confirmed. The collector did not
retain the child exit code or error classification at that point; the cause is
unknown. Preserve this [failed-start record](antigravity-native-startup-failure-2026-11-26.json)
as an unqualified attempt. Later version/help checks succeeded; they do not
prove why interactive startup failed. A dummy-only collector regression then
verified exit-code retention, fixed error labels and private error-text omission.

The owner separately approved one retry with the same 180-second/three-prompt
limits. The bounded preflight reported CLI **1.5.16** on macOS arm64 and pinned
the executable bytes before launch. The retained hash matches the earlier
record's hash; the reported version is a separate observation and must not be
used to claim a different binary hash. The probe used `--mode default` plus
`--settings '{"toolPermission":"strict"}'` for this session only. This stricter
trial does not replace existing allow/ask/deny lists or establish behavior under
unmodified default permission policy. The installed CLI help identifies
`--settings` as session-only; the [official settings reference](https://antigravity.google/docs/settings?tab=cli)
and [settings schema](https://antigravity.google/schemas/v1/settings.json)
document strict tool confirmation. The capture edited no global settings or
installed hooks and forwarded no OrkWorks reporting capability or inherited
model/proxy credentials. Normal native login/configuration still applied.

The retry was agent-operated through the redacting PTY relay. Three fixture
prompts were submitted. No command execution or persistent permission was
approved. Raw terminal output, message/title bodies, prompt/answer text and
native IDs were not retained. Native model-call accounting was not measured.
The fourteen frames are retained in the [1.5.16 derived trace](antigravity-native-status-2026-11-26.json).

| Case | Retained native sequence | Operator action and limit |
| --- | --- | --- |
| Structured question answered | Working 26.440s → blocked/question 30.958s → Working 48.881s → done 51.831s | Submitted the default answer after the wait. This is not a retained human-visible dialog confirmation. |
| Command permission canceled | Working 68.814s → blocked/permission 73.181s → Idle 121.028s | Sent Escape without approval. The relay also detected fixed native permission-prompt text. This proves cancellation of a pending permission, not selection of a literal Deny button or a tool-denial response. |
| Structured question canceled | Working 135.025s → blocked/question 138.807s → Working 155.584s → done 158.299s | Sent Escape after the question wait. [The CLI interaction reference](https://antigravity.google/docs/cli/prompting) documents Escape as its cancellation control. No answer was submitted for this question. |

Every frame had `app=antigravity`, no child ID or title, and a payload of at most
73 bytes. The known app/state/kind/msg shape remains within the source parser's
256-byte bound. Message bodies were discarded without decoding. This qualifies
the retained field shape and cancellation transitions for this trial; it does
not qualify child aggregation, unknown/error states, terminal negotiation,
Windows or other versions. Permission cancellation returned Idle, while question
cancellation returned Working then done; the consumer must follow native state,
rather than infer the outcome from a keypress or silence.

At the deadline, the collector reported a denied process-group cleanup signal,
then confirmed the root child's exit with code 0 and the relay's exit. This is
root-exit evidence, not proof that every possible descendant exited. No process
was targeted by a reconstructed PID or name after reaping.

Literal Deny-button behavior, an independently verified automatically executed
command on 1.5.16, and human-visible dialog confirmation remain unqualified.
The strict trial cannot establish the automatic-command negative case. No source
profile is enabled by this evidence update. Enabling the exact 1.5.16 profile
with these documented limits requires explicit owner acceptance; otherwise the
original qualification gate remains in force. Both allowances are consumed;
no further native session is authorized by unused time or this record.


## Owner-accepted limited source activation, 2026-11-26

After the evidence was merged in [PR #2062](https://github.com/Rambolarsen/orkworks/pull/2062),
the owner directed continued work in direct response to the request to enable
native Needs You for macOS arm64 **1.5.16** with these documented limits. This
accepts narrowed empirical coverage for that exact source profile; it does not
claim the original full qualification gate passed. Literal Deny-button behavior,
automatic-command behavior on 1.5.16, human-visible dialog confirmation and
possible-descendant cleanup remain unverified as described above.

Source activation admits only built-in launches/exact resumes on macOS arm64
whose canonical executable returns the exact successful bounded version probe
`1.5.16`. Versions 1.5.15, 1.5.17 and prereleases, other platforms and custom
commands remain unqualified. The runtime forces OSC emission and brief status
messages for new qualified runtimes, without the experimental strict-permission
setting or any persistent configuration change. Existing sessions are not
mutated. This describes current source rather than a published installer or
an independent installed end-to-end OrkWorks UI test.


## Explicit rejection and automatic-command follow-up, 2026-11-26

The owner directed this follow-up after [activation PR #2068](https://github.com/Rambolarsen/orkworks/pull/2068).
It changes retained evidence, not source eligibility or permission ownership.
The installed executable had advanced to 1.5.17, which remains outside the
source profile. The official [1.5.16 macOS arm64 release](https://github.com/google-antigravity/antigravity-cli/releases/tag/1.5.16)
was downloaded into a disposable directory. Its archive matched the release
asset digest; its executable matched the earlier retained hash and reported
1.5.16. Both hashes are in the [derived follow-up record](antigravity-native-denial-automatic-2026-11-26.json).
The installed CLI was not downgraded or replaced.

Four interactive native starts occurred, each capped at 180 seconds and one prompt. The
first exited with code 1 before any prompt or status; its error text was not
retained and its cause remains unknown. The second reached a startup permission
wait, which was canceled without approval. That test copy changed bytes during
startup, so none of its frames qualify 1.5.16. A subsequent hash preflight
refused before another native start. The test artifact was then restored,
placed in its own read-only directory and launched with the process-only
`AGY_CLI_DISABLE_AUTO_UPDATE=true` override. The two successful trials retained
unchanged executable hashes. These measures pin this experiment, not production
launches or future artifacts.

The successful trials used the existing workspace that supported the earlier
capture, with disposable fixture files outside the checkout. Neither inspected
or edited repository files. The denial trial used the session-only strict tool
setting; the automatic trial used no mode or tool-permission override, retaining
the existing native configuration. No user settings, hook installations,
permission lists or persistent grants were changed. No inherited OrkWorks
reporting capability or model/proxy credential was forwarded. Normal native
login and global configuration still applied. Exactly one fixture prompt was
submitted in each successful trial; model-call accounting was not measured.

| Case | Retained native sequence | Independent observation and boundary |
| --- | --- | --- |
| Explicit command rejection | Working 21.913s → blocked/permission 31.979s → Working 52.530s → Idle 52.601s | Fixed native permission text and numbered Yes/No controls were observed. The operator sent the observed No option number; its selected marker appeared before the native wait cleared. No Escape or approval was sent for this resolution. This establishes the native rejection control, not a human-visible confirmation or retained structured tool-error receipt. |
| Automatic command | Working 18.281s → done 30.931s | Fixed shell-activity text appeared at 23.098s and the prepared disposable file contained the exact execution marker at 26.815s. No permission/question blocked frame occurred during this turn and no approval input was sent. Startup auth had already cleared to Idle at 1.511s. This is one automatic-command negative case under the existing configuration, not a guarantee for all commands or policies. |

The denial fixture initially used a relative output target, whereas its
collector checked a temporary path. Its absent marker is therefore not an
independent proof of nonexecution and is not used to qualify rejection. The
qualification relies on the observed No control/selection and native state
transition. The automatic fixture used an absolute temporary output target;
its exact marker is independent of echoed prompt text.

All successful frames had root `app=antigravity`, no child ID/title, the existing
app/state/kind/msg field shape and at most 73 payload bytes. Raw PTY, native IDs,
message/title bodies, prompts and answer text were omitted. Fixed generic
permission-control labels are retained only to establish the rejection action.
This remains an agent-operated terminal capture, not an installed OrkWorks UI
end-to-end test or a human-confirmed dialog test.

The denial collector attempted process-group teardown but checked root exit
before closing its PTY, then reported exit unconfirmed. A subsequent process
inventory found no process using this task's unique pinned executable; this is
not a retrospective child-reap or all-descendant proof. A dummy-only test then
established that closing the PTY before waiting lets a TERM-resistant child
exit. The automatic collector used that order, delivered the group signal and
confirmed root exit with code 0. Possible-descendant cleanup remains unproven.

Explicit native rejection and one independently witnessed automatic command
are now retained for this artifact. Human-visible dialog confirmation, installed
OrkWorks UI behavior, other versions/platforms, child aggregation and complete
descendant cleanup remain unqualified. The source table stays exactly 1.5.16;
this evidence does not enable 1.5.17, broaden production permission policy or
claim the original full qualification gate passed. No native test remains
running and no further native start is part of this evidence update.


## Installed 1.5.17 qualification, 2026-11-26

After the 1.5.16 [rejection/automatic evidence PR #2078](https://github.com/Rambolarsen/orkworks/pull/2078),
the owner directed qualification of the installed 1.5.17 artifact. A disposable,
read-only snapshot reported exactly 1.5.17, had no version-probe stderr, and
retained the same hash before and after both interactive trials. The installed
executable was not replaced. Both snapshots used the process-only
`AGY_CLI_DISABLE_AUTO_UPDATE=true`, forced OSC emission and brief status messages.
This pins the experimental artifact, not production launches or every binary
with the same version. The [derived 1.5.17 record](antigravity-native-1517-2026-11-26.json)
retains its hash, frames and fixed control/marker observations.

Exactly two interactive starts were used, each capped at 180 seconds. The
strict session submitted three fixture prompts and lasted 137.264 seconds;
the existing-policy automatic session submitted one and lasted 45.386 seconds.
No approval input or persistent permission grant was sent. The strict session
used `--mode default` and session-only `toolPermission: strict`; the automatic
session used no mode or tool-permission override. Both used the previously
working workspace, while their fixture scripts and absolute marker targets
were confined to disposable directories. No repository files, settings, hooks
or permission lists were edited. No inherited OrkWorks reporting capability
or model/proxy credential was forwarded; native saved login and configuration
still applied. Model-call accounting was not measured.

| Case | Retained native sequence | Operator observation/action |
| --- | --- | --- |
| Question answered | Working 17.878s → blocked/question 23.679s → Working 39.661s → done 42.394s | Submitted the default response with Enter after a retained native blocked hold. Question/answer text was not retained. |
| Command rejected | Working 61.063s → blocked/permission 67.497s → Idle 85.219s | Fixed native command-permission text and a numbered No control were observed. The operator selected that observed number; its selected marker appeared at 85.202s. No Escape or approval resolved this wait. The absolute command marker remained absent. |
| Question canceled | Working 96.013s → blocked/question 99.964s → Working 120.765s → done 127.680s | Sent Escape without submitting an answer. |
| Automatic command | Working 18.313s → done 34.843s | Fixed shell-activity text appeared at 28.111s and the exact independently inspected disposable marker at 31.112s. No permission/question block or approval input occurred during the command turn; startup auth had already cleared to Idle. This is one command under the existing policy, not universal automatic-command behavior. |

The generic control extractor may see repeated/stale labels during terminal
redraws; the rejection finding uses the observed No selection immediately
followed by the recognized native Idle transition. It does not infer permission
resolution from a control label, keypress or silence alone. The marker in the
automatic trial uses an absolute disposable target, so prompt echo cannot prove
its success. The strict fixture used the same absolute-target arrangement;
its absent marker is an additional nonexecution observation for that fixture.

All recorded frames use root `app=antigravity`, the existing app/state/kind/msg
shape, no child ID/title and payloads within the current 256-byte parser bound.
Message/title bodies, raw terminal output, prompts/answers and native IDs are
omitted. Only generic fixed permission-control labels and marker-result booleans
are retained beyond the restricted native status fields. Both collectors
closed their PTYs before waiting, confirmed root exit code 0 and retained
unchanged binary hashes. No process using the unique task executable remained
in the follow-up inventory; complete descendant cleanup is not proven.

These are agent-operated native terminal trials, not human-visible confirmation
or installed OrkWorks UI end-to-end qualification. Windows, child aggregation,
terminal negotiation, errors/unknown states and other artifacts remain outside
this evidence. The source version table remains 1.5.16 pending explicit owner
acceptance of the narrower 1.5.17 coverage; the original full qualification gate
is not claimed passed. No additional native start is part of this update.


## Owner-accepted 1.5.17 source activation, 2026-11-26

After the 1.5.17 evidence merged in [PR #2081](https://github.com/Rambolarsen/orkworks/pull/2081),
the owner directed continued implementation in direct response to the concrete
request to enable exactly 1.5.17 on macOS arm64 alongside 1.5.16 with the stated
limits. This accepts narrowed empirical coverage for that additional source
profile; it does not retroactively establish human-visible/installed OrkWorks UI
behavior or complete descendant cleanup. Those cases remain unqualified.

The existing source table now admits exactly 1.5.16 and 1.5.17. Built-in launch,
exact resume/initial-prompt, platform and successful bounded executable-version
checks remain in force. Fresh qualified runtimes force native OSC emission and
brief messages; existing sessions are not changed. The diagnostic strict tool
setting and process-only update suppression are not applied in production.
Other versions/platforms and custom commands retain prior hook fallback.
Explicit attention ownership, generation fencing, live-only ingestion and Peon
preservation remain unchanged. This describes source behavior, not a published
installer or installed UI test. No further native start is authorized by this
activation approval, and none is needed for this implementation.


## Source-build desktop startup permission check, 2026-11-27

Following [activation PR #2086](https://github.com/Rambolarsen/orkworks/pull/2086),
the owner directed the next real desktop UI check. The isolated development
app and sidecar were built from source commit `efb0117f`. A separate development
profile and an empty disposable Git workspace kept the existing desktop app
and its live sessions outside this test. Antigravity alone was enabled through
Settings; its integration installed `.agents/hooks.json` in the disposable
workspace after `.agents/` was ignored. No existing workspace integration or
global native configuration was changed.

One fresh built-in Antigravity session was started, bounded to 180 seconds and
at most two fixture prompts. Only one initial fixture prompt was submitted;
it never reached an in-conversation question because native workspace trust
was outstanding. The pinned executable reported exactly 1.5.17 and retained
its preflight SHA-256 after the test. Peon was disabled in the isolated app's
process environment. Process-only updater suppression pinned this test copy;
it is not a production launch setting.

The agent observed the actual desktop window through native accessibility and
screenshots. At about six seconds, the terminal showed the workspace trust
question with Yes/No controls, the session row showed **Needs you**, and Actions
showed **Attention 1**. A later accessibility snapshot still showed Needs you.
The agent selected the visible **No, exit** control and confirmed it. After the
native session ended, the row no longer showed Needs you, Actions showed
**Attention 0**, and the header offered a resume action. No trust or persistent
permission was granted, and no second native start or resume occurred.

The [sanitized UI record](antigravity-native-ui-2026-11-27.json) retains only
fixed observations and test boundaries. Raw screenshots, terminal output,
native IDs, account data and reporting credentials are not committed. The
isolated development launcher was stopped, and a subsequent process inventory
found no executable using the task's unique app/sidecar/native paths. This is
not proof about every possible descendant.

This establishes agent-observed startup permission attention and exit clearing
in an updated source-built OrkWorks desktop on macOS arm64. It is not a
human-operated confirmation, a published-installer test, a retained metadata
origin assertion, or an in-conversation question/command-permission UI test.
The earlier native terminal trials remain the evidence for those other
transitions. The existing user desktop was not restarted or updated, and the
remaining coverage tracked by #1996 is still open.


## Source-build desktop question check, 2026-11-27

Following [the startup UI evidence in PR #2098](https://github.com/Rambolarsen/orkworks/pull/2098),
the owner directed the in-conversation question check. An isolated development
app and sidecar were built from source commit `7471775a`. A separate app identity,
development profile and empty disposable Git workspace kept the existing app
and live sessions outside this test. Only Antigravity was enabled; Settings
installed its hook in the ignored `.agents/` directory of that fixture.

The installed CLI now reported 1.5.18, outside the qualified source profiles.
The official [1.5.17 macOS arm64 release](https://github.com/google-antigravity/antigravity-cli/releases/tag/1.5.17)
was downloaded into the disposable test directory. Its archive matched GitHub's
published asset digest, and its executable matched the previously qualified
1.5.17 hash. The installed CLI was not replaced or downgraded. The test copy was
read-only and used process-only updater suppression. No production eligibility
or launch policy changed.

Exactly one fresh built-in session was started, capped at 180 seconds and two
fixture prompts. Only one prompt was submitted. Peon was disabled in the test
app environment; inherited reporting capabilities and model/proxy credentials
were excluded from its launcher. Normal native saved login/configuration still
applied. Native workspace trust was granted for this empty disposable fixture
through its visible control so the question turn could proceed. This differs
from the earlier startup cancellation test: it does not claim that native trust
state was left unchanged. No command approval or broader permission grant was
sent. Model-call accounting was not measured.

The agent observed the actual desktop via screenshots and native accessibility:

| Observation | Native terminal | OrkWorks UI |
| --- | --- | --- |
| About 34 seconds after start | Structured Alpha/Beta question with numbered options and Enter selection control | Needs you in session row; Attention 1 |
| About 44 seconds after start | Question still waiting before operator answer | Accessibility still reports Needs you |
| Answer submitted | Enter selected the default option; terminal showed Working | Immediate screenshot still showed Needs you; it is not evidence of instantaneous clearing |
| By about 73 seconds after start | Brief completion reply and ordinary input prompt | Accessibility reports Idle; screenshot shows Attention 0 and no Needs you badge |

The [sanitized question UI record](antigravity-native-question-ui-2026-11-27.json)
retains fixed observations, hashes and limits. It does not retain screenshots,
raw terminal output, native IDs, account data or reporting credentials. The
question was answered rather than canceled. No second question, native start or
resume occurred. The isolated launcher was stopped within the three-minute
budget; a subsequent executable-path inventory found no process using the
unique task app/sidecar/native paths. The native executable hash was unchanged
after the test. This is not complete descendant-reaping proof.

This establishes agent-observed in-conversation question attention and clearing
after an answer in the source-built macOS arm64 desktop with CLI 1.5.17. It does
not establish a published installer, human-operated confirmation, instantaneous
clearing latency, command-permission UI behavior, question cancellation in the
UI, 1.5.18 support or a retained metadata-origin assertion. The exact source
allowlist stays 1.5.16/1.5.17; the broader #1996 coverage remains open. Existing
user sessions and their running desktop were not restarted or updated.


## Installed 1.5.18 qualification, 2026-11-27

After [the 1.5.17 desktop question evidence in PR #2103](https://github.com/Rambolarsen/orkworks/pull/2103),
the owner directed qualification of the installed 1.5.18 artifact. A read-only
snapshot reported exactly 1.5.18 with a successful bounded version probe and
empty stderr. Its hash was unchanged after both trials. The installed CLI was
not replaced, downgraded or reconfigured. Both trials forced OSC emission and
brief messages, with process-only updater suppression to pin this experiment.
No inherited OrkWorks reporting capability or model/proxy credential was
forwarded; normal native saved login and configuration still applied.

Exactly two agent-operated interactive starts were used, each capped at 180
seconds. The strict trial submitted three fixture prompts and lasted 118.032
seconds; the existing-policy automatic trial submitted one and lasted 56.136
seconds. The strict trial used session-only `--mode default` and
`toolPermission: strict`; the automatic trial used neither override. They ran
in the previously trusted, empty disposable workspace from the UI fixture.
Scripts and marker files were confined to temporary subdirectories inside it,
then removed. No new workspace trust, command approval or persistent permission
grant was sent. No repository files, native configuration, installed hooks or
permission lists were changed. Model-call accounting was not measured.

The [derived 1.5.18 record](antigravity-native-1518-2026-11-27.json) retains
binary hash, safe frame fields, fixed control observations and cleanup results.
Raw terminal output, prompt/answer text, native IDs, account information and
message/title bodies are omitted.

| Case | Retained native sequence | Operator observation/action |
| --- | --- | --- |
| Question answered | Working 8.352s → blocked/question 13.702s → Working 25.245s → done 28.361s | Enter submitted the default response after the blocked hold. This was not a human-visible confirmation. |
| Command rejected | Working 53.229s → blocked/permission 60.930s → Idle 71.270s | Fixed native permission text and a numbered No option were observed. Selecting that observed number produced the selected No marker at 71.254s before Idle. No approval or Escape resolved this wait. The command's independent marker remained absent. |
| Question canceled | Working 82.009s → blocked/question 85.827s → Working 99.726s → done 103.227s | Escape was sent without answering. |
| Automatic command | Working 22.045s → done 32.964s | Shell-activity text appeared at 26.712s and the exact independently read disposable execution marker at 27.746s. No permission/question block or approval input occurred during this command turn; startup auth had cleared to Idle at 0.513s. This is one command under existing configuration, not universal automatic execution. |

As in earlier trials, terminal redraws can produce repeated/stale control
labels. The rejection finding uses the observed numbered No selection followed
by native Idle, with marker absence as an additional fixture observation.
Shell-activity text alone is not proof of execution: it also appeared before
the rejected command's permission wait. Only the automatic trial's independent
exact marker establishes execution, separate from echoed prompt text.

All eighteen frames used root `app=antigravity`, the existing app/state/kind/msg
field shape, no child ID/title, and payloads of at most 73 bytes. Each observed
native frame ended in BEL. An offline split-boundary test checked both BEL and
ST collector labeling; it does not establish native ST emission. Forced
emission is observed, while support-query negotiation remains unqualified.
Both collectors closed their PTYs before waiting, sent the process-group
teardown signal, confirmed root exit code 0 and retained unchanged binary
hashes. A subsequent executable-path inventory found no process using the
unique pinned artifact. This does not prove complete descendant cleanup.

This is native terminal qualification, not an OrkWorks UI or published-installer
check for 1.5.18, nor a human-operated confirmation. Child aggregation,
errors/unknown states, other artifacts/platforms and complete descendant
cleanup remain unqualified. No source eligibility or production permission
policy changes in this evidence update: the source table stays exactly
1.5.16/1.5.17. Adding 1.5.18 requires explicit owner acceptance of these narrowed
limits under the existing design gate; the original full gate is not claimed
passed. No native trial remains running, and unused time authorizes no further
start.


## Owner-accepted 1.5.18 source activation, 2026-11-27

After [the 1.5.18 qualification merged in PR #2121](https://github.com/Rambolarsen/orkworks/pull/2121),
the owner directed continued implementation in response to the concrete request
to enable exactly macOS arm64 CLI 1.5.18 with the retained agent-operated and UI
coverage limits. This accepts narrowed empirical coverage for that additional
profile. It does not claim the original human-operated gate passed or establish
OrkWorks UI/installer behavior for 1.5.18, native ST emission, complete descendant
cleanup, child aggregation, unknown/error states or terminal negotiation.

The source table now admits exactly 1.5.16, 1.5.17 and 1.5.18. Built-in route,
exact resume/initial-prompt, platform, canonical executable and successful
bounded exact-version checks remain unchanged. Fresh qualified runtimes force
native OSC emission and brief messages; existing sessions are not changed.
The experimental strict-permission and update-suppression settings are not
added to production launches. Other versions/platforms and custom commands
retain their gates. This describes source behavior, not a published installer
or a new 1.5.18 desktop UI test. No further native probe is part of this change.


## Source-build desktop 1.5.18 question check, 2026-11-27

Following [activation PR #2133](https://github.com/Rambolarsen/orkworks/pull/2133),
the owner directed the 1.5.18 desktop question check. An isolated app and sidecar
were built from source commit `c87e020e`, which includes that activation. Its
unique app identity, separate development profile and test port kept the
existing user desktop and live sessions outside the test. The new app opened
only the previously trusted disposable question workspace. Its existing
Antigravity integration was reused; no hooks, native trust, permission lists
or installed binary were changed. The earlier fixture session was not resumed.

One fresh built-in Antigravity session was started, capped at 180 seconds and
one fixture prompt. The pinned installed-artifact copy reported exactly 1.5.18
with a successful bounded probe and no stderr, matched the qualified hash, and
retained that hash after the check. Peon was disabled in the isolated app's
process environment. Updater suppression applied only to the test process;
inherited reporting capabilities and model/proxy credentials were excluded.
Normal native saved login/configuration still applied. Native model-call
accounting was not measured.

The agent observed the actual desktop through accessibility and screenshots:

| Observation time after start | Native terminal | OrkWorks UI |
| --- | --- | --- |
| About 20 seconds | Question turn pending | Accessibility reports Needs you |
| About 29 seconds | Structured Alpha/Beta question, numbered choices and Enter control | Needs you in session row; Attention 1 |
| Before the answer | Question remained held | Accessibility still reports Needs you |
| About 50 seconds | Enter submitted the default response | Immediate accessibility observation still reported Needs you |
| About 61 seconds | Working after the answer | Accessibility reports Working; screenshot shows Attention 0 |
| About 89 seconds | Brief completion reply and ordinary input prompt | Accessibility reports Idle; screenshot shows Attention 0 |

These are observation times, not precise native transition or clearing-latency
measurements. The [sanitized 1.5.18 UI record](antigravity-native-1518-ui-2026-11-27.json)
retains only fixed observations, hash and scope. Raw screenshots, terminal output,
native IDs, account information, prompt/answer text and reporting credentials
are not committed. The question was answered rather than canceled; no command
approval, second prompt, second start or resume occurred.

The isolated launcher was stopped within the three-minute budget. A subsequent
executable-path inventory found no process using the unique test app, sidecar
or native paths, and the temporary native executable was removed. Native root
exit code was not retained by the UI launcher, and complete descendant cleanup
is not proven. Existing user sessions and their running desktop were not
restarted or updated.

This establishes agent-observed 1.5.18 in-conversation question attention and
clearing through Working to Idle in the source-built macOS arm64 desktop with
Peon disabled. It does not establish command-permission UI, question cancellation
in the UI, human-operated confirmation, a published installer or a retained
metadata-origin assertion. The earlier native terminal trials remain evidence
for those other captured transitions. Source eligibility and the broader #1996
coverage are unchanged.


## Source-build desktop 1.5.18 command rejection, 2026-11-27

Following the question check, the owner directed a bounded command-permission UI
check. An isolated source-built desktop and sidecar at `1d8df2e5` used the pinned
1.5.18 artifact with Peon disabled in the previously trusted disposable workspace.
One fresh built-in session started with an empty initial prompt and no diagnostic
arguments. Before submitting the single fixture prompt, the operator used native
Shift+Tab twice, observing auto, plan, then default review mode. A semantic
fingerprint confirmed saved agent mode, tool permission and permission rules
were unchanged after mode selection and after the trial; the operator did not
edit a settings file. The [native mode documentation](https://antigravity.google/docs/cli/modes)
describes this session control separately from saved `/config` preferences.

At approximately 54 seconds after Start, the terminal showed a real command
permission dialog while the session row read **Needs you** and the action bar
showed **Attention 1**. The harmless command would write a fixed marker in its
owned disposable fixture. The marker was absent before rejection. The dialog
remained open until the operator selected its observed **4. No, cancel** option
at approximately 68 seconds. The native UI then showed **User declined the tool
call** and an ordinary input prompt; the immediate accessibility snapshot still
showed Needs You. At approximately 76 seconds, the row read **Idle** and the
bar showed **Attention 0**. No approval or persistent grant was sent.

The marker remained absent after the trial, the pinned binary hash was unchanged,
and the isolated launcher was stopped within the 180-second budget. A subsequent
executable-path inventory found no processes using the unique task paths. The
native root exit code was not retained and complete descendant cleanup is not
proven. The [sanitized command UI record](antigravity-native-1518-permission-ui-2026-11-27.json)
retains derived observations without screenshots, account details, raw terminal
output, permission rules, native IDs or reporting credentials.

This establishes agent-observed command-permission Needs You and clearing after
explicit rejection in a fresh, qualified macOS arm64 1.5.18 source build with
Peon disabled. Observation times do not measure clearing latency. It does not
qualify question cancellation in the desktop UI, human-operated confirmation,
a published installer or retained metadata origin. No runtime behavior, source
eligibility, launch checks or saved native policy changed.


## Source-build desktop 1.5.18 question cancellation, 2026-11-27

Following the command rejection check, the owner directed a bounded desktop
question cancellation check. An isolated app and sidecar built at `1c70bdcf`
used the pinned qualified macOS arm64 1.5.18 artifact, with Peon disabled. Its
unique app identity and separate development port/profile kept the existing
user desktop outside the trial. The app opened the previously trusted
disposable workspace; earlier fixture rows were not resumed. No hooks, native
trust, permissions or installed binary were changed.

The trial allowed one fresh built-in start, one fixture prompt and 180 seconds.
The initial prompt requested one structured question and no file or command
work. The pinned copy reported exactly 1.5.18 through a successful bounded
version probe with no stderr and matched the qualified digest. Updater
suppression applied only to this test process. The launcher excluded inherited
reporting capabilities and model/proxy credentials while retaining normal native
saved login/configuration. Model-call accounting was not measured.

| Observation time after Start | Native terminal | OrkWorks UI |
| --- | --- | --- |
| About 8 seconds | Version 1.5.18 banner and generating turn | Working; Attention 0 |
| About 15 seconds | Structured question with choices and **esc Skip** control | Needs you; Attention 1 |
| About 23 seconds | Question held without an answer | Accessibility still reports Needs you |
| About 31 seconds | Escape skipped the question; native Working text appeared | Immediate accessibility still reports Needs you; Attention 1 |
| About 39 seconds | Cancellation acknowledgement and ordinary input prompt | Idle; Attention 0 |

The operator used the observed native **Escape/Skip** control without selecting
or submitting an answer. These are observation times, not precise transition or
clearing-latency measurements. The [sanitized cancellation UI record](antigravity-native-1518-cancel-ui-2026-11-27.json)
retains derived observations without screenshots, account data, native IDs,
raw terminal output, prompt text or reporting credentials.

The isolated launcher stopped within the budget. A subsequent executable-path
inventory found no processes using its unique task paths; the pinned hash was
unchanged and the temporary native copy was removed. The UI launcher did not
retain the native root exit code, and complete descendant cleanup is not proven.

This adds agent-observed question cancellation and attention clearing in a fresh
qualified 1.5.18 source-built desktop with Peon disabled. Together with the
separate answer and command rejection trials, it covers those three UI paths;
it does not qualify human-operated confirmation, published installers, retained
metadata origin or other platform/version profiles. Runtime behavior, source
eligibility and the broader #1996 coverage are unchanged.


## Trusted-workspace exact-resume native status, 2026-11-27

After the [new-workspace resume probe](antigravity-resume-identity.md) stopped at
startup permission, the owner directed a check in the previously trusted
disposable workspace. The runner pinned the same qualified macOS arm64 1.5.18
artifact and used source `a4e317cc` for contract/test references. It added one
silent diagnostic definition beside the fixture's existing hook definition,
then restored the original hooks file byte-for-byte after checking that no
concurrent edit had occurred. Existing global/user-workspace hooks and saved
native trust/permissions were not edited.

The budget was two native starts: one no-tool headless prompt to create a new
fixture ID, capped at 75 seconds, then one interactive exact resume capped at
180 seconds and one structured-question prompt. The exact argv was only
`--conversation=<fresh-fixture-id>`. No earlier fixture or foreign session was
resumed. The runner excluded inherited reporting capabilities and model/proxy
credentials, retained normal native saved login/configuration, and requested
brief OSC 7501 status with updates suppressed only for this process. No sidecar
or Peon participated. Model-call accounting was not measured.

Fresh creation exited zero in about 7.8 seconds and captured SessionStart,
PreInvocation and fully idle Stop. Exact resume captured PreInvocation with
`invocationNum: 0`, another with `invocationNum: 1` after Escape, then fully idle
Stop. It emitted no SessionStart in this trial. Every captured hook ID and cwd
matched the newly established fixture. Real IDs, paths and arbitrary payload
values were omitted from the [derived record](antigravity-resume-attention-1518-2026-11-27.json).

The exact-resume collector observed these native root frames:

| Seconds after exact launch, approximate | State | Kind | Interpretation |
| --- | --- | --- | --- |
| 1.004 | blocked | auth | Transient startup wait under saved login |
| 1.035 | idle | none | Startup wait cleared without an approval |
| 3.278 | working | none | The single question turn started |
| 7.959 | blocked | question | Native question wait |
| 13.108 | working | none | Native work resumed after Escape |
| 17.623 | done | none | Native turn completed |

The runner sent its prompt only after native Idle and a fixed ready marker.
It held the question for at least five seconds, then sent Escape without an
answer. It sent no trust or command approval. The exact-resume collector
completed in about 20 seconds and retained native root exit code zero. Both
trial hashes were unchanged, follow-up executable-path inventory found no
process using the unique task paths, and the temporary binary/private ID file
were removed. Complete descendant cleanup remains unproven.

The production `runtime/terminal_status.rs` module's seven standalone tests
passed, including the Working, question Blocked, Working, Idle sequence and
split-frame/message-omission cases. These tests use synthetic message bodies;
they are not a full-crate build or authenticated runtime integration check.
The source maps native question Blocked to Needs You and Working/Done to
Working/Idle. This trial establishes the exact-resume native signal sequence;
it does not establish a rendered resumed desktop row/count, metadata origin,
installed-reporter delivery or precise attention-clearing latency. Resumed
question answering, command rejection, continue-mode native attention, other
platforms/versions, published installers and human-operated confirmation remain
unqualified. Source eligibility and runtime behavior are unchanged.


## Source-built exact-resume desktop question check, 2026-11-27

Following the exact-resume native protocol trial, the owner directed verification
of the resumed desktop row and Attention count. An isolated desktop and sidecar
built from `67a2a59e` used a unique app identity and checkout/port-scoped profile.
The app loaded its built renderer files directly without a development server;
this remains a source-build check, not a packaged-installer qualification.
Peon was disabled in the isolated process environment. The pinned installed
1.5.18 copy matched the qualified digest, reported exactly 1.5.18 through a
successful bounded probe, and retained its hash after the check. Inherited
reporting capabilities and model/proxy credentials were excluded; normal native
saved login/configuration still applied.

The budget allowed two native starts and two fixture prompts within 360 seconds
from the first Start click. The app opened the previously trusted disposable
workspace. The operator created one new seed conversation, requested a no-tool
acknowledgement, and observed Idle with Attention 0. Only that new session was
closed through its row menu. Its UI then offered **Resume session**, with help
**Reattach to this exact session**. The operator selected that control for the
same owned row. Native history retained the seed prompt and acknowledgement.
No foreign or earlier fixture session was resumed, no hooks were changed, and
no trust or command approval was sent. Model-call accounting was not measured.

| Time after first Start, approximate | Time after Resume, approximate | Observation |
| --- | --- | --- |
| 14 seconds | not yet resumed | Seed acknowledgement; row Idle; Attention 0 |
| 81 seconds | not yet resumed | Owned seed closed; recorded output and exact-session Resume control |
| 99 seconds | 8 seconds | Resumed native history retained seed context; row Idle; Attention 0 |
| 112 seconds | 21 seconds | One structured-question prompt submitted in the resumed terminal |
| 120 seconds | 29 seconds | Structured question and Escape/Skip control; row Needs you; Attention 1 |
| 130 seconds | 39 seconds | Question still held; accessibility still reports Needs you |
| 138 seconds | 47 seconds | Escape skipped without an answer; row Working; Attention 0 |
| 146 seconds | 55 seconds | Skip acknowledgement and ordinary input; row Idle; Attention 0 |

These are observation times, not precise transition or clearing-latency
measurements. The [sanitized resumed UI record](antigravity-resume-ui-1518-2026-11-27.json)
retains derived observations only. Raw screenshots, terminal output, native IDs,
prompt/answer text, account data and reporting credentials are not committed.
The UI route and retained native seed history establish which owned conversation
was resumed; no independent native-ID equality or metadata-origin receipt is
retained. This is not a raw hook transport or authenticated reporter-delivery
trace.

After the final Idle/Attention 0 observation, the isolated launcher stopped
within budget. A follow-up executable-path inventory found no process using
its unique task paths; the temporary native binary was removed. Native root
exit codes were not retained by the UI launcher, and complete descendant cleanup
is not proven. The existing user desktop and live sessions were not restarted
or updated.

This establishes agent-observed Needs You and clearing through Working to Idle
for one exact-resumed macOS arm64 1.5.18 question cancellation in the source-built
desktop with Peon disabled. Resumed answering/command rejection, continue-mode
desktop behavior, Windows, other version profiles, published installers and
human-operated confirmation remain unqualified. Runtime behavior, eligibility
and the broader #1996 scope are unchanged.

## Hook contract source check, 2026-11-30

For [#1996](https://github.com/Rambolarsen/orkworks/issues/1996), reviewed
Google's hook reference and the CLI release notes through 1.5.20. The
published event list covers session start, tool and model invocation
boundaries, and execution stop. It lists no permission-prompt or
question-wait lifecycle event. The 1.5.19 and 1.5.20 release notes do not
announce one. [Hook event reference](https://antigravity.google/docs/hooks#supported-events)
· [CLI 1.5.19](https://github.com/google-antigravity/antigravity-cli/releases/tag/1.5.19)
· [CLI 1.5.20](https://github.com/google-antigravity/antigravity-cli/releases/tag/1.5.20)

The documented tool matchers include `ask_permission` and `ask_question`.
`PreToolUse` occurs before tool execution and can affect the permission
decision. `PostToolUse`
describes the completed tool call. These events cannot establish that a
human prompt actually appeared or when it resolved. Retain the
[qualified terminal signal](../adr/0120-antigravity-native-terminal-attention.md)
for the profiled native question and permission waits. The live
installed-reporter and authenticated-sidecar check in #1996 remains open as of
2026-11-30 (a subsequent live E2E trial was recorded in
[Antigravity live installed-hook and transport-receipt E2E evidence](antigravity-live-hook-e2e.md)).
[Hook tool and payload reference](https://antigravity.google/docs/hooks.md)


## Source-built continue-resume native attention check, 2026-12-06

For [#3077](https://github.com/Rambolarsen/orkworks/issues/3077), the owner
authorized a bounded two-start live check on macOS arm64 CLI **1.5.25** to
verify native OSC 7501 Needs You after extending `LaunchRequest::new` and
`build_resumed_session_runtime` to admit built-in `ResumeStrategy::LatestCwd`
(`agy --continue`) resumes. An isolated source-built debug sidecar (base commit
`9724d23b` plus the `#3077` `LatestCwd` admission diff) ran with
`PEON_ENABLED=false`, a fresh per-run renderer token, and process-only
`AGY_CLI_DISABLE_AUTO_UPDATE=true` in an empty disposable Git workspace whose
`.agents/` directory was gitignored. Antigravity alone was enabled and its
integration was installed through the normal Settings routes. No repository
files, existing workspaces, or installed binary bytes were modified; normal
native saved login and global configuration still applied.

The budget allowed two starts, one prompt per start, and 180 seconds per start.
Start 1 created a fresh seed conversation (`initialPrompt` requesting a no-tool
marker), accepted disposable workspace trust once after native startup approval
appeared, and closed cleanly after reaching Idle. Start 2 called
`POST /sessions/:id/resume` with `{"strategy": "latest_cwd"}` (confirming
`resumeStrategy: "latest_cwd"`), waited for native Idle after transient startup
auth, submitted one structured-question prompt over the terminal WebSocket,
held the resulting wait for three seconds, and sent Escape without answering:

| Elapsed after `latest_cwd` resume | Observed `SessionInfo` state | Persisted metadata / operator action |
| --- | --- | --- |
| 1.477s → 2.298s | `needs_you` (generic) → `idle` | Transient startup auth wait cleared without approval |
| 3.810s | `working` | Single structured-question prompt submitted |
| 8.353s | `needs_you`, `attentionReason: "question"` | Held for 3 seconds; persisted record confirmed `attentionSource: "backend_inference"`, `attentionOrigin: "antigravity_terminal"`, `attentionConfidence: 0.8`, and `attentionReason: null` on disk |
| 11.768s | `working` | Escape sent without answering |
| 15.480s | `idle` | Native turn completed with `attentionOrigin: "antigravity_terminal"` retained |

The [sanitized `--continue` record](antigravity-continue-attention-1525-2026-12-06.json)
retains derived state transitions, persisted provenance fields, hashes, and
cleanup status without raw UUIDs, filesystem paths, tokens, prompts, replies,
or raw PTY bytes. The sidecar exited with code `0`, the installed `agy` 1.5.25
SHA-256 was unchanged before and after the trial, zero lingering processes
matched the unique sidecar path, and the disposable workspace and its metadata
directory were removed.

This establishes agent-operated sidecar native `needs_you` (`attentionReason:
"question"`, persisted `attentionOrigin: "antigravity_terminal"`) and clearing
through `working` to `idle` on a built-in macOS arm64 `agy --continue`
(`latest_cwd`) resume with Peon disabled. It does not establish rendered
desktop UI confirmation for `--continue`, human-operated confirmation,
continue-resume question answering or command rejection, `LatestRepo` or custom
routes, prose questions, Windows or other platforms, published installers, or
complete descendant cleanup.


## Source-built continue-resume desktop startup-approval check, 2026-12-06

Following [PR #3088](https://github.com/Rambolarsen/orkworks/pull/3088) (which
admitted built-in `--continue` / `latest_cwd` resumes into the native OSC 7501
launch path), the owner authorized a bounded two-start isolated source-built
desktop UI check on macOS arm64 CLI **1.5.25** for
[#1996](https://github.com/Rambolarsen/orkworks/issues/1996). An isolated
Electron desktop and `orkworksd` built from source commit `bbe1e377` loaded
built renderer files directly (`ORKWORKS_DEV_PORT=59307` isolated `userData`,
`PEON_ENABLED=false`, process-only `AGY_CLI_DISABLE_AUTO_UPDATE=true`, and
inherited reporting/model/proxy environment stripped) against an empty
disposable Git workspace whose `.agents/` directory was gitignored. The
existing user desktop and live sessions were not restarted or touched.

The budget allowed two native starts, one prompt per start, and 360 seconds
from seed start. In Settings, **Antigravity CLI** was enabled through its UI
switch (`.agents/hooks.json` was not observed during the 20-second wait, so
only native OSC 7501 terminal status participated). Start 1 launched a fresh
built-in Antigravity session from the New session composer (`Working` /
`Attention 0` at 0.81s → `Needs approval` / `Needs you — approval` /
`Attention 1` at 2.83s). Because the automation checked for `needs_you` /
`Approval` rather than the rendered `needs-you` / `Needs approval` attributes,
disposable workspace trust was not accepted during Start 1; no workspace trust
was granted (`workspaceTrustGrantedForDisposableFixture: false`), and after the
180-second start cap the row menu's **Close** control closed Start 1.

Because Start 1 ended without capturing an exact native ID, the closed session
offered **Resume latest in folder** (`latest_cwd` / `agy --continue`) as its
primary resume control. The operator opened the Resume chooser, selected
**Resume latest in folder**, confirmed the **"This may open a different
session"** modal dialog, and observed the rendered desktop UI through Electron
renderer CDP:

| Elapsed after `latest_cwd` resume | Rendered session row | Action bar | Persisted metadata |
| --- | --- | --- | --- |
| 0.72s | `Resuming…` (remembered row) | `Attention 0` | — |
| 1.12s | `Idle` | `Attention 0` | — |
| 3.55s | `Needs approval` (`data-attention="needs-you"`, `Needs you — approval`, title `Needs you — awaiting approval`) | `Attention 1` | `attention: "needs_you"`, `attentionSource: "backend_inference"`, `attentionOrigin: "antigravity_terminal"`, `attentionConfidence: 0.8` |

Because workspace trust remained unaccepted for the disposable fixture, no
in-conversation question prompt was submitted on Start 2, and no additional
native starts were run beyond the authorized two-start budget. Start 2 was
closed via the row menu, the isolated desktop process group was stopped, the
installed `agy` 1.5.25 SHA-256 was unchanged, zero lingering processes matched
the unique worktree path, and the disposable workspace, metadata directory, and
isolated Electron `dev-*` profile were removed. Native root exit codes were not
retained by the UI launcher and complete descendant cleanup remains unproven.

The [sanitized `--continue` desktop UI record](antigravity-continue-ui-1525-2026-12-06.json)
retains derived DOM/ARIA observations, persisted provenance, hashes, and
cleanup status without raw screenshots, raw terminal output, native IDs,
filesystem paths, prompts, replies, account data, or reporting credentials.
This establishes rendered desktop UI **`Needs approval` / `Attention 1`** and
persisted `antigravity_terminal` provenance on a built-in macOS arm64
**Resume latest in folder** (`--continue`) resume with Peon disabled and no
hooks installed. Rendered desktop UI in-conversation question/approval clearing
(`Attention 1` → `0`) on `--continue`, human-operated confirmation, Windows or
other platforms, published installers, and complete descendant cleanup remain
unqualified in that startup-approval check.


## Source-built continue-resume desktop question cancellation check, 2026-12-06

Following the startup-approval check in [PR #3094](https://github.com/Rambolarsen/orkworks/pull/3094),
the owner authorized a bounded two-start retry with the corrected rendered
`needs-you` / `Needs approval` selector on macOS arm64 CLI **1.5.25** for
[#1996](https://github.com/Rambolarsen/orkworks/issues/1996). An isolated
Electron desktop and `orkworksd` built from source commit `97963531` loaded
built renderer files directly (`ORKWORKS_DEV_PORT=59308` isolated `userData`,
`PEON_ENABLED=false`, process-only `AGY_CLI_DISABLE_AUTO_UPDATE=true`, and
inherited reporting/model/proxy environment stripped) against an empty
disposable Git workspace whose `.agents/` directory was gitignored. Before
launching Electron, a temporary sidecar enabled Antigravity and installed
`.agents/hooks.json` (`registration: "installed"`, `ownership: "ork_works"`)
through the normal workspace integration API so no native OS modal blocked
automation. The existing user desktop and live sessions were not restarted or
touched.

Start 1 created a fresh seed conversation from the New session composer
(`Working` / `Attention 0` at 0.84s → `Needs approval` / `Attention 1` at
2.87s), accepted disposable workspace trust once (`Enter`), progressed through
`Working` / `Attention 0` (4.53s) to `Idle` / `Attention 0` (6.56s), and closed
via its row menu. Start 2 opened the Resume chooser, selected **Resume latest
in folder** (`latest_cwd` / `agy --continue`), confirmed the **"This may open a
different session"** modal dialog, submitted one structured-question prompt
through the rendered xterm terminal, held the resulting wait for 3.5 seconds,
and sent Escape without answering:

| Elapsed after `latest_cwd` resume | Rendered session row | Action bar | Persisted metadata / operator action |
| --- | --- | --- | --- |
| 0.73s → 1.13s | `Resuming…` → `Idle` | `Attention 0` | Resumed conversation ready |
| 5.17s | `Working` | `Attention 0` | Single structured-question prompt submitted |
| 15.35s | `Question` (`data-attention="needs-you"`, `Needs you — question`, title `Needs you — awaiting answer`) | `Attention 1` | Native question wait displayed in desktop UI |
| 18.86s | `Question` (`Needs you — question`) | `Attention 1` | Held 3.5s; persisted record confirmed `attention: "needs_you"`, `attentionSource: "backend_inference"`, `attentionOrigin: "antigravity_terminal"`, `attentionConfidence: 0.8` |
| 19.27s | `Working` | `Attention 0` | Escape sent without answering; attention cleared |
| 29.44s | `Idle` | `Attention 0` | Turn completed with `attentionOrigin: "antigravity_terminal"` retained |

Start 2 was closed via its row menu, the isolated desktop process group was
stopped, the installed `agy` 1.5.25 SHA-256 was unchanged, zero lingering
processes matched the unique worktree path, and the disposable workspace,
metadata directory, and isolated Electron `dev-*` profile were removed. Native
root exit codes were not retained by the UI launcher and complete descendant
cleanup remains unproven.

The [sanitized `--continue` question UI record](antigravity-continue-question-ui-1525-2026-12-06.json)
retains derived DOM/ARIA observations, persisted provenance, hashes, and
cleanup status without raw screenshots, raw terminal output, native IDs,
filesystem paths, prompts, replies, account data, or reporting credentials.
This establishes rendered desktop UI **`Question` (`Needs you — question`) /
`Attention 1`** and clearing through **`Working` / `Attention 0`** to
**`Idle` / `Attention 0`** with persisted `antigravity_terminal` provenance on
a built-in macOS arm64 **Resume latest in folder** (`--continue`) resume with
Peon disabled. Continue-resume question answering and command rejection in the
desktop UI, human-operated confirmation, Windows or other platforms, published
installers, and complete descendant cleanup remain unqualified.
