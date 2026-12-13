---
type: Validation Report
title: Fixed shell native validation
description: Recorded macOS and Windows shell validation and the manual evidence still required for release.
tags: [orkworks, desktop, accessibility, validation]
status: draft
---

# Fixed shell native validation

Tracking: [#836](https://github.com/Rambolarsen/orkworks/issues/836), under
[#755](https://github.com/Rambolarsen/orkworks/issues/755). This report records
partial native UI evidence, not release acceptance or a completed screen-reader
walkthrough. Automated layout fixtures cannot complete the remaining native gates.

The expected behavior comes from the
[application-shell contract](../superpowers/specs/2026-10-05-application-shell-navigation-design.md#keyboard-accessibility-and-motion)
and [MVP shell scope](../../specs/orkworks-mvp.md#electron-desktop-shell).

## Remaining release evidence

This summary maps the evidence in this report to the manual release checklist
in [#836](https://github.com/Rambolarsen/orkworks/issues/836).
Each observation applies to its recorded build, platform and input method.

| Release check | Recorded evidence | Still needed |
| --- | --- | --- |
| macOS native chrome | At measured 200% zoom, native automation exercised Close, Minimize and Finder restore, fullscreen, and green-control Zoom. The live Shell survived fullscreen and Zoom. [Close](#november-30-macos-native-close-at-200-zoom) · [Minimize and restore](#november-30-macos-native-minimize-and-restore-at-200-zoom) · [Fullscreen](#november-30-macos-native-green-button-fullscreen-at-200-zoom) · [Zoom and edge comparison](#november-30-macos-native-zoom-and-edge-drag-comparison-at-200) | Complete the manual narrow-window pass at 200%, including title dragging, pointer edge resizing, and the native controls. |
| Windows native chrome | Measured 200% picker samples exercised caption controls, Alt and Alt+Space, reserved space and top-edge resize. A separate default-zoom sample moved the picker by dragging its title bar. At measured 200%, a right-edge drag narrowed a live Shell window and native keyboard Move repositioned it, preserving its terminal connection in both samples. [Native menu](#november-30-windows-title-bar-and-application-menu-at-200-zoom) · [Pointer move](#november-30-windows-pointer-drag-on-isolated-picker) · [Measured zoom](#november-30-windows-shell-checks-at-measured-zoom) · [Live Shell edge resize](#december-1-windows-live-shell-edge-resize-at-200) · [Live Shell Move](#december-1-windows-live-shell-move-and-actual-size-at-200) | Complete human pointer drag and resize checks with a live terminal at narrow width and measured 200%. |
| Linux native chrome | The short Actions regression ran in a rendered fixture on Ubuntu x64 under WSL2. [Actions regression](https://github.com/Rambolarsen/orkworks/pull/2542) | Verify native Linux window controls, dragging and resizing at narrow width and measured 200%. |
| Screen reader | The walkthroughs recorded accessible labels, pressed state, separator values and focus. The October VoiceOver attempt could not capture spoken output. [VoiceOver attempt](#october-22-continuation) · [Windows accessibility samples](#november-30-windows-shell-checks-at-measured-zoom) | Record reader and version, spoken navigation and selection, region headings, separator orientation and bounds, utility returns and focus announcements. |
| Keyboard | Samples covered Sessions arrows and Terminal focus, utility returns, scoped Escape, separator bounds, saved Details and Jump commands, and modal dismissal. [October keyboard checks](#observed-checks) · [Saved Details command](#october-23-continuation) · [Saved Jump command](#november-30-macos-saved-jump-to-session-shortcut-at-200) · [Jump dismissal](#november-30-macos-jump-to-session-dismissal-at-200-zoom) · [Jump search scope](#december-13-macos-jump-to-session-keyboard-and-search-scope) · [macOS wide and compact traversal](#december-1-macos-keyboard-traversal-in-wide-and-compact-layouts) · [Windows keyboard checks](#november-30-windows-shell-checks-at-measured-zoom) | Complete the manual keyboard walkthrough across the layouts, including full Tab order, focus visibility, shortcuts and terminal input passthrough. |
| Reduced motion | macOS system Reduce Motion stopped the live Working spinner and preserved sampled Actions navigation. The Windows renderer also responded to an emulated preference. [Live macOS sample](#october-22-continuation) · [macOS Actions](#november-30-actions-walkthrough-with-macos-reduce-motion) · [Windows renderer sample](#november-30-windows-shell-checks-at-measured-zoom) | Exercise the Windows system preference and remaining live attention transitions and status cues. |
| Native zoom and narrow layout | macOS Zoom retained the same live Shell at measured 200% in compact mode. Windows View → Actual Size crossed to the wide layout, retained output from a live Shell while Terminal was hidden, and preserved the Details heading focus. [macOS live Shell](#november-30-macos-native-zoom-and-edge-drag-comparison-at-200) · [Windows live breakpoint transition](#december-1-windows-live-shell-move-and-actual-size-at-200) | Complete the human cross-platform narrow-to-wide walkthrough, including reachable controls, one central surface and retained terminal output. |
| Defect follow-up | The Windows Alt-menu correction was retested at 200%. Rendered fixtures also reproduced and verified the short Actions outline correction. A live Windows Shell retest verified the working-directory fix. [Alt-menu retest](#november-30-windows-title-bar-and-application-menu-at-200-zoom) · [Actions retest](https://github.com/Rambolarsen/orkworks/pull/2542) · [Shell working-directory retest](#windows-shell-working-directory-follow-up) | Repeat affected walkthroughs on the release candidate after confirmed fixes. The focused Open in Escape report still needs physical-keyboard evidence. [#1961](https://github.com/Rambolarsen/orkworks/issues/1961) |

## Build and observation context

- Source for both runs: `0f0faf5973d465b242915f3e7938332adfa267a9`; no runtime
  source edits. This is a development build containing PR #796 and later shell
  refinements, not a packaged installer or the original #796 head.
- Host: macOS 26.6.2, build 25G83, arm64. Electron 44.6.0; pnpm 11.24.0.
- UI observed and operated through native computer-use accessibility and screenshot
  APIs on 2026-10-14, with continuation on 2026-10-15. These are agent-operated
  native walkthroughs; no human acceptance is implied. Screenshots were inspected
  in the session but are not retained in this repository.
- Owned checkout: `orkworks-shell-native-validation`; launch from `apps/desktop/`
  with `ORKWORKS_DEV_PORT=5373 pnpm dev`, using checkout-scoped settings.
- Disposable Git workspace: `/private/tmp/orkworks-836-native-workspace`.
  Two ordinary Shell sessions were used; no coding-agent harness was launched.
- October 14: initial renderer/native outer measurements were 1400 × 872 at
  100%; native edge resizing produced 902 × 602. At high zoom, read-only DevTools
  measurements returned `devicePixelRatio=4.147200107574463` on the 2× display:
  approximately 207.36% zoom. Native View-menu steps were used, not CSS zoom.
  The sampled intermediate ratio was 2.880000114440918 (144%).
- October 15 restart: 1400 × 874 at 100%, with `devicePixelRatio=2`.
  The prior Shell sessions were remembered history; they were inspected without
  resume. Native window zoom expanded the window, as observed in screenshots.
- DevTools was closed during navigation/layout observations. It was opened only
  for read-only geometry, pixel-ratio and reduced-motion measurements; its docked
  viewport dimensions do not qualify shell breakpoints.
- Screen reader: none used. Accessibility-tree output is not spoken-announcement
  or screen-reader usability evidence.

## Observed checks

Each result below applies only to the stated steps and build.

| Run / conditions | Action and expected result | Actual result / disposition |
| --- | --- | --- |
| Oct 14, 1400 × 872, 100% | View → Sessions; Down/Up changes the selected session while retaining list navigation; Enter focuses its terminal | Down and Up changed the selected row and central subject; Enter reported focus on Terminal input. Observed as expected. |
| Oct 14, 1400 × 872, 100% | Tab follows list actions, Settings, separator and content controls | From the Sessions list, Tab reached the first row's Kill session, the second row's Kill session, Settings, Sessions width splitter, then the Sessions toolbar button. Observed for this segment; not a full tab-order acceptance. |
| Oct 14, 1400 × 872, 100% | Separator arrows change width and Home/End reach bounds | Right: 240 → 256; Left: 256 → 240; Home: 200; End: 320 pixels. AX value text tracked the changes and focus stayed on the splitter. Inspector separator and spoken bounds/orientation remain untested. |
| Oct 14, 1400 × 872, 100% | View → Capacity opens/focuses inspector; repeating closes it and restores prior focus | Capacity heading gained focus; repeat removed the inspector and restored Terminal input focus. Capacity content was the existing unimplemented placeholder. |
| Oct 14, 902 × 602, approximately 207.36% | Details opens as a temporary central page; Escape returns to invoker | Details replaced the terminal, showed Back to Terminal, and focused its heading; Escape restored the terminal and focused Details. Header controls remained visible in the inspected screenshots. |
| Oct 14, narrow/high zoom | Sessions opens as a temporary page; Down selects another session; Enter opens its terminal | Sessions page exposed both rows and Back to Terminal. Down changed selection; Enter returned to that terminal and focused Terminal input. One central surface was visible. |
| Oct 14, resize/zoom and return to 100% | Existing terminal survives hidden presentation and refits; prior output remains | Original session returned after compact Sessions navigation. On return to 100%, screenshot showed the original `836-terminal-before-hide` marker and shell prompt. This is bounded replay/refit evidence, not a stress or output-drain test. |
| Oct 15, 1400 × 874, 100%, OS Reduce motion on | Electron receives OS preference and navigation remains usable | System Settings initially showed Reduce motion off; it was enabled, and renderer `matchMedia('(prefers-reduced-motion: reduce)').matches` returned true. Remembered history and Capacity open/close remained usable. Live attention transitions and motion suppression were not exercised. OS setting was restored to off and verified in System Settings. |
| Oct 15, 100% | Native green-control zoom action changes window size without losing history | Invoked the exposed native “zoom the window” action; screenshot showed the enlarged shell and retained original terminal marker. Minimize/restore, fullscreen and close lifecycle are not accepted by this check. |

## Defects and inconclusive observations

- Fresh-worktree startup initially failed: `fs-ext` had ABI 147 while Electron
  required ABI 149, despite a successful `install-app-deps` step. Forced rebuild
  of only `fs-ext` for Electron 44.6.0 enabled launch and subsequent restart.
  The root cause is not established. Tracked separately in
  [#859](https://github.com/Rambolarsen/orkworks/issues/859); no runtime fix is
  delivered by this report.
- Title-region drag attempts did not change the measured `screenX=56`,
  `screenY=33`, including attempts at 100% and high zoom. This is inconclusive:
  native drag behavior through this automation path has not been qualified.
  A human native drag check is required before treating this as either a pass
  or a product defect.
- Shell startup printed a missing completion-script warning from the host's
  existing `.zshrc`. The prompt remained usable; the host configuration was not
  changed. It is not attributed to OrkWorks.
- Existing keyboard-focus work is tracked by
  [#850](https://github.com/Rambolarsen/orkworks/issues/850). This report does not
  accept its fix or substitute for current-head validation.

## October 16 continuation

This agent-operated native walkthrough extends the earlier partial evidence. It
is not human acceptance, exact-200% qualification, or a completed platform gate.

### Build and conditions

- Source: `68632e240a5ad47274e760ab65c04cbfc1969ea0`, including the visible
  keyboard-focus fix from PR #852. No runtime source was modified.
- Host: macOS 26.6.2, build 25G83, arm64; Electron 44.6.0; pnpm 11.24.0.
- Owned checkout: `orkworks-shell-native-validation-836`; launched with
  `ORKWORKS_DEV_PORT=5473 pnpm dev`, using checkout-scoped settings.
- Disposable Git workspace: `/private/tmp/orkworks-836-native-20261016`.
  One ordinary Shell session was created. No coding-agent harness was launched
  and no coding-tool integration was enabled.
- Initial read-only DevTools measurements: native outer size 1400 × 870,
  position `(56, 33)`, and `devicePixelRatio=2` on the 2× display. Docked
  DevTools reduced the renderer viewport; it was closed for shell observations.
- Native View-menu zoom steps produced `devicePixelRatio=4.147200107574463`,
  approximately 207.36%. Native edge resizing then produced outer size
  903 × 865 at the same pixel ratio. These conditions do not establish 200%.
- Observations used native AX and screenshots, inspected in this session and
  not retained in the repository. No screen reader was used.

### Observed results

| Conditions | Action and expected result | Actual result / disposition |
| --- | --- | --- |
| 1400 × 870, 100% | Enter/exit native fullscreen without losing the ordinary terminal | `Control+Command+F` expanded the window and removed the exposed native window controls; repeating restored the window and controls. The `836-native-20261016-before-controls` output marker remained visible in both states. Bounded fullscreen/replay check observed as expected. |
| 1400 × 870, 100% | View → Sessions followed by Tab navigation exposes visible keyboard focus | Tab reached Kill session, then Settings. AX reported Settings focused and the screenshot showed its rounded lime outline, along with the Sessions region outline. This validates that sampled focus path on the #852-containing build, not every control or the full keyboard gate. |
| 903 × 865, approximately 207.36% | Native resize preserves reachable compact navigation and terminal content | Window width changed from 1400 to 903; header controls wrapped visibly, native traffic-light controls remained present, and the terminal marker and prompt remained visible. No overlap or unreachable header control was observed in this sample. |
| Same narrow/high-zoom conditions | Details opens a temporary page; Escape returns to its invoker | Details replaced Terminal, exposed Back to Terminal, and focused the Details heading. Escape restored Terminal and AX reported the Details button focused. Observed as expected. |
| After high-zoom checks | View → Actual Size restores ordinary presentation | The Sessions region and width splitter returned and Details remained the focused invoker. This is observed presentation restoration; a second numeric pixel-ratio measurement was not taken. |

### Limits and remaining disposition

- A title-region drag attempt again left measured position `(56, 33)` unchanged.
  Native edge resizing did change window dimensions through the same API, but
  this does not qualify title dragging. Keep the human drag check open; do not
  classify the unchanged position alone as a product defect.
- Invoking the native minimize control did not provide a distinguishable
  minimized state in subsequent app-bound AX/screenshot observations. This
  attempt does not establish minimize/restore behavior.
- The View menu exposes Actual Size, Zoom In and Zoom Out, with no exact-200%
  selection. The measured high-zoom run remains 207.36%; exact 200% is pending.
- Fresh startup encountered the same Node ABI 147 / Electron ABI 149 mismatch
  previously recorded. This build's `build:native` verification detected it,
  rebuilt `fs-ext` for Electron 44.6.0, verified the module, and continued to the
  running app without a manual repair. This observes the current repair path;
  it does not establish the historical root cause or every native-build case.
- The existing host `.zshrc` completion warning appeared again; the Shell
  prompt and marker command worked. No host configuration was changed.
- Windows/Linux chrome, spoken screen-reader announcements, exact 200%,
  minimize/restore, close lifecycle, full keyboard coverage and live
  reduced-motion attention transitions remain unaccepted. Keep #836 open.


## October 22 continuation

This agent-operated run adds live reduced-motion and inspector-keyboard evidence.
It does not complete #836 or establish human, screen-reader or release acceptance.

### Build and conditions

- Source: `e40889d7552d90c4c8d7bd3aad677f26fd3298c9`; no runtime source edits.
- Host: macOS 26.6.2, build 25G83, arm64; Electron 44.6.0;
  desktop dependency installation used pnpm 11.24.0.
- Owned checkout: `orkworks-shell-native-validation-836-oct22`; launched from
  `apps/desktop/` with `ORKWORKS_DEV_PORT=5573 pnpm dev`, using checkout-scoped
  settings. The observed renderer URL was `http://localhost:5573/`.
- Disposable Git workspace: `/private/tmp/orkworks-836-native-20261022`.
  One ordinary Shell session was created; no coding-agent harness was launched
  and no coding-tool integration was enabled.
- Read-only DevTools measurement: native outer size 1400 × 876, position
  `(56, 33)`, `devicePixelRatio=2` at 100% on the 2× display. DevTools was closed
  for ordinary shell screenshots and docked at the bottom for status measurement.
  Docked viewport dimensions are not breakpoint-acceptance evidence.
- Native AX and screenshots were inspected in the session, not retained in the
  repository. Reduce motion and VoiceOver both started off and were verified
  off again after their respective checks. VoiceOver Utility's caption-panel
  option was already enabled and was not changed.

### Observed results

| Conditions | Action and expected result | Actual result / disposition |
| --- | --- | --- |
| 100%, OS Reduce motion on | Run a bounded Shell loop producing one output line per second; retain Working meaning without the spinning status animation | The live row exposed Working. Read-only computed-style measurement returned `reduce: true`, animation name `none`, duration `1e-05s`, and accessible label `Working`. This establishes the sampled live Working indicator, not Needs You/Blocked/Done transitions or every motion cue. |
| Same workload, OS preference restored off | Original animation returns without losing its label | Measurement returned `reduce: false`, animation name `status-indicator-spin`, duration `1s`. System Settings separately showed Reduce motion off. |
| 1400 × 876, 100%, Details inspector | Shift+Tab from the Details heading reaches Inspector width; Home/End and arrows resize while retaining focus | Inspector width changed 320 → 280 with Home, 280 → 420 with End, 420 → 404 with Right, and 404 → 420 with Left. AX retained splitter focus and reported each pixel value. |
| Same inspector | Tab reaches Pin inspector, then Close inspector; Enter closes and restores the invoker | Focus reached both controls in that order. Enter removed the inspector and focused Details. This is a sampled keyboard path, not the complete tab-order gate. |
| 100%, Sessions sidebar visible | Separator exposes its current range and orientation | Read-only DOM inspection returned label `Sessions width`, orientation `vertical`, minimum 200, maximum 320, current value 240. This is semantic-property evidence, not a spoken announcement. |
| 100%, terminal owns input | Escape and Up reach a Shell `cat -v` process | Terminal output displayed `^[^[[A`. An initial attempt to keep Details beside it was invalidated by expected unpinned-inspector outside-click dismissal; inspection confirmed that dismissal happened when focusing the terminal, before Escape. This does not qualify the pinned-inspector or compact-page interaction. |
| 100%, native close and subsequent automation reactivation | Observe window reconstruction and retained terminal content | A new renderer appeared with no selected session and the same existing Shell row. Explicitly selecting it replayed the `836-motion-live-1` through `836-motion-live-30` output. Later the dev process exited with code 0, and automation relaunched Electron's default app without project arguments. This mixed sequence is not a controlled close/quit acceptance test. |

### Inconclusive checks and remaining gates

- A title-region drag left measured position `(56, 33)` unchanged. As in the
  earlier runs, the automation path does not qualify native title dragging.
  Keep a human drag check open; no product defect is established by this result.
- The minimize control did not yield a distinguishable minimized state through
  the app-bound observation path. Native minimize/restore remains unaccepted.
- Exact 200% was not established. DevTools' Electron isolated context returned
  `typeof require === "undefined"`; no native zoom API, CSS zoom, device
  emulation or source instrumentation was substituted for the required check.
  This run adds no narrow/high-zoom acceptance evidence.
- System Settings showed VoiceOver on during an attempted walkthrough and off
  after restoration. No audible output or readable caption panel was exposed
  through the available app-bound observations, so no spoken-announcement or
  screen-reader usability result is claimed. No reader-version qualification
  was completed. A human VoiceOver walkthrough remains required.
- The dev launch again detected Node ABI 147 versus Electron ABI 149 for
  `fs-ext`, rebuilt it automatically and verified the module before launch.
  The historical native-build root cause is not established here.
- The host's pre-existing missing `.zshrc` completion-file warning appeared.
  One read-only JavaScript measurement was accidentally sent to the disposable
  Shell during focus routing and produced a shell pattern error; it was rerun
  through a verified DevTools prompt. Neither observation is a product defect.
- Keep #836 open and its broad checkboxes unchanged. Pending work includes
  human title drag, minimize/restore and controlled close/quit, exact 200% and
  narrow layout, complete keyboard/saved-shortcut coverage, spoken screen-reader
  announcements, remaining live attention transitions, and Windows/Linux checks.


## October 23 continuation

This agent-operated run adds saved-shortcut, pinned-inspector input, and native
Quit/restart evidence. It does not complete the broader native chrome, keyboard,
screen-reader or release gates in #836.

### Build and conditions

- Source: `2fec992117c516671dfa8a93a70fafbc3dc6de1d`, including PR #977;
  no runtime source edits or test instrumentation.
- Host: macOS 26.6.2, build 25G83, arm64; Electron 44.6.0; desktop dependencies
  installed with pnpm 11.24.0.
- Owned checkout: `orkworks-shell-validation-836-oct23`; launched from
  `apps/desktop/` with `ORKWORKS_DEV_PORT=5673 pnpm dev`. The renderer URL was
  `http://localhost:5673/`; settings were scoped to this checkout/port.
- Disposable Git workspace: `/private/tmp/orkworks-836-native-20261023`.
  One ordinary Shell session was created. No coding-agent harness was launched
  and no coding-tool integration was enabled.
- Read-only DevTools measurement returned native outer size 1400 × 877,
  position `(56, 33)`, and `devicePixelRatio=2` at 100% on the 2× display.
  DevTools was closed for keyboard/inspector and replay screenshots. Its docked
  viewport dimensions are not breakpoint evidence.
- Native AX and screenshots were inspected in the session, not retained in the
  repository. No screen reader or OS accessibility setting was used or changed.

### Observed results

| Conditions | Action and expected result | Actual result / disposition |
| --- | --- | --- |
| 100%, Settings → Hotkeys | Capture a custom Details chord, save it, and use the saved native command | Detail Panel changed from `CmdOrCtrl+Shift+D` to `CmdOrCtrl+Shift+I`. Capture ended with that value and enabled Save; Save displayed Saved. After closing Settings and dismissing the no-active-tools reminder, the custom chord toggled Details. Closing returned AX focus to the Details button. This is one custom-command sample, not complete shortcut/conflict coverage. |
| 100%, pinned Details beside a live Shell | Escape and Up go to terminal input without closing pinned Details | After pinning Details, focused Terminal input ran `cat -v`. Escape, Up and Return produced visible `^[^[[A` output; pinned Details remained visible and AX retained terminal-input focus. Control+C ended the bounded input check. |
| 100%, pinned Details heading focused | Escape closes the inspector and restores its invoker | Reopened Details through the saved chord; AX focused its heading. Escape removed the inspector and focused Details. This complements terminal-owned Escape above. |
| 100%, live Shell, native Quit | Quit the owned dev app without an automation-triggered relaunch | Command+Q ended the tracked `pnpm dev` process with exit code 0. No subsequent app observation was made until an explicit new dev launch. This qualifies this Quit path, not red-button close, minimize/restore or other platforms. |
| Same source, explicit restart with port 5673 | Saved shortcut persists; ended history remains inspectable without resume | Explicitly reopened the disposable workspace. Initially no session was selected. Selected the existing Shell row, then the custom chord opened Details and focused its heading. Details showed ENDED / Closed with unsupported resume routes; the screenshot retained `836-oct23-before-keyboard` and the `cat -v` output. No new session or resume was requested. |
| After restart inspection | Stop the owned app | Command+Q again ended the tracked dev process with exit code 0. |

### Diagnostics and limits

- Fresh startup again detected the `fs-ext` ABI 147/149 mismatch, rebuilt it
  automatically for Electron 44.6.0, verified it, and launched. The restart
  verified the module without another repair. Existing build warnings do not
  establish a new native-build defect.
- Each collected launch log included a `get-backend-url` handler error,
  `Backend generation has not started`. The log chunk had no timing information
  sufficient to attribute it to startup or shutdown. Workspace connection,
  session/history inspection and Quit still completed. No root cause or fix is
  claimed by this run.
- The host's existing missing `.zshrc` completion-file warning remained visible;
  the Shell marker and input check worked. No host configuration was changed.
- Native folder-picker input needed a coordinate click before typed text took
  effect; this is automation-path evidence, not a demonstrated product defect.
- Keep #836 open and its broad checkboxes unchanged. Exact 200% zoom, human
  title dragging/minimize/restore/red-button close, spoken screen-reader output,
  remaining keyboard/modal/shortcut variants, remaining live attention motion,
  and Windows/Linux qualification are still pending. The successful 100% Quit
  path above does not complete the native chrome checkbox.

## November 30 Actions walkthrough with macOS Reduce Motion

The renderer came from commit `ca5d86e0ef968a9bb13cf3a62d8918e2062614d5`
and ran in Electron 45.4.1 on macOS 26.6.2 (25G83), arm64. The disposable
fixture used the production shell and styles, a synthetic Working session,
and a separate unread session needing attention. It drove keyboard input
through Electron. The run changed Reduce Motion through System Settings
and read the renderer's media query without emulation.

| macOS Reduce Motion | Renderer and Working spinner | Actions and keyboard |
| --- | --- | --- |
| Off at baseline | The media query was false. The Working icon ran one repeating animation with a one-second duration. | Passed at both viewport widths. |
| On | The media query was true. The Working icon stayed visible with animation name `none` and zero active animations. | Passed at both viewport widths. |
| Off after restoration | System Settings showed Off again. The media query was false and the same animation resumed. | Passed again at both viewport widths. |

At 100% zoom, the 1280 × 700 CSS-pixel viewport opened Actions in the inspector
and the 640 × 700 viewport opened it as the central utility. In all six
combinations, the visible session attention count was 1. Tab moved from Actions
to Show next action. Space opened Actions and focused the session needing
attention. Escape closed Actions and restored focus to Show next action.
The active session stayed selected and the mock terminal received zero input.
The visible status icons exposed the labels `Working` and `Unread: Needs you`
in the wide viewport in all three preference states.

This covers the sampled Actions path and status cues with the host preference.
Physical-keyboard and screen-reader use, live attention state transitions, and
the remaining native walkthroughs are tracked in #836.

## November 30 macOS native Close at 200% zoom

The renderer came from commit `aa01c09e4abf63f37e7ae9a157252bb2ae929364`
and ran in Electron 45.4.1 on macOS 26.6.2 (25G83), arm64. A disposable
window used the production macOS `hiddenInset` chrome, a synthetic selected
session, and a mock terminal connection. Electron reported 200% zoom and
1000 × 600 logical content pixels. The renderer measured a 500 × 300
CSS-pixel viewport in compact mode with Terminal visible.

Native accessibility automation clicked the red Close button. The fixture
recorded `close`, `closed`, and `window-all-closed` in that order. The window
was destroyed and the same process remained alive with zero windows for
the two-second observation interval. The fixture then exited successfully
through its test shutdown.

This covers the red-button close path in the sampled macOS fixture.
The minimize and restore walkthrough follows below.

## November 30 macOS native Minimize and restore at 200% zoom

The fixture used the same renderer commit
`aa01c09e4abf63f37e7ae9a157252bb2ae929364`, Electron 45.4.1, and macOS
26.6.2 (25G83), arm64, as the Close check. The production macOS
`hiddenInset` chrome surrounded a synthetic session and mock terminal.
The window had 1000 × 600 logical content pixels, with a compact
500 × 300 CSS-pixel viewport at 200% zoom.

Clicking the native yellow Minimize button hid the window. The fixture
confirmed it was minimized when it sent a second output marker to the
terminal. Opening the already-running app from Finder restored the original
window in the same process. The viewport, selected session, xterm instance,
and single mock connection were preserved. Both output markers were visible
in the terminal buffer after restoration.

The first run recorded one unexpected terminal input during the walkthrough.
Its source was undetermined. The repeat opened the fixture folder in Finder
before launching the fixture, then used the native Minimize button and
Finder's accessibility Open action. The repeat recorded zero renderer
keydown events, zero terminal input and zero selection changes, and passed.

This samples restoration of a minimized window through Finder. Dock restoration
remains open under #836.


## November 30 macOS close and reopen with a live Shell

The desktop and sidecar were built from commit
`fe70d7cb2c2dec203b9615fd656a92147ad8345d` and ran on macOS 26.6.2
(25G83), arm64, with Electron 45.4.1. The test used an isolated profile,
workspace and data directory. A fixture-only override of the sidecar's home
directory lookup kept metadata and startup cleanup in that directory. The
ordinary Shell used a real PTY. Both windows ran at 100% zoom, with content
areas of 1400 × 868 before Close and 1400 × 870 after reopening.

| Step | Observed result |
| --- | --- |
| Close the last window with the native red button | Electron destroyed the window and kept the app running. The same Shell PID emitted the second marker while there were zero windows, and the sidecar retained it. |
| Open the already-running app from Finder | The same Electron process created a new window. Its backend listed the same session ID as alive at the same endpoint. |
| Select the existing Shell in the new window | The terminal displayed both the original marker and the marker produced while the window was closed. A new command printed a third marker with the same Shell PID. |
| Exit the disposable Shell and quit OrkWorks | The fixture exited with status zero. |

This samples live session continuity across closing and reopening the last
window within one app and sidecar lifetime.


## November 30 macOS native green button fullscreen at 200% zoom

The disposable app ran on macOS 27.2.1 (26B131), arm64, with Electron
45.4.1. It reused the desktop and sidecar built from commit
`fe70d7cb2c2dec203b9615fd656a92147ad8345d` and the fixture-only data
directory override from the close and reopen walkthrough. The check selected
the ordinary Shell before setting the window to 200% zoom.

Clicking the native green button entered fullscreen. The viewport moved from
500 × 300 to 756 × 474 CSS pixels. Control–Command–F exited fullscreen and
restored the original 1000 × 600 logical content area and 500 × 300 CSS-pixel
viewport. Electron reported zoom factor 2 at all three checkpoints. All
three had a compact layout with the Terminal visible. The bounds of Sessions,
Actions, Show next action and Details fit inside each viewport.

The same Electron window, xterm element and live Shell session survived both
transitions. The terminal displayed its original marker at each checkpoint.
After return, a new command printed a second marker from the same Shell PID.
The disposable Shell and app exited cleanly.


## November 30 macOS native Zoom and edge-drag comparison at 200%

Tested on macOS 27.2.1 (26B131), arm64, with Electron 45.4.1 and the
OrkWorks build from `fe70d7cb2c2dec203b9615fd656a92147ad8345d`. The
OrkWorks fixture used the same data directory override and real Shell PTY
as the earlier fullscreen check.

The edge-drag comparison started both OrkWorks and a stock framed Electron
window at the same 1000 × 600 outer size and screen position. At 200% text
zoom, the same inward right-edge and bottom-edge drags emitted resize
completion events in both windows. Both windows retained their original
bounds. The stock window expanded and returned through its native
Zoom action. Pointer-edge resizing at exact 200% remains open under #836.

The OrkWorks Zoom walkthrough started at the 900 × 500 native minimum
and used the green control's **zoom the window** accessibility action.
The first invocation expanded the window to 1512 × 870. The second returned
it to its original bounds. Text zoom stayed at 200% and the compact
viewport changed from 450 × 250 to 756 × 435 CSS pixels and back.
Sessions, Actions, Show next action and Details were within the viewport
and passed pointer hit testing at their centers at each size.

The same window, xterm element and live Shell session survived both
resizes. The original output marker stayed visible. A new command after
return printed a second marker from the same Shell PID. The fixture
exited cleanly.


## November 30 macOS saved Jump to Session shortcut at 200%

The desktop and sidecar were built from
`82e4ffb4abd53dbad7fbe03333636e24dbd1398a` and ran on macOS
27.2.1 (26B131), arm64, with Electron 45.4.1. The fixture used two live Shell
PTYs in a disposable workspace and the same isolated data-directory override
as the window-reopen walkthrough. It saved Command–Shift–J through the normal
settings IPC in the disposable profile, read it back, and verified the native
View menu accelerator. The 900 × 500 logical window exposed a 450 × 250
CSS-pixel viewport at 200% zoom.

- Command–Shift–J opened the picker within the viewport and focused Search
  sessions. Tab moved to Close, and the next Tab returned to search. Arrow
  Down changed the highlighted result while the original session stayed
  selected.
- Searching for the short ID in the second Shell's generated title filtered
  to one result. Escape closed the picker and restored focus to the original
  terminal input. Its output was still visible.
- Opening and filtering again, then pressing Enter, selected the matching
  session and focused its terminal input. Both sessions stayed alive.
  WebSocket observation counted zero terminal input frames from either picker
  interaction. A deliberate command after selection ran in the second Shell,
  with a different PID from the first. The fixture quit cleanly.


## November 30 macOS Jump to Session opens an ended Shell's history

The desktop and sidecar were built from commit
`c85e5433a56e856b0cd29d6ceee6a3df2c892b74` and ran on macOS
27.2.1 (26B131), arm64, with Electron 45.4.1. The fixture used a disposable
Git workspace on branch `fixture-history` and the same isolated data-directory
override as the window-reopen walkthrough. One Shell stayed live. The other
printed a marker and exited before the picker check.

At 200% zoom, the 900 × 500 window exposed a 450 × 250 CSS-pixel viewport.
Command–P opened the native modal within the viewport and focused Search
sessions. The query `Omega fixture-history` combined a word from the ended
Shell's title with its branch. The only result displayed the title, Ended
status and branch.

Enter closed the picker, focused the selected session heading, and displayed
the marker in Saved terminal output. The replay showed its recorded
144 × 42 terminal size. The renderer fetched the output and issued zero
resume requests, opened zero new terminal WebSockets and sent zero terminal
input frames during selection. The selected Shell stayed ended and the
other Shell stayed alive. The fixture quit cleanly.


## November 30 macOS Jump to Session dismissal at 200% zoom

The desktop and sidecar used commit
`c85e5433a56e856b0cd29d6ceee6a3df2c892b74`, Electron 45.4.1, and macOS
27.2.1 (26B131), arm64. The fixture used a disposable Git workspace and the
same isolated data-directory override as the window-reopen walkthrough.
Two real Shells stayed live, with the selected Shell attached to the terminal.

At 200% zoom, the 900 × 500 window exposed a 450 × 250 CSS-pixel viewport in
compact mode. Command–P opened the native modal with two results and focused
Search sessions. Tab and Shift–Tab each cycled from Search sessions to Close
and back. A query with no matches displayed “No matching sessions.” Pressing
Return in the search field kept the dialog open and the selected Shell in place.

Escape restored focus to the original terminal input. Opening the dialog again,
tabbing to Close and pressing Return restored focus to the same input. The
selected Shell kept its original terminal connection. The second Shell stayed
unattached, and neither terminal received input frames during either dialog
interaction. A command entered afterward ran in the original shell process.
The fixture quit cleanly.


## November 30 Windows title bar and application menu at 200% zoom

Tested on Windows build 26300, x64, with Electron 45.4.1. The development build
used a fresh profile and opened on the workspace picker. At 200% zoom, a
1400 × 900 window exposed a 700 × 450 CSS pixel viewport and reserved 68 CSS
pixels for the native controls. Maximize, Restore, and Close worked. Alt+Space
opened the Windows system menu. Its Size command reduced the window width to
1389 pixels, retaining the overlay and its reserved area.

Before the fix, bare Alt left the application menu hidden at 100% and 200%. A
stock Electron window with a standard frame showed the menu on Alt. A stock
window with the matching overlay reproduced the failure. Electron 45.4.1
[registers accelerators and skips creating a menu bar for frameless windows](https://github.com/electron/electron/blob/v45.4.1/shell/browser/ui/views/root_view.cc#L38-L57).

In the patched development build, bare Alt opened the existing OrkWorks
application menu on launch at 200%. The keyboard selected View → Actual Size
and returned the renderer to measured 100% zoom. Alt+Space still opened the
Windows system menu. The focused tests cover menu suppression during shortcut
capture, loss of focus, duplicate Windows messages, and other window commands.

Pointer dragging and edge resizing remain open under [#836](https://github.com/Rambolarsen/orkworks/issues/836).
Automated title dragging also failed in a stock framed control. Windows
recognized that control's title bar hit, but the move loop did not start.


### Windows keyboard move, minimize and restore

The follow-up used source
[3b3992ed](https://github.com/Rambolarsen/orkworks/commit/3b3992eda8ce530daab954db4d3b67ad394cf4d3)
on Windows build 26300 x64 with Electron 45.4.1. The isolated development
profile opened on the workspace picker. Display scaling was 100%. The window
started at 1200 × 700, with a 600 × 350 CSS pixel viewport at 200% zoom and
68 CSS pixels reserved for the native controls.

- **Keyboard Move:** Alt+Space opened the Windows system menu. Selecting Move,
  pressing Right and then Enter changed the window's position. Electron recorded
  entry to and exit from the native move loop. The window size, renderer zoom,
  and control clearance stayed the same.
- **Minimize and restore:** Alt+Space then N minimized the window. Activating
  the same window through Windows Computer Use restored its original position,
  size, zoom, and control clearance. The workspace picker and native Minimize
  button returned in the accessibility tree.

The walkthrough used automated keyboard input and window activation. A direct
click on the Minimize caption button was inconclusive because the automation
tool did not supply usable click coordinates. Physical title bar dragging
and edge resizing remain open under #836.

## November 30 Windows pointer drag on isolated picker

The desktop and sidecar were built from `3e4c3c929976beba98abb75e1b6b9b4adde101a9`
in an owned sibling checkout with Node 22.22.2 and Electron 45.4.1. The host
reported Windows build 26300.9974, x64. A fresh development profile on port
5286 opened the workspace picker; no workspace, coding tool or live terminal
was opened. Another OrkWorks window on port 5173 was left untouched.

Windows Computer Use captured the isolated window at screen origin
`(1019, 246)` with a `1402 x 901` screenshot. One injected pointer drag
from title-bar point `(650, 19)` to `(450, 90)` moved the captured window to
`(819, 317)`, exactly 200 pixels left and 71 pixels down, while its captured
size remained `1402 x 901`. The picker and native caption controls remained
visible. This is positive native pointer-input evidence for the title-bar hit
area at the fresh profile's default zoom; renderer zoom was not measured.

A right-edge drag from `(1400, 400)` to `(1200, 400)` and a left-edge drag
from `(2, 450)` to `(152, 450)` each left the captured origin and size
unchanged. These attempts are inconclusive for edge resizing: the automation
may not have entered the native resize hit area. A bottom-edge attempt was
interrupted by detected user input before an action result; no resize outcome
is attributed to it. The isolated development process was stopped and its
window disappeared. The 200% zoom, human pointer and live-terminal resize
walkthroughs remain open under #836.

## November 30 Windows pointer resize at enlarged zoom

The desktop and sidecar were built from `843415ce573bf344182489e00bdf24ec67b850ab`
in an owned sibling checkout with Node 22.22.2 and Electron 45.4.1. The host
reported Windows build 26300.9974, x64. An isolated development profile on
port 5294 opened only the workspace picker; no workspace, coding tool, or live
terminal was opened. The separate OrkWorks window on port 5173 was untouched.

At the fresh profile's default zoom, Windows Computer Use captured the window
at screen origin `(1019, 246)` with a `1402 x 901` screenshot. A drag from the
outermost bottom pixel `(700, 900)` to `(700, 720)` reduced its captured height
to 721 pixels. A drag from the outermost right pixel `(1401, 360)` to
`(1211, 360)` reduced its captured width to 1212 pixels. The origin stayed
fixed. This identifies the resize hit area missed by the earlier inset-edge
attempts.

The native View menu and its Zoom In accelerator were used for eight Zoom In
actions. The picker's captured width grew by approximately 2.07 times, but
the renderer zoom factor was not directly measured in this run. At that zoom,
dragging the outermost right pixel from `(1211, 360)` to `(900, 360)` reduced
the captured width from 1212 to 902 pixels. Dragging the outermost bottom
pixel from `(450, 720)` to `(450, 490)` reduced the captured height from 721
to 501 pixels. The origin stayed fixed at `(1019, 246)`. The resulting capture
was `902 x 501`, consistent with the window's 900 x 500 minimum plus its
captured border.

At the narrow size, a title-bar drag from `(500, 40)` to `(390, 110)` moved
the window origin to `(909, 316)`, exactly 110 pixels left and 70 pixels down,
without changing its size. The native Minimize button minimized the window;
activating it restored the `902 x 501` picker with its caption controls.
The native Maximize button expanded it to a `3440 x 1392` capture; the Restore
button returned it to `902 x 501`. The picker and native caption controls
remained present in the accessibility tree after each restore. The isolated
development process was then stopped and port 5294 no longer listened.

These injected pointer actions support native move and resize behavior at an
enlarged zoom. Exact 200% zoom, human pointer operation, and live-terminal
resize behavior remain unverified under [#836](https://github.com/Rambolarsen/orkworks/issues/836).

## November 30 Windows shell checks at measured zoom

The source was [a4e1ad59](https://github.com/Rambolarsen/orkworks/commit/a4e1ad59a7af2bf4b59e0f65bbe8b2f073ba5c2f)
on Windows build 26300 x64 with Electron 45.4.1. The native chrome check
used the source-built picker and a disposable profile. Shell checks used the
real renderer, sample sessions, and a simulated terminal connection.

- **Native chrome.** At exact 200%, the 900 × 580 picker exposed a
  450 × 290 CSS-pixel viewport with 68 CSS pixels reserved for the native
  buttons. The divider spanned the header, Close worked, and a top-edge
  pointer drag reduced the window height to 534 pixels. Right-clicking the
  caption at 100% opened the Windows system menu. In this run, injected
  caption drags left the window in place at 100% and 200%. The same drag
  also left a minimal Electron overlay window in place at 100%.
- **Watermark.** Comparing captures with the actual SVG enabled and
  disabled showed painted watermark pixels in the picker at 200% and in
  the main view and active terminal at 100% and 200%. The same asset and
  4.5% opacity applied to all three surfaces.
- **Keyboard navigation.** At 200% in the 900 × 580 window, Up and Down
  changed the session selection while focus stayed on the named Sessions
  list. Chromium exposed the current row button as pressed. Enter focused
  Terminal input, Space opened Details from its toolbar button, Tab reached
  Back to Terminal, and Escape restored the Details button and the same
  terminal. The navigation sent zero terminal input.
- **Separators.** At 100% with a 1280 × 700 viewport, the Sessions and
  Inspector width separators retained focus while the arrow keys moved the
  widths in 16-pixel steps. Home and End reached 200 and 320 pixels for
  Sessions and 280 and 420 pixels for the Inspector. Their accessible
  values agreed with the rendered widths.
- **Native View menu.** With Details open at 200%, bare Alt opened the
  production Windows menu. Selecting View → Actual Size restored the wide
  1280 × 700 CSS-pixel viewport with the native window bounds unchanged.
  Details moved to the Inspector and kept heading focus. The same xterm
  instance and simulated connection retained output delivered while
  Terminal was hidden.
- **Reduced motion.** Emulating the preference in Chromium stopped the
  Working indicator's rotation while retaining its icon and accessible
  name. At 200%, Show next action focused the session needing attention.
  Escape restored toolbar focus and sent zero terminal input.

Human pointer operation, the Windows system reduced-motion preference, and
spoken screen-reader output remain open under
[#836](https://github.com/Rambolarsen/orkworks/issues/836). See the live Shell
sample below for a Windows edge resize.

## December 1 Windows live Shell edge resize at 200%

The desktop and sidecar came from [a4e1ad59](https://github.com/Rambolarsen/orkworks/commit/a4e1ad59a7af2bf4b59e0f65bbe8b2f073ba5c2f)
on Windows build 26300 x64 with Electron 45.4.1. The test used a disposable
Electron profile and workspace. A fixture-only home directory override kept
the sidecar's files separate. The Shell used a real Windows pseudoterminal.

At exactly 200%, an injected drag from the outer right edge narrowed the
window from 1280 × 700 to 1040 × 700. Windows entered and exited its native
resize loop. The left edge stayed fixed, and the CSS-pixel viewport narrowed
from 640 × 350 to 520 × 350. The terminal sent a resize from 88 × 24 to
80 × 24 columns and rows.

The same Shell session and terminal connection stayed active and delivered
new output after the drag. Details then covered Terminal. The Shell produced a
marker while hidden, and the returned Terminal displayed that marker and the
earlier post-resize output. The disposable Shell and sidecar then exited.

This sample covers native edge resizing with injected pointer input and a
live Shell. Human pointer operation remains open under
[#836](https://github.com/Rambolarsen/orkworks/issues/836).

## December 1 macOS keyboard traversal in wide and compact layouts

Tested the desktop and sidecar from
[4a6b0da9](https://github.com/Rambolarsen/orkworks/commit/4a6b0da9d2526c1d6dc17a3d6dd57e82653e20a4)
on macOS 27.2.1 (26B131), arm64, with Electron 45.4.1. Native automation
sent keystrokes and inspected accessibility focus and screenshots. The
isolated development profile used a disposable Git workspace and one live
Shell. Developer tools were closed. The window started in the wide layout.
The native View menu's Zoom In command moved it to the compact layout.

- **Wide.** Command–Shift–S focused the Sessions list. Tab moved through
  Settings, the Sessions width splitter, and the session header controls
  to Details. The Details button showed a visible outline. Return opened
  the inspector and focused its heading while Sessions and Terminal
  remained visible. Tab reached Pin inspector, Close inspector, Favorite,
  Changes, Activity, Design & plan, and Session info, then continued into
  workspace navigation. In a repeat from the Details heading, Escape
  closed the inspector and returned focus to the Details button.
- **Compact.** Command–Shift–S opened Sessions in the central area and
  focused its list. Tab moved through Settings, workspace navigation,
  Back to Terminal, and the session-state filter before returning to the
  list. Return opened the same Shell and focused Terminal input.
  Command–Shift–D from Terminal opened Details in the central area and
  focused the Details heading. Tab reached the selected Details control
  and then Back to Terminal, which showed a visible outline. Escape from
  that button closed Details and restored focus to Terminal input.
- **Live terminal input.** Command–Shift–T focused Terminal in both
  layouts. Escape, Left Arrow, and Tab kept focus there. A raw-mode
  process in the Shell recorded `1b 1b 5b 44 09 77` in wide layout
  and `1b 1b 5b 44 09 63` in compact layout. These are Escape, Left
  Arrow, Tab, and a printable marker (`w` or `c`). The capture stayed
  active during the Sessions and Details checks and recorded no
  additional bytes from their navigation or dismissal.

The physical-keyboard and spoken VoiceOver walkthroughs remain open under
[#836](https://github.com/Rambolarsen/orkworks/issues/836).

## December 1 Windows live Shell Move and Actual Size at 200%

The desktop and sidecar came from [a4e1ad59](https://github.com/Rambolarsen/orkworks/commit/a4e1ad59a7af2bf4b59e0f65bbe8b2f073ba5c2f)
on Windows build 26300.9974 x64 with Electron 45.4.1. The runs used separate
disposable profiles and workspaces, with the fixture-only sidecar home
directory override from the edge resize sample. Each used a real Windows
pseudoterminal and one terminal connection.

- **Native keyboard Move.** At exactly 200%, Alt+Space, Move, Right twice,
  Down and Enter moved the 1280 × 700 window 22 pixels right and 11 down.
  Windows entered and exited the native move loop. The 640 × 350 CSS-pixel
  viewport and 88 × 24 terminal size did not change. The same Shell session
  and connection delivered a post-move marker. In a separate live run,
  direct injected title-bar drags left the window in place, while a caption
  right-click opened the Windows system menu.
- **View → Actual Size.** At 200%, Details covered Terminal in the compact
  layout. The Shell produced output while Terminal was hidden. Bare Alt
  opened the production menu, and View → Actual Size restored 100% with
  the native bounds unchanged. In the wide 1280 × 700 CSS-pixel viewport,
  Details moved into the Inspector and kept heading focus. The original
  Shell session became visible with the hidden marker and a post-reset
  marker. Its single connection stayed active and its size changed from
  88 × 24 to 144 × 33.

Both disposable Shells and their sidecars exited cleanly. These samples
establish native keyboard Move and zoom behavior for the recorded build;
they do not complete the human pointer or spoken screen-reader walkthrough
under [#836](https://github.com/Rambolarsen/orkworks/issues/836).

### Windows Shell working-directory follow-up

During the zoom run, the native command prompt rejected the canonical
local-drive workspace path and started in `C:\Windows`.
[#2627](https://github.com/Rambolarsen/orkworks/issues/2627) recorded the
defect, and [#2629](https://github.com/Rambolarsen/orkworks/pull/2629)
corrected the Windows command prompt launch path.

For an independent retest, the exact landed Windows working-directory
module from [b82f1af7](https://github.com/Rambolarsen/orkworks/commit/b82f1af774c858583d978e79520e236c83854884)
replaced that module in the original a4e1ad59 sidecar fixture. This was
not a full build of b82f1af7. With a disposable workspace name containing
spaces and an ampersand, native `cd` output matched the selected workspace
and the startup fallback warning was absent. Saved session metadata
retained the canonical workspace and cwd paths. The Shell and sidecar
exited cleanly.

## December 13 macOS Jump to Session keyboard and search scope

Source `d74d12570b85e1d54465ded33e78378fe88e38c7` includes the shortened
scope copy from [#3356](https://github.com/Rambolarsen/orkworks/pull/3356).
The visible Electron 45.5.0 fixture ran on macOS 27.2.1 (26B131) arm64 with
a disposable profile, two synthetic sessions and a mock terminal connection.
The 1000 × 570 logical content area measured 500 × 285 CSS pixels at exactly
200% zoom. The fixture focused Terminal and opened Jump to Session through
the shell command. The following keys were sent through macOS computer-use
automation and reached the renderer as trusted events.

- On open, the shortened guidance fit on one line. The macOS accessibility
  snapshot exposed the state, the guidance, and the Search sessions combo
  box. Chromium's accessibility tree reported Search sessions as focused
  and exposed the complete description, including the instruction to change
  State in Sessions to search archives.
- Down moved the active option while focus stayed on Search sessions.
  Tab cycled from Search sessions to Close and back. Shift–Tab moved
  from Search sessions to Close. Escape from Close dismissed the dialog and
  restored Terminal input by keyup. The session stayed selected with zero
  selection events and zero terminal input.
- In the first keyboard run, the macOS accessibility snapshot continued
  showing the picker after the renderer recorded dismissal. In the repeat,
  both the refreshed macOS snapshot and Chromium's accessibility tree showed
  a focused Terminal input and the picker was absent. The cause of the first
  snapshot discrepancy remains undetermined.

The disposable windows closed successfully. Physical-keyboard input and
spoken VoiceOver announcements remain pending on
[#836](https://github.com/Rambolarsen/orkworks/issues/836).

### Archived search and saved output

A separate run used source `069fae513efde0db081b5aebc3b093b75d00e7cb`,
macOS 27.2.1 (26B131) arm64 and Electron 45.5.0. The disposable fixture ran
the application renderer with one unarchived session, one archived session
and mock terminal and history transports. At exactly 200% zoom, 1000 × 570
logical content pixels measured 500 × 285 CSS pixels.

- The fixture's native View menu opened Jump to Session and Sessions.
  The initial picker showed **All unarchived**, the archive guidance and
  only the unarchived session. Escape dismissed it.
- With the Sessions list focused, Shift–Tab reached the **Session state**
  pop-up. Typing `ar` selected **Archived**. Three more Shift–Tab presses
  reached the **Jump to Session** button, and Space opened it. The macOS
  accessibility tree exposed the new State value and the Archived result.
- Searching for the unarchived session returned no matches in Archived.
  Searching for the archived session and pressing Return opened **Saved
  terminal output**, displayed the saved marker at the recorded 80 × 24 size,
  and left focus on the selected session's heading. The fixture recorded
  one saved-output request, zero new terminal connections, zero resume or
  session-creation requests, and zero terminal input in the repeat.

The State change and picker actions used macOS computer-use keyboard input.
The initial View menu actions used accessibility activation. Exploratory
shortcut probes sent input to the mock terminal without activating those
fixture menu items. The repeat used a fresh profile and exercised the
keyboard path from Sessions through archived replay.
