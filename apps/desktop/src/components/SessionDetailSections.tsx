import { AlertTriangle, ExternalLink, GitBranch, Trash2 } from "lucide-react";
import type { ManagedWorktreeInfo, SessionAction, SessionInfo, SummaryLogEntry, WorkflowObservationEntry } from "../api";
import { relativeTime, sourceWithConfidence } from "../labels";
import { fileCountLabel } from "../sessionDetailPresentation";
import SourceBadge from "./SourceBadge";

interface ManagedWorktreeBannerProps {
  readonly session: SessionInfo;
  readonly worktree: ManagedWorktreeInfo;
  readonly actionsEnabled: boolean;
  readonly actionPending: boolean;
  readonly removing: boolean;
  readonly canOpenInVsCode: boolean;
  readonly canRestore: boolean;
  readonly onOpenInVsCode: () => void;
  readonly onReviewChanges?: () => void;
  readonly onAction: (action: SessionAction) => void;
  readonly onRemove?: () => void;
}

/** Recovery controls for a managed worktree kept on disk (dirty or failed removal). */
export function ManagedWorktreeCleanupBanner({
  session, worktree, actionsEnabled, actionPending, removing, canOpenInVsCode, canRestore,
  onOpenInVsCode, onReviewChanges, onAction, onRemove,
}: ManagedWorktreeBannerProps) {
  const failed = worktree.cleanupStatus === "removal_failed";
  const actionable = actionsEnabled && !!session.sessionActionToken;
  return (
    <section
      className={`managed-worktree-banner managed-worktree-banner--${failed ? "error" : "warning"}`}
      role="status"
      data-managed-worktree-banner={worktree.cleanupStatus}
    >
      <div className="managed-worktree-banner-header">
        <AlertTriangle size={14} aria-hidden="true" />
        <strong>{failed ? "Worktree cleanup failed" : "Dirty worktree"}</strong>
      </div>
      <p className="managed-worktree-banner-copy">
        {worktree.cleanupNote || "This managed worktree still has uncommitted changes and was kept on disk."}
      </p>
      <p className="managed-worktree-banner-meta" title={worktree.root}>
        Branch <code>{worktree.branch}</code> · <code>{worktree.root}</code>
      </p>
      <div className="managed-worktree-banner-actions">
        {canOpenInVsCode && (
          <button type="button" data-managed-worktree-vscode disabled={!actionsEnabled} onClick={onOpenInVsCode}>
            <ExternalLink size={12} aria-hidden="true" />
            Open in VS Code
          </button>
        )}
        {onReviewChanges && (
          <button
            type="button"
            data-managed-worktree-changes
            disabled={!(session.repoRoot || session.branch)}
            onClick={onReviewChanges}
          >
            <GitBranch size={12} aria-hidden="true" />
            Changes
          </button>
        )}
        {canRestore && (
          <button
            type="button"
            data-managed-worktree-restore
            disabled={!actionable || actionPending}
            onClick={() => onAction("restore")}
          >
            Restore to Closed
          </button>
        )}
        {onRemove && (
          <button
            type="button"
            data-managed-worktree-remove
            disabled={!actionable || removing}
            onClick={onRemove}
          >
            <Trash2 size={12} aria-hidden="true" />
            {removing ? "Removing worktree…" : "Remove worktree"}
          </button>
        )}
      </div>
    </section>
  );
}

export function ManagedWorktreeRemovedNotice({ worktree }: { readonly worktree: ManagedWorktreeInfo }) {
  return (
    <section
      className="managed-worktree-banner managed-worktree-banner--removed"
      role="status"
      data-managed-worktree-banner="removed"
    >
      <div className="managed-worktree-banner-header">
        <GitBranch size={14} aria-hidden="true" />
        <strong>Managed worktree removed</strong>
      </div>
      <p className="managed-worktree-banner-copy">
        This managed worktree was removed on archive. Git branch <code>{worktree.branch}</code> is preserved in the repository. Resume, Changes, and Review are unavailable after worktree removal.
      </p>
    </section>
  );
}

const UNAVAILABLE = "Unavailable";

