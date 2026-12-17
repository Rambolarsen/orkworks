import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import type { SessionInfo } from "../src/api.ts";
import {
  needsAttention,
  sessionAttentionStatus,
} from "../src/sessionSort.ts";

test("Details follows the visible subject without selecting a session", () => {
  const shell = readFileSync(new URL("../src/components/ApplicationShell.tsx", import.meta.url), "utf8");
  const detail = readFileSync(new URL("../src/components/SessionDetailPanel.tsx", import.meta.url), "utf8");

  assert.match(shell, /visibleSubject/);
  assert.match(detail, /visibleSessionId/);
  assert.doesNotMatch(detail, /onSelectSession/);
});

test("TerminalPanel uses read-only replay only for dead sessions", () => {
  const source = readFileSync(new URL("../src/components/TerminalPanel.tsx", import.meta.url), "utf8");

  assert.match(source, /<HistoricalTerminal sessionId=\{session\.id\} onSelectPlan=\{onSelectPlan\} \/>/);
  assert.match(source, /<CenterPanel[\s\S]*?backendStatus=\{backendStatus\}[\s\S]*?sessionId=\{session\.id\}[\s\S]*?\/>/);
});

test("HistoricalTerminal loads output without opening an interactive terminal transport", () => {
  const source = readFileSync(new URL("../src/components/HistoricalTerminal.tsx", import.meta.url), "utf8");

  assert.match(source, /getTerminalOutput\(baseUrl, sessionId(?:,|\))/);
  assert.match(source, /loadTerminalReplay/);
  assert.doesNotMatch(source, /WebSocket/);
  assert.doesNotMatch(source, /ensureTerminal/);
});

test("HistoricalTerminal labels only the current successful fixed-grid replay", () => {
  const source = readFileSync(new URL("../src/components/HistoricalTerminal.tsx", import.meta.url), "utf8");

  assert.match(source, /Recorded at \{replay\.size\.cols\} × \{replay\.size\.rows\}/);
  assert.match(source, /replay\.sessionId === sessionId && replay\.state === "loaded" && replay\.size/);
  assert.match(source, /setReplay\(\{ sessionId, state: result, size: result === "loaded" \? loadedSize : null \}\)/);
  assert.match(source, /<div className="terminal-shell">\s*\{replay\.sessionId/);
  // The cue inserts on the loading→loaded transition. Without `key="terminal"`, React
  // reconciles positionally and repurposes the terminal-container DOM node as the cue,
  // dropping the imperatively-mounted xterm output. Pin this regression.
  assert.match(source, /<div key="terminal" ref=\{containerRef\}/);
  assert.match(source, /<div key="cue" className="historical-terminal-size"/);
});



test("ReviewPanel renders plan content as Markdown rather than raw preformatted text", () => {
  const source = readFileSync(new URL("../src/components/ReviewPanel.tsx", import.meta.url), "utf8");

  assert.match(source, /import ReactMarkdown, \{ type Components \} from "react-markdown"/);
  assert.match(source, /<ReactMarkdown remarkPlugins=\{\[remarkGfm\]\} components=\{markdownComponents\}>\{normalizeMarkdownLinkDestinations\(content\)\}<\/ReactMarkdown>/);
  assert.doesNotMatch(source, /<pre className="review-plan-content">\{content\}<\/pre>/);
});

test("ReviewPanel routes Markdown links through the safe external-link bridge instead of letting them navigate the renderer", () => {
  // Regression: a plan/spec doc's relative link (e.g. to another spec file)
  // rendered as an ordinary <a href> would otherwise be same-origin in dev
  // and pass electron/externalLinks.ts's will-navigate allow-check,
  // replacing the whole app window instead of doing nothing.
  const source = readFileSync(new URL("../src/components/ReviewPanel.tsx", import.meta.url), "utf8");

  assert.match(source, /if \(href\?\.startsWith\("#"\)\) return <a href=\{href\}>\{children\}<\/a>;/);
  assert.match(source, /event\.preventDefault\(\);/);
  assert.match(source, /window\.orkworks\.openExternalLink\(href\)/);
  assert.match(source, /const markdownComponents: Components = \{ a: ReviewLink \};/);
});

test("ReviewPanel normalizes multiline Markdown link destinations before rendering", () => {
  const source = readFileSync(new URL("../src/components/ReviewPanel.tsx", import.meta.url), "utf8");

  assert.match(source, /import \{ normalizeMarkdownLinkDestinations \} from "\.\.\/markdownLinks"/);
  assert.match(source, /normalizeMarkdownLinkDestinations\(content\)/);
});



test("tokens.css defines the substrate scale (color / space / state)", () => {
  const source = readFileSync(new URL("../src/styles/tokens.css", import.meta.url), "utf8");

  for (const tok of [
    "--surface-0", "--surface-1", "--surface-2",
    "--text-primary", "--text-muted", "--text-faint",
    "--state-ok", "--state-warn", "--state-error", "--state-info",
    "--attention-needs-you", "--attention-blocked", "--attention-done", "--attention-working", "--attention-failed", "--attention-idle",
    "--space-1", "--space-6",
    "--text-xs", "--text-xl",
    "--accent-focus",
  ]) {
    assert.match(source, new RegExp(`${tok}\\s*:`));
  }
});

test("global :focus-visible ring is defined and .session-list does not suppress outline", () => {
  const source = readFileSync(new URL("../src/App.css", import.meta.url), "utf8");

  assert.match(source, /:focus-visible\s*\{[^}]*outline:\s*2px\s+solid\s+var\(--accent-focus\)/);
  assert.doesNotMatch(source, /\.session-list[^}]*outline:\s*none/);
});

