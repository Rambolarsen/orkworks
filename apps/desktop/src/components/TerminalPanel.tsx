import { sessionCodingTool } from "../sessionProviderContext";
import { nextPrompt, promptIdleAt } from "../nextPrompt";
import { isHistoricalSession } from "../sessionRuntimeState";
import CenterPanel from "./CenterPanel";
import HistoricalTerminal from "./HistoricalTerminal";
import EmptyState from "./EmptyState";
import type { SessionInfo } from "../api";
import { isSessionStarting } from "../terminalPresentation";
import { startupFailureMessage } from "../startupDiagnostics";
import StartupBugReportComposer from "./StartupBugReportComposer";

interface TerminalPanelProps {
  backendStatus: string;
  session: SessionInfo | null;
  workspaceIdentity?: string | null;
  recordWarmSwitch?: (id: string | null) => boolean;
  onBackendUnavailable: () => void;
  onReviewSource?: () => void;
  onRetryBackend: () => void;
  onSelectPlan?: (sessionId: string, path: string) => Promise<void>;
}

function TerminalPanel({ backendStatus, session, workspaceIdentity, recordWarmSwitch, onBackendUnavailable, onRetryBackend, onReviewSource, onSelectPlan }: TerminalPanelProps) {
  if (!session) {
    return <EmptyState message="Select a session to open its terminal." />;
  }
  const terminal = isHistoricalSession(session) ? (
    <HistoricalTerminal sessionId={session.id} onSelectPlan={onSelectPlan} />
  ) : (
    <CenterPanel
      backendStatus={backendStatus}
      sessionId={session.id}
      recordWarmSwitch={recordWarmSwitch}
      workspaceIdentity={workspaceIdentity ?? null}
      codingTool={sessionCodingTool(session)}
      promptEnabled={session.nextPromptEnabled === true}
      promptIdleStamp={session.nextPromptEnabled ? promptIdleAt(session) : undefined}
      suggestion={session.nextPromptEnabled ? nextPrompt(session) : null}
      starting={isSessionStarting(session)}
      onBackendUnavailable={onBackendUnavailable}
      onRetryBackend={onRetryBackend}
      onSelectPlan={onSelectPlan}
    />
  );
  const diagnostic = startupFailureMessage(session.startupFailure);
  const failedContinuation = session.status === "error" && Boolean(session.continuationLineage);
  return diagnostic || failedContinuation ? (
    <div className="terminal-session-view">
      <aside className="startup-failure-notice" role="status">
        <strong>{failedContinuation ? "Continuation failed" : "Session could not start"}</strong>
        {diagnostic && <p>{diagnostic}</p>}
        {diagnostic && <StartupBugReportComposer session={session} />}
        {failedContinuation && <p>Check the terminal and workspace before retrying. The tool may have received the handover.</p>}
        {onReviewSource && <>
          <p>A new draft uses the original session’s current notes. Reapply any edits before Start.</p>
          <button type="button" onClick={onReviewSource} data-review-source>Review original handover</button>
        </>}
      </aside>
      {terminal}
    </div>
  ) : terminal;
}

export default TerminalPanel;