/** Peon scheduler diagnostics; every row falls back to a fixed placeholder. */
export function PeonDiagnosticsGrid({ diagnostics }: { readonly diagnostics: SessionInfo["peonDiagnostics"] }) {
  const rows: ReadonlyArray<readonly [string, string | number | null | undefined]> = [
    ["Scheduler state", diagnostics?.schedulerState],
    ["Reason", diagnostics?.reason],
    ["Last attempt", diagnostics?.lastAttemptAt],
    ["Last successful inference", diagnostics?.lastSuccessfulInferenceAt],
    ["Provider ID", diagnostics?.providerId],
    ["Provider model", diagnostics?.providerModel],
    ["Attempt count", diagnostics?.attemptCount],
    ["Error summary", diagnostics?.errorSummary ?? "—"],
    ["Accepted observations", diagnostics?.observationCount],
  ];
  return (
    <div className="peon-diagnostics">
      <div className="peon-diagnostics-title">Peon diagnostics</div>
      <dl className="peon-diagnostics-grid">
        {rows.map(([label, value]) => (
          <div key={label}>
            <dt>{label}</dt>
            <dd>{value ?? UNAVAILABLE}</dd>
          </div>
        ))}
      </dl>
    </div>
  );
}

export function WorkflowObservationsList({ entries, now }: { readonly entries: readonly WorkflowObservationEntry[]; readonly now: Date }) {
  return (
    <div className="detail-workflow-observations">
      <div className="detail-workflow-observations-title">Workflow observations</div>
      <ul className="detail-workflow-observations-list">
        {entries.map((entry) => (
          <li key={entry.id} className="detail-workflow-observations-item">
            <span className="detail-workflow-observations-time">
              {relativeTime(entry.observedAt, now) || entry.observedAt}
            </span>
            <span className="detail-workflow-observations-kind">{entry.kind}</span>
            <span className="detail-workflow-observations-description">{entry.description}</span>
            <span className="detail-workflow-observations-impact">{entry.reportedImpact} impact</span>
            <SourceBadge source={entry.source}>
              {sourceWithConfidence(entry.source, entry.confidence)}
            </SourceBadge>
          </li>
        ))}
      </ul>
    </div>
  );
}

interface ActivityHistoryProps {
  readonly entries: readonly SummaryLogEntry[];
  readonly status: "loading" | "ready" | "unavailable";
  readonly now: Date;
  readonly onOpenRecommendation?: (id: string) => void;
}

function activityStatusMessage(status: ActivityHistoryProps["status"], hasEntries: boolean): string | null {
  if (status === "loading") return "Loading activity checkpoints…";
  if (status === "ready") return hasEntries ? null : "No activity checkpoints available.";
  return hasEntries ? "Could not refresh activity checkpoints." : "Could not load activity checkpoints.";
}

/** Durable checkpoints for the selected subject only. */
export function ActivityHistory({ entries, status, now, onOpenRecommendation }: ActivityHistoryProps) {
  const message = activityStatusMessage(status, entries.length > 0);
  return (
    <div className="detail-task-history">
      <h3 className="detail-task-history-title">Activity</h3>
      {message && (
        <p className="detail-muted" role={status === "unavailable" ? "status" : undefined}>{message}</p>
      )}
      <ul className="detail-task-history-list">
        {entries.map((entry, i) => (
          <li key={`${entry.timestamp}:${i}`} className="detail-task-history-item">
            <span className="detail-task-history-time">
              {relativeTime(entry.timestamp, now) || entry.timestamp}
            </span>
            <span className="detail-task-history-summary">{entry.summary}</span>
            {entry.recommendationId && (
              <button
                className="detail-task-history-recommendation"
                type="button"
                onClick={() => onOpenRecommendation?.(entry.recommendationId!)}
              >
                Recommendation {entry.recommendationId.replace(/^recommendation-/, "").slice(0, 8)}
              </button>
            )}
            <SourceBadge source={entry.source}>
              {sourceWithConfidence(entry.source, entry.confidence ?? undefined)}
            </SourceBadge>
          </li>
        ))}
      </ul>
    </div>
  );
}

interface GitChangeTotalsProps {
  readonly session: Pick<SessionInfo, "changedFiles" | "lineChanges">;
  readonly worktreeRemoved: boolean;
  readonly hasGitContext: boolean;
  readonly detailsCurrent: boolean;
}

export function GitChangeTotals({ session, worktreeRemoved, hasGitContext, detailsCurrent }: GitChangeTotalsProps) {
  if (worktreeRemoved) return <p className="detail-muted">Worktree removed; no live Git totals.</p>;
  if (!hasGitContext) return <p className="detail-muted">Git context unavailable.</p>;
  if (session.changedFiles == null) return null;
  const { lineChanges } = session;
  return (
    <p
      className="git-changed"
      title={detailsCurrent
        ? "Live uncommitted changes in this worktree, including staged edits and new files. Shared by sessions using this worktree."
        : "Last recorded uncommitted changes in this worktree. May be out of date; shared by sessions using this worktree."}
    >
      {detailsCurrent ? "Worktree changes:" : "Recorded worktree changes:"} {fileCountLabel(session.changedFiles)}
      {lineChanges && ` · +${lineChanges.additions} −${lineChanges.deletions}`}
    </p>
  );
}