test("settings modal layout keeps a stable top anchor, scales with the viewport, and bounds scrolling", () => {
  const source = readFileSync(new URL("../src/App.css", import.meta.url), "utf8");
  const backdrop = source.match(/\.settings-backdrop\s*\{([^}]*)\}/)?.[1] ?? "";
  const modal = source.match(/\.settings-modal\s*\{([^}]*)\}/)?.[1] ?? "";
  const nav = source.match(/\.settings-nav\s*\{([^}]*)\}/)?.[1] ?? "";
  const content = source.match(/\.settings-content\s*\{([^}]*)\}/)?.[1] ?? "";

  assert.match(backdrop, /display:\s*flex/);
  assert.match(backdrop, /align-items:\s*flex-start/);
  assert.match(backdrop, /justify-content:\s*center/);
  assert.match(backdrop, /padding-top:\s*48px/);
  assert.match(modal, /width:\s*min\(clamp\(680px,\s*72vw,\s*960px\),\s*calc\(100vw - 32px\)\)/);
  assert.match(modal, /height:\s*min\(clamp\(540px,\s*76vh,\s*800px\),\s*calc\(100vh - 72px\)\)/);
  assert.match(modal, /max-height:\s*min\(calc\(100vh - 72px\),\s*86vh\)/);
  assert.match(modal, /overflow:\s*hidden/);
  assert.match(nav, /width:\s*clamp\(168px,\s*22%,\s*220px\)/);
  assert.match(content, /min-width:\s*0/);
  assert.match(content, /overflow-y:\s*auto/);
  assert.match(source, /@media\s*\(max-width:\s*640px\)\s*\{[\s\S]*?\.settings-body\s*\{[^}]*flex-direction:\s*column/);
});

test("modals and dialogs share overlay tokens, interactive hover/focus states, and viewport bounds", () => {
  const source = readFileSync(new URL("../src/App.css", import.meta.url), "utf8");
  const settingsHeaders = source.match(/\.settings-modal-header\s*\{/g) ?? [];
  const settingsClose = source.match(/\.settings-icon-button\s*\{([^}]*)\}/)?.[1] ?? "";
  const settingsNavHover = source.match(/\.settings-nav-button:hover\s*\{([^}]*)\}/)?.[1] ?? "";
  const jumpBackdrop = source.match(/\.session-jump-backdrop\s*\{([^}]*)\}/)?.[1] ?? "";
  const jumpDialog = source.match(/\.session-jump-dialog\s*\{([^}]*)\}/)?.[1] ?? "";
  const jumpSelected = source.match(/\.session-jump-dialog li\[aria-selected="true"\]\s*\{([^}]*)\}/)?.[1] ?? "";
  const newSessionDialog = source.match(/(?<!\[data-platform="win32"\] )\.new-session-dialog\s*\{([^}]*)\}/)?.[1] ?? "";

  assert.equal(settingsHeaders.length, 1, "Settings modal header rule should not be duplicated");
  assert.match(settingsClose, /display:\s*inline-flex/);
  assert.match(settingsClose, /width:\s*28px/);
  assert.match(settingsClose, /height:\s*28px/);
  assert.match(settingsNavHover, /background:\s*var\(--surface-3\)/);

  assert.match(jumpBackdrop, /background:\s*var\(--scrim\)/);
  assert.match(jumpDialog, /border-radius:\s*var\(--radius-modal\)/);
  assert.match(jumpDialog, /box-shadow:\s*var\(--shadow-modal\)/);
  assert.match(jumpDialog, /width:\s*min\(clamp\(/);
  assert.match(jumpSelected, /background:\s*var\(--surface-active\)/);
  assert.match(source, /\.session-jump-heading button:hover\s*\{[^}]*background:\s*var\(--surface-3\)/);
  assert.match(source, /\.session-jump-dialog input:focus\s*\{[^}]*border-color:\s*var\(--accent-focus\)/);

  assert.match(newSessionDialog, /max-height:\s*calc\(100vh - 48px\)/);
  assert.match(newSessionDialog, /overflow-y:\s*auto/);
  assert.match(source, /\.new-session-cancel:hover:not\(:disabled\)\s*\{[^}]*background:\s*var\(--surface-3\)/);
  assert.match(source, /\.new-session-confirm:hover:not\(:disabled\)\s*\{[^}]*background:\s*var\(--accent-bg-hover\)/);
});

test("Settings content surfaces, shared inputs, and shell header controls maintain consistent polish", () => {
  const source = readFileSync(new URL("../src/App.css", import.meta.url), "utf8");
  const sectionCopy = source.match(/\.settings-section-copy\s*\{([^}]*)\}/)?.[1] ?? "";
  const hotkeyList = source.match(/\.hotkey-list\s*\{([^}]*)\}/)?.[1] ?? "";
  const retentionList = source.match(/\.retention-list\s*\{([^}]*)\}/)?.[1] ?? "";
  const updatesDetails = source.match(/\.updates-details\s*\{([^}]*)\}/)?.[1] ?? "";
  const providerCard = source.match(/\.provider-card\s*\{([^}]*)\}/)?.[1] ?? "";
  const uiInput = source.match(/\.ui-input\s*\{([^}]*)\}/)?.[1] ?? "";
  const providerSelect = source.match(/\.provider-model-select\s*\{([^}]*)\}/)?.[1] ?? "";

  assert.match(sectionCopy, /line-height:\s*var\(--leading-normal\)/);
  assert.match(sectionCopy, /max-width:\s*68ch/);
  for (const block of [hotkeyList, retentionList, updatesDetails, providerCard]) {
    assert.match(block, /background:\s*var\(--surface-2\)/);
  }
  assert.match(source, /\.settings-config-item-header:hover\s*\{[^}]*background:\s*var\(--surface-2\)/);
  assert.match(source, /\.settings-config-custom-path-input:focus\s*\{[^}]*border-color:\s*var\(--accent-focus\)/);
  assert.match(uiInput, /padding:\s*6px 10px/);
  assert.match(providerSelect, /padding:\s*6px 10px/);
  assert.match(source, /\.ui-input:hover:not\(:disabled\):not\(:focus\)\s*\{[^}]*border-color:\s*var\(--text-muted\)/);
  assert.match(source, /\.ui-input:disabled\s*\{[^}]*cursor:\s*not-allowed/);
  assert.match(source, /\.shell-region-header button:hover:not\(:disabled\):not\(\[aria-disabled="true"\]\)/);
});

test("Session list, Session detail, and Recommendations panels keep consistent hover, disabled, and token polish", () => {
  const source = readFileSync(new URL("../src/App.css", import.meta.url), "utf8");
  const detailButton = source.match(/\.detail-button\s*\{([^}]*)\}/)?.[1] ?? "";
  const recCard = source.match(/\n\.recommendation-card\s*\{([^}]*)\}/)?.[1] ?? "";
  const recFix = source.match(/\n\.recommendation-fix\s*\{([^}]*)\}/)?.[1] ?? "";

  assert.match(source, /\.session-row-kill:hover\s*\{[^}]*background:\s*var\(--state-error-bg\)/);
  assert.match(source, /\.session-row-forget:hover\s*\{[^}]*background:\s*var\(--state-error-bg\)/);
  assert.ok(
    detailButton.indexOf("font: inherit;") !== -1
      && detailButton.indexOf("font-size: var(--text-md);") > detailButton.indexOf("font: inherit;"),
    ".detail-button must declare font-size after font: inherit shorthand",
  );
  assert.match(source, /\.detail-button--primary:hover:not\(:disabled\)/);
  assert.match(source, /\.detail-button:disabled\s*\{[^}]*cursor:\s*not-allowed/);

  assert.match(recCard, /border-radius:\s*var\(--radius-lg\)/);
  assert.match(recFix, /color:\s*var\(--secondary-button-foreground\)/);
  assert.match(source, /\.recommendations-tab--active,\s*\n\.recommendations-tab--active:hover\s*\{/);
  assert.match(source, /\.recommendations-filter-empty button:hover:not\(:disabled\)/);
  assert.match(source, /\.recommendations-list-error button:hover:not\(:disabled\)/);
  assert.match(source, /\.recommendation-expand:disabled/);
});

test("Titlebar, Toast, ReviewPanel, and GitChangesPanel maintain consistent tokens and interactive states", () => {
  const source = readFileSync(new URL("../src/App.css", import.meta.url), "utf8");
  const titlebarSettings = source.match(/\.titlebar-settings-button\s*\{([^}]*)\}/)?.[1] ?? "";
  const toastDismiss = source.match(/\.toast-dismiss\s*\{([^}]*)\}/)?.[1] ?? "";
  const gitDisabled = source.match(/\.git-changes button:disabled\s*\{([^}]*)\}/)?.[1] ?? "";
  const gitSelectedFile = source.match(/\.git-changes-files button\[aria-pressed=true\],\s*\.git-changes-files button\[aria-pressed=true\]:hover\s*\{([^}]*)\}/)?.[1] ?? "";

  assert.match(titlebarSettings, /border:\s*1px solid var\(--border-default\)/);
  assert.match(source, /\.titlebar-settings-button:hover:not\(:disabled\)/);
  assert.match(source, /\.titlebar-open-button:hover:not\(:disabled\)/);

  assert.match(toastDismiss, /display:\s*inline-flex/);
  assert.match(toastDismiss, /width:\s*24px/);
  assert.match(toastDismiss, /height:\s*24px/);
  assert.match(source, /\.toast-dismiss:hover\s*\{[^}]*background:/);

  assert.match(source, /\.git-changes button:hover:not\(:disabled\)/);
  assert.match(gitDisabled, /cursor:\s*not-allowed/);
  assert.match(gitSelectedFile, /color:\s*var\(--text-primary\)/);
  assert.match(source, /\.git-changes :is\(select,\s*input\):focus\s*\{[^}]*border-color:\s*var\(--accent-focus\)/);
  assert.match(source, /\.git-changes-mode button\[aria-pressed=true\],\s*\.git-changes-mode button\[aria-pressed=true\]:hover/);

  assert.doesNotMatch(source, /\.review-actions button:disabled\s*\{[^}]*cursor:\s*default/);
  assert.match(source, /\.review-actions \.review-step-switcher button\[aria-pressed="true"\],\s*\.review-actions \.review-step-switcher button\[aria-pressed="true"\]:hover/);
});

test("recommendation badges match semantic tones without hanging margins and toast rack clears titlebar", () => {
  const source = readFileSync(new URL("../src/App.css", import.meta.url), "utf8");
  const impactHigh = source.match(/\.recommendation-impact--high\s*\{([^}]*)\}/)?.[1] ?? "";
  const impactMedium = source.match(/\.recommendation-impact--medium\s*\{([^}]*)\}/)?.[1] ?? "";
  const impactLow = source.match(/\.recommendation-impact--low\s*\{([^}]*)\}/)?.[1] ?? "";
  const origin = source.match(/\.recommendation-origin\s*\{([^}]*)\}/)?.[1] ?? "";
  const toastRack = source.match(/\.toast-rack\s*\{([^}]*)\}/)?.[1] ?? "";

  assert.match(impactHigh, /color:\s*var\(--state-error\)/);
  assert.match(impactHigh, /background:\s*var\(--state-error-bg\)/);
  assert.match(impactMedium, /color:\s*var\(--state-warn\)/);
  assert.match(impactMedium, /background:\s*var\(--state-warn-bg\)/);
  assert.match(impactLow, /color:\s*var\(--state-ok\)/);
  assert.match(impactLow, /background:\s*var\(--state-ok-bg\)/);
  assert.doesNotMatch(origin, /margin-left:/);
  assert.match(toastRack, /top:\s*calc\(var\(--titlebar-height\) \+ var\(--space-3\)\)/);
});

test("SessionDetailPanel groups content into situation/actions/facts/provenance zones", () => {
  const source = readFileSync(new URL("../src/components/SessionDetailPanel.tsx", import.meta.url), "utf8");

  assert.match(source, /detail-situation/);
  assert.match(source, /detail-actions/);
  assert.match(source, /detail-facts/);
  assert.match(source, /detail-provenance/);
  // Facts render through the DetailField primitive, so labels are props.
  for (const label of ["Directory", "Coding tool", "Model"]) {
    assert.match(source, new RegExp(`<DetailField[^>]*label="${label}"`));
  }
  assert.match(source, /<GitBranch\b/);
  assert.match(source, /Select an agent session to see details/);
  assert.match(source, /StatusIndicator/);
  assert.match(source, /attentionLabel/);
  assert.match(source, /memoryStateLabel/);
  assert.match(source, /sourceWithConfidence/);
});

test("SessionDetailPanel badges attention authority independently from work metadata", () => {
  const source = readFileSync(new URL("../src/components/SessionDetailPanel.tsx", import.meta.url), "utf8");
  // The precedence now lives in the pure helper (behavior covered in sessionDetailPresentation.test.ts).
  const helper = readFileSync(new URL("../src/sessionDetailPresentation.ts", import.meta.url), "utf8");
  assert.match(source, /attentionProvenance\(active,\s*attn\)/);
  assert.match(helper, /session\.attentionSource\s*\?\?\s*session\.metadataSource/);
  assert.match(helper, /session\.attentionSource\s*===\s*undefined\s*\?\s*session\.metadataConfidence\s*:\s*session\.attentionConfidence/);
});

test("SessionDetailPanel surfaces provider timeout recovery outside debug metadata", () => {
  const source = readFileSync(new URL("../src/components/SessionDetailPanel.tsx", import.meta.url), "utf8");

  const noticeIndex = source.indexOf("peonTimeoutNotice");
  const alertIndex = source.indexOf('className="peon-timeout-warning"');
  const debugIndex = source.indexOf("{showDebugMetadata && (");

  assert.ok(noticeIndex >= 0, "expected the timeout notice helper");
  assert.ok(alertIndex >= 0, "expected the visible timeout warning");
  assert.ok(debugIndex >= 0, "expected the existing debug metadata gate");
  assert.ok(alertIndex < debugIndex, "the recovery warning must be visible without debug metadata");
  assert.match(source, /role="alert"/);
  assert.match(source, /Open provider settings/);
  assert.match(source, /onOpenSettings/);
});

test("SessionDetailPanel surfaces Peon privacy-blocked status outside debug metadata as non-error status", () => {
  const source = readFileSync(new URL("../src/components/SessionDetailPanel.tsx", import.meta.url), "utf8");
  const css = readFileSync(new URL("../src/App.css", import.meta.url), "utf8");

  const noticeIndex = source.indexOf("peonPrivacyBlockedNotice");
  const bannerIndex = source.indexOf('className="peon-privacy-blocked-notice"');
  const debugIndex = source.indexOf("{showDebugMetadata && (");

  assert.ok(noticeIndex >= 0, "expected the privacy-blocked notice helper");
  assert.ok(bannerIndex >= 0, "expected the visible privacy-blocked status banner");
  assert.ok(debugIndex >= 0, "expected the existing debug metadata gate");
  assert.ok(bannerIndex < debugIndex, "the privacy-blocked banner must be visible without debug metadata");

  const bannerSnippet = source.slice(bannerIndex, bannerIndex + 450);
  assert.match(bannerSnippet, /role="status"/);
  assert.doesNotMatch(bannerSnippet, /role="alert"/);
  assert.match(bannerSnippet, /data-peon-privacy-blocked=\{blockedNotice\.reason\}/);
  assert.match(bannerSnippet, /onClick=\{onOpenSettings\}/);
  assert.match(bannerSnippet, /\{blockedNotice\.actionLabel\}/);
  assert.match(css, /\.peon-privacy-blocked-notice\b/);
  const buttonRuleMatch = css.match(/\.peon-privacy-blocked-notice button\s*\{[^}]+\}/);
  assert.ok(buttonRuleMatch, "expected CSS rule for .peon-privacy-blocked-notice button");
  assert.match(buttonRuleMatch[0], /background:\s*var\(--accent-bg\)/);
  assert.match(buttonRuleMatch[0], /color:\s*var\(--text-on-accent\)/);
});

test("timeout recovery opens the provider settings section", () => {
  const app = readFileSync(new URL("../src/App.tsx", import.meta.url), "utf8");
  const settings = readFileSync(new URL("../src/components/SettingsModal.tsx", import.meta.url), "utf8");

  const shell = readFileSync(new URL("../src/components/ApplicationShell.tsx", import.meta.url), "utf8");
  assert.match(app, /onOpenSettings:\s*section => openSettings\(section \?\? "tools"\)/);
  assert.match(shell, /onOpenSettings\("providers"\)/);
  assert.match(settings, /initialSection\?: SettingsSection/);
  assert.match(settings, /useState<SettingsSection>\(initialSection\)/);
});

test("SessionDetailPanel fetches and renders the summary-log checkpoint history", () => {
  const source = readFileSync(new URL("../src/components/SessionDetailPanel.tsx", import.meta.url), "utf8");

  assert.match(source, /import\s*\{[^}]*\bgetSummaryLog\b[^}]*\}\s*from\s*"\.\.\/api"/);
  assert.match(source, /getSummaryLog\(baseUrl, sessionId, \{ signal \}\)/);
  // The checkpoint list markup lives in the extracted sections module.
  const sections = readFileSync(new URL("../src/components/SessionDetailSections.tsx", import.meta.url), "utf8");
  assert.match(source, /<ActivityHistory entries=\{summaryLog\}/);
  assert.match(sections, /detail-task-history/);
  assert.match(sections, /entries\.map/);
});

test("SessionDetailPanel fetches and renders raw workflow observations behind the debug flag", () => {
  const source = readFileSync(new URL("../src/components/SessionDetailPanel.tsx", import.meta.url), "utf8");

  assert.match(source, /import\s*\{[^}]*\bgetSessionWorkflowObservations\b[^}]*\}\s*from\s*"\.\.\/api"/);
  assert.match(source, /getSessionWorkflowObservations\(baseUrl, sessionId, \{ signal \}\)/);
  const sections = readFileSync(new URL("../src/components/SessionDetailSections.tsx", import.meta.url), "utf8");
  assert.match(source, /<WorkflowObservationsList entries=\{workflowObservations\}/);
  assert.match(sections, /detail-workflow-observations/);
  assert.match(sections, /entries\.map/);
  assert.match(source, /showDebugMetadata\s*&&\s*\(/);
});

test("SessionDetailPanel resets task history synchronously on session switch, not just via effect", () => {
  const source = readFileSync(new URL("../src/components/SessionDetailPanel.tsx", import.meta.url), "utf8");

  // Regression: switching sessions must not paint the previous session's
  // task history under the new one's header while the fetch is in flight.
  // The reset has to run during render (not inside a useEffect, which only
  // fires after the stale content has already painted once).
  assert.match(source, /summaryLogSessionId/);
  assert.match(source, /const summaryLogSubjectId = showingActivity \? active\.id : null/);
  const resetIndex = source.indexOf("summaryLogSubjectId !== summaryLogSessionId");
  const firstEffectIndex = source.indexOf("useEffect(");
  assert.notEqual(resetIndex, -1, "expected a render-time session-id comparison");
  assert.ok(
    resetIndex < firstEffectIndex,
    "the session-id reset must run before any effect, i.e. during render",
  );
});

test("SessionDetailPanel refetches task history on lastActivityAt, not just peonLastInference", () => {
  const source = readFileSync(new URL("../src/components/SessionDetailPanel.tsx", import.meta.url), "utf8");

  // Regression: agent-hook-driven summary checkpoints advance lastActivityAt
  // but not peonLastInference, so the coalesced refresh trigger must depend on
  // the former (which advances for every checkpoint source) to pick those up.
  const triggerStart = source.indexOf("summaryLogPollerRef.current?.trigger()");
  assert.notEqual(triggerStart, -1, "expected lastActivityAt trigger for summaryLogPollerRef");
  const depsSlice = source.slice(triggerStart, triggerStart + 300);
  assert.match(depsSlice, /\[active\?\.id, active\?\.lastActivityAt\]/);
});

test("SessionDetailPanel surfaces lifecycle, work phase, and frozen final attention metadata", () => {
  const source = readFileSync(new URL("../src/components/SessionDetailPanel.tsx", import.meta.url), "utf8");

  assert.match(
    source,
    /showDebugMetadata[\s\S]*label="Work phase"[\s\S]*label="Lifecycle"[\s\S]*label="OrkWorks session ID"/,
  );
  assert.match(source, /finalObservedStatus/);
});

test("needsAttention lifecycle statuses do not trigger from raw lifecycle", () => {
  assert.equal(needsAttention("running"), false);
  assert.equal(needsAttention("ended"), false);
  assert.equal(needsAttention("creating"), false);
});

test("sessionAttentionStatus defaults an alive session to idle", () => {
  const session: SessionInfo = {
    id: "1", label: "test", status: "running", lifecycle: "alive", cwd: "/tmp", created_at: "now",
    memoryState: "live", resumeStrategy: "none",
  };
  assert.equal(sessionAttentionStatus(session), "idle");
});

test("sessionAttentionStatus is neutral for a dead session, ignoring stale attention", () => {
  const session: SessionInfo = {
    id: "1",
    label: "ended",
    status: "ended",
    lifecycle: "dead",
    attention: "needs_you",
    cwd: "/tmp",
    created_at: "now",
    memoryState: "remembered",
    resumeStrategy: "none",
  };

  assert.equal(sessionAttentionStatus(session), "neutral");
});

test("session rows derive tone from sessionAttentionStatus, no component-local lifecycle override", () => {
  const list = readFileSync(new URL("../src/components/SessionListPanel.tsx", import.meta.url), "utf8");
  const detail = readFileSync(new URL("../src/components/SessionDetailPanel.tsx", import.meta.url), "utf8");

  // Whether creating/stopping reads as working is sessionAttentionStatus's
  // call, so it stays correct the instant a session goes alive (idle,
  // unless the harness has actually reported otherwise). A component-local
  // override here would risk drifting out of sync with it.
  for (const source of [list, detail]) {
    assert.doesNotMatch(source, /transitional/);
  }
});

test("SessionListPanel displays canonical session activity when present", () => {
  // lastActivity/lastActivityTimestamp moved to labels.ts (shared with
  // SessionDetailPanel) so they're unit-testable without a JSX-parsing
  // runtime; see labels.test.ts for behavioral coverage.
  const source = readFileSync(
    new URL("../src/labels.ts", import.meta.url),
    "utf8",
  );

  assert.match(source, /return relativeTime\(lastActivityTimestamp\(s\), now\)/);
  assert.match(source, /const candidates = \[s\.lastOutputAt, s\.lastActivityAt\]/);
});

test("StatusIndicator renders completed unread results as accessible dots", () => {
  const source = readFileSync(
    new URL("../src/components/StatusIndicator.tsx", import.meta.url),
    "utf8",
  );
  const css = readFileSync(new URL("../src/App.css", import.meta.url), "utf8");

  assert.match(source, /variant\?:\s*"status"\s*\|\s*"unread"/);
  assert.match(source, /variant\s*=\s*"status"/);
  assert.match(source, /variant\s*===\s*"unread"\s*&&\s*tone\s*!==\s*"working"/);
  assert.match(source, /className="status-indicator status-indicator-unread"/);
  assert.match(source, /aria-label=\{`Unread:\s*\$\{label\}`\}/);
  assert.match(css, /\.status-indicator\s*\{[\s\S]*width:\s*14px;[\s\S]*height:\s*14px;/);
  assert.match(css, /\.status-indicator-dot::before\s*\{[\s\S]*display:\s*block;[\s\S]*width:\s*8px;[\s\S]*height:\s*8px;/);
  assert.match(css, /\.status-indicator-unread::before\s*\{[\s\S]*display:\s*block;[\s\S]*width:\s*7px;[\s\S]*height:\s*7px;/);
  for (const tone of ["needs-you", "blocked", "failed", "idle"]) {
    assert.match(css, new RegExp(`\\.status-indicator\\[data-attention="${tone}"\\]`));
  }
  assert.match(
    css,
    /\.status-indicator-unread\[data-attention="idle"\][\s\S]*color:\s*var\(--attention-needs-you\)/,
  );
});

test("SessionDetailPanel keeps the normal status variant", () => {
  const source = readFileSync(
    new URL("../src/components/SessionDetailPanel.tsx", import.meta.url),
    "utf8",
  );

  assert.match(source, /<StatusIndicator tone=\{tone\} label=\{attentionAccessibleLabel\(attn, waitReason\)\} \/>/);
  assert.doesNotMatch(source, /<StatusIndicator[^>]*variant=/);
});

test("session detail exposes resumable session action", () => {
  const panelSource = readFileSync(
    new URL("../src/components/SessionDetailPanel.tsx", import.meta.url),
    "utf8",
  );
  const labelsSource = readFileSync(new URL("../src/labels.ts", import.meta.url), "utf8");

  assert.match(panelSource, /onResumeSession/);
  assert.match(panelSource, /ResumeChooser/);
  // resumeStrategy handling now lives in the shared resumeChoices() derivation, not the component.
  assert.match(labelsSource, /resumeStrategy/);
});

test("CenterPanel keeps inactive terminals alive while switching sessions", () => {
  const source = readFileSync(
    new URL("../src/components/CenterPanel.tsx", import.meta.url),
    "utf8",
  );

  assert.doesNotMatch(source, /previousId !== sessionId[\s\S]*disposeTerminal\(previousId\)/);
});

test("session list marks dead sessions separately from alive sessions", () => {
  const source = readFileSync(
    new URL("../src/components/SessionListPanel.tsx", import.meta.url),
    "utf8",
  );

  assert.match(source, /const\s+remembered\s*=\s*isHistoricalSession\(s\)/);
  assert.match(source, /remembered\s*\?\s*"session-row--remembered"/);
});

test("dead session rows use a subordinate remembered title without dimming the row", () => {
  const panel = readFileSync(new URL("../src/components/SessionListPanel.tsx", import.meta.url), "utf8");
  const styles = readFileSync(new URL("../src/App.css", import.meta.url), "utf8");

  assert.match(panel, /remembered \? "session-row--remembered"/);
  assert.match(styles, /\.session-row--remembered \.session-row-label\s*\{[^}]*color:\s*var\(--text-secondary\)/);
});



test("session list uses one status slot and keeps tool/time metadata separate from destructive controls", () => {
  const panel = readFileSync(
    new URL("../src/components/SessionListPanel.tsx", import.meta.url),
    "utf8",
  );
  const css = readFileSync(new URL("../src/App.css", import.meta.url), "utf8");

  assert.match(panel, /className="session-row-meta"[\s\S]*HarnessIcon[\s\S]*session-row-time/);
  assert.match(panel, /className="session-row-primary"[\s\S]*<StatusIndicator[^>]*variant=\{unread \? "unread" : "status"\}/);
  assert.doesNotMatch(panel, /session-row-unread-slot/);
  assert.doesNotMatch(panel, /session-row-unread-dot/);
  assert.match(css, /\.session-row-meta\s*\{/);
  assert.match(css, /\.session-row-actions\s*\{/);
});

test("session list keeps the right-side metadata footprint compact", () => {
  const css = readFileSync(new URL("../src/App.css", import.meta.url), "utf8");

  assert.match(css, /\.session-row-secondary\s*\{[\s\S]*gap:\s*var\(--space-1\);/);
  assert.match(css, /\.session-row-meta\s*\{[\s\S]*grid-template-columns:\s*12px 6ch;/);
  assert.match(css, /\.session-row-meta\s*\{[\s\S]*column-gap:\s*var\(--space-2\);/);
  assert.match(css, /\.session-row-actions\s*\{[\s\S]*gap:\s*0;/);
  assert.match(css, /\.session-row-kill\s*\{[\s\S]*padding:\s*0 2px;/);
  assert.match(css, /\.session-row-forget\s*\{[\s\S]*padding:\s*0 2px;/);
});

test("unread rows keep their tint without making the label bold", () => {
  const css = readFileSync(new URL("../src/App.css", import.meta.url), "utf8");

  assert.match(css, /\.session-row--unread,\s*\n\.session-row--unread:hover\s*\{\s*background:\s*var\(--surface-2\);\s*\}/);
  assert.doesNotMatch(css, /\.session-row--unread\s+\.session-row-label/);
  assert.match(css, /\.session-row--loud\s+\.session-row-label\s*\{\s*font-weight:\s*var\(--weight-semibold\);\s*\}/);
});



test("session list routes attention through the labels module instead of raw enums", () => {
  const source = readFileSync(
    new URL("../src/components/SessionListPanel.tsx", import.meta.url),
    "utf8",
  );

  assert.match(source, /attentionRowLabel/);
  assert.match(source, /attentionAccessibleLabel/);
  assert.match(source, /attentionTone/);
  assert.match(source, /import StatusIndicator from "\.\/StatusIndicator"/);
  // The row uses data-attention to drive border/icon color, never inline hex.
  assert.match(source, /data-attention=\{tone\}/);
  assert.doesNotMatch(source, /style=\{\{[^}]*#[0-9a-fA-F]{3,8}/);
});


test("EmptyState is the single empty-state primitive across the app", () => {
  const list = readFileSync(new URL("../src/components/SessionListPanel.tsx", import.meta.url), "utf8");
  const detail = readFileSync(new URL("../src/components/SessionDetailPanel.tsx", import.meta.url), "utf8");
  const terminal = readFileSync(new URL("../src/components/TerminalPanel.tsx", import.meta.url), "utf8");
  const center = readFileSync(new URL("../src/components/CenterPanel.tsx", import.meta.url), "utf8");

  for (const source of [list, detail, terminal, center]) {
    assert.match(source, /import EmptyState from "\.\/EmptyState"/);
    assert.match(source, /<EmptyState\s+message=/);
  }
});

test("App restores the last active session from the initial workspace", () => {
  const source = readFileSync(new URL("../src/workspaceSessionController.ts", import.meta.url), "utf8");

  assert.match(source, /info\.lastActiveSessionId/);
  assert.match(source, /options\.onActiveSession\?\.\(match\.id\)/);
});

test("preload exposes settings and hotkey capture APIs", () => {
  const source = readFileSync(new URL("../electron/preload.ts", import.meta.url), "utf8");

  assert.match(source, /getSettings:\s*\(\)/);
  assert.match(source, /ipcRenderer\.invoke\("get-settings"\)/);
  assert.match(source, /saveHotkeys:\s*\(hotkeys:/);
  assert.match(source, /ipcRenderer\.invoke\("save-hotkeys", hotkeys\)/);
  assert.match(source, /saveDebugSettings:\s*\(debug:/);
  assert.match(source, /ipcRenderer\.invoke\("save-debug-settings", debug\)/);
  assert.match(source, /setHotkeyCaptureActive:\s*\(active:/);
  assert.match(source, /ipcRenderer\.send\("orkworks:hotkey-capture-active", active\)/);
});

test("App exposes a settings titlebar entry and renders SettingsModal", () => {
  const source = readFileSync(new URL("../src/App.tsx", import.meta.url), "utf8");

  assert.match(source, /import SettingsModal from "\.\/components\/SettingsModal"/);
  assert.match(source, /setSettingsOpen\(true\)/);
  assert.match(source, /<SettingsModal/);
});

test("SettingsModal contains hotkey edit reset default cancel and save flows", () => {
  const source = readFileSync(new URL("../src/components/SettingsModal.tsx", import.meta.url), "utf8");

  for (const text of ["Hotkeys", "Edit", "Reset", "Restore defaults", "Cancel", "Save"]) {
    assert.match(source, new RegExp(text));
  }
  assert.match(source, /acceleratorFromKeyboardEvent/);
  assert.match(source, /setHotkeyCaptureActive\(true\)/);
  assert.match(source, /setHotkeyCaptureActive\(false\)/);
});

test("SettingsModal exposes a debug metadata toggle", () => {
  const source = readFileSync(new URL("../src/components/SettingsModal.tsx", import.meta.url), "utf8");

  assert.match(source, /Show debug metadata/);
  assert.match(source, /saveDebugSettings/);
});

test("SettingsModal keeps detection status in every Coding tools row", () => {
  const source = readFileSync(new URL("../src/components/SettingsModal.tsx", import.meta.url), "utf8");
  assert.match(source, /HarnessDetectionStatus harnessId=\{h\.id\}/);
  assert.match(source, /refreshGeneration=/);
  assert.match(source, /onDetectionChanged=/);
  assert.doesNotMatch(source, /activeDraft\.includes\(h\.id\).*HarnessDetectionStatus/);
});

test("Coding tool headers wrap actions instead of overlapping detection status", () => {
  const css = readFileSync(new URL("../src/App.css", import.meta.url), "utf8");
  const header = css.match(/\.settings-config-item-header\s*\{([^}]*)\}/)?.[1] ?? "";
  const item = css.match(/\.settings-config-item\s*\{([^}]*)\}/)?.[1] ?? "";
  const detection = css.match(/\.harness-detection-status\s*\{([^}]*)\}/)?.[1] ?? "";
  assert.match(header, /display:\s*flex/);
  assert.match(header, /align-items:\s*center/);
  assert.match(header, /justify-content:\s*space-between/);
  assert.match(header, /flex-wrap:\s*wrap/);
  assert.match(item, /flex:\s*1\s+1/);
  assert.match(detection, /white-space:\s*normal/);
});

test("TerminalPanel no longer renders internal session tabs or duplicate kill controls", () => {
  const source = readFileSync(new URL("../src/components/TerminalPanel.tsx", import.meta.url), "utf8");

  assert.doesNotMatch(source, /liveSessions\.map/);
  assert.doesNotMatch(source, /onKillSession/);
  assert.match(source, /<CenterPanel/);
});

test("TerminalPanel replays dead sessions without retaining their interactive handles", () => {
  const terminalPanel = readFileSync(
    new URL("../src/components/TerminalPanel.tsx", import.meta.url),
    "utf8",
  );
  const controller = readFileSync(new URL("../src/workspaceSessionController.ts", import.meta.url), "utf8");
  assert.match(terminalPanel, /HistoricalTerminal/);
  assert.match(controller, /pruneTerminals\(/);
  assert.match(controller, /!isHistoricalSession\(session\)/);
});

test("App routes shell errors and background controller errors through toast feedback", () => {
  const source = readFileSync(new URL("../src/App.tsx", import.meta.url), "utf8");

  assert.match(source, /import \{ pushToast \} from "\.\/feedback"/);
  assert.match(source, /pushToast\("error", "Couldn't open workspace\."\)/);
  assert.match(source, /load app settings/);
  assert.match(source, /onError: \(\{ message \}\) => pushToast\("error", message\)/);
  assert.doesNotMatch(source, /\/\* ignore \*\//);
});

test("SettingsModal uses default hotkeys from the main-process settings response", () => {
  const modal = readFileSync(new URL("../src/components/SettingsModal.tsx", import.meta.url), "utf8");
  const types = readFileSync(new URL("../src/appSettingsTypes.ts", import.meta.url), "utf8");
  const main = readFileSync(new URL("../electron/main.ts", import.meta.url), "utf8");

  assert.match(types, /defaultHotkeys:\s*HotkeySettings/);
  assert.match(main, /DEFAULT_HOTKEYS/);
  assert.match(main, /defaultHotkeys:\s*\{\s*\.\.\.DEFAULT_HOTKEYS\s*\}/);
  assert.match(modal, /const defaultHotkeys = initialSettings\.defaultHotkeys/);
  assert.doesNotMatch(modal, /const defaultHotkeys:\s*HotkeySettings\s*=\s*\{/);
});

test("App uses canonical workspace vocabulary in the titlebar and picker (no 'Folder' drift)", () => {
  const appSource = readFileSync(new URL("../src/App.tsx", import.meta.url), "utf8");
  const listSource = readFileSync(new URL("../src/components/WorkspaceHistoryList.tsx", import.meta.url), "utf8");

  assert.match(appSource, /import \{ VOCAB \} from "\.\/labels"/);
  assert.match(listSource, /VOCAB\.workspaceHistoryOpenOtherFolder/);
  assert.doesNotMatch(appSource, /Open Folder/);
  assert.doesNotMatch(listSource, /Open Folder/);
});

test("SettingsModal includes a Model providers section above Hotkeys", () => {
  const source = readFileSync(new URL("../src/components/SettingsModal.tsx", import.meta.url), "utf8");
  assert.match(source, /Model providers/);
  assert.match(source, /providerDraft/);
  assert.match(source, /provider-model-select/);
  assert.match(source, /verifyPeonProvider/);
  assert.match(source, /testAndApplyPeonProvider/);
});

test("TerminalPanel marks CenterPanel as starting while the session is still being created", () => {
  const source = readFileSync(new URL("../src/components/TerminalPanel.tsx", import.meta.url), "utf8");
  assert.match(source, /starting=\{isSessionStarting\(session\)\}/);
  assert.match(source, /import \{ isSessionStarting \} from "\.\.\/terminalPresentation"/);
});

test("CenterPanel routes backend attach failures to the shared recovery callback", () => {
  const center = readFileSync(new URL("../src/components/CenterPanel.tsx", import.meta.url), "utf8");
  const terminal = readFileSync(new URL("../src/components/TerminalPanel.tsx", import.meta.url), "utf8");
  const shell = readFileSync(new URL("../src/components/ApplicationShell.tsx", import.meta.url), "utf8");

  assert.match(center, /attachTerminalAfterBackendReady/);
  assert.match(center, /onBackendUnavailable/);
  assert.match(terminal, /onBackendUnavailable=\{onBackendUnavailable\}/);
  assert.match(shell, /onBackendUnavailable=\{workspace\.onBackendUnavailable\}/);
});

test("CenterPanel disables stdin and shows a loading overlay while starting, instead of an interactable blank terminal", () => {
  const source = readFileSync(new URL("../src/components/CenterPanel.tsx", import.meta.url), "utf8");
  assert.match(source, /computeTerminalInteractivity/);
  assert.match(source, /terminal-starting-overlay/);
  assert.match(source, /terminal-starting-spinner/);
  assert.match(source, /aria-live="polite"/);
});

test("terminal starting overlay exposes role=status so assistive tech announces it like other live regions", () => {
  const source = readFileSync(new URL("../src/components/CenterPanel.tsx", import.meta.url), "utf8");
  const overlay = source.match(/<div className="terminal-starting-overlay"[^>]*>/)?.[0] ?? "";
  assert.match(overlay, /role="status"/);
});

test("the starting overlay's render-time ended check also treats an unavailable terminal as ended, so a rejected attach on a still-creating session doesn't strand the overlay on screen forever", () => {
  const source = readFileSync(new URL("../src/components/CenterPanel.tsx", import.meta.url), "utf8");
  assert.match(source, /terminalHandle\.ended \|\| terminalHandle\.unavailable/);
});

test("attachTerminal keeps a stable identity across starting transitions, so a session finishing setup in the background does not steal focus from the user", () => {
  const source = readFileSync(new URL("../src/components/CenterPanel.tsx", import.meta.url), "utf8");

  const start = source.indexOf("const attachTerminal = useCallback(");
  const bodyEnd = source.indexOf("\n  }, [", start);
  const depsStart = bodyEnd + "\n  }, [".length;
  const depsEnd = source.indexOf("]);", depsStart);
  const deps = source.slice(depsStart, depsEnd);

  assert.equal(
    deps.trim(),
    "",
    "attachTerminal's useCallback deps must stay empty — depending on `starting` re-triggers the attach " +
      "effect (backendStatus/sessionId/attachTerminal) on every creating→running transition, which " +
      "unconditionally calls terminal.focus() and steals focus from whatever the user is doing elsewhere " +
      "in the app at that moment",
  );
});


test("titlebar icon is decorative beside the visible application name", () => {
  const app = readFileSync(new URL("../src/App.tsx", import.meta.url), "utf8");
  assert.match(app, /className="titlebar-icon"[^>]*alt=""/);
});

test("Actions toolbar button takes its name from content and keeps counts in the description", () => {
  const shell = readFileSync(new URL("../src/components/ApplicationShell.tsx", import.meta.url), "utf8");
  const button = /<button[^>]*data-shell-command="actions"[\s\S]*?<\/button>/.exec(shell)?.[0] ?? "";
  assert.ok(button, "Actions button is present");
  // An explicit aria-label trips axe label-content-name-mismatch whenever the visible
  // text includes the counts (verified in the real shell fixture, #3413); the name comes
  // from the "Actions" content and the aria-hidden counts live in aria-description.
  assert.doesNotMatch(button, /aria-label=/);
  assert.match(button, /aria-description=\{`\$\{actionsModel\.sessionCountLabel\}; \$\{actionsModel\.recommendationCountLabel\}`\}/);
  assert.match(button, /<span data-actions-counts aria-hidden="true">/);
});
