import { useMemo } from "react";
import type { SessionInfo } from "../api";
import type { ActionsSourceStatus } from "../actionsOverview";
import { countLiveSessionStatuses } from "../sessionSort";

interface Props {
  sessions: readonly SessionInfo[];
  sourceStatus: ActionsSourceStatus;
  attentionSelected: boolean;
  onToggleAttention: () => void;
}

export default function SessionStatusOverview({ sessions, sourceStatus, attentionSelected, onToggleAttention }: Props) {
  const counts = useMemo(() => sourceStatus === "ready" || sourceStatus === "partial"
    ? countLiveSessionStatuses(sessions) : null, [sessions, sourceStatus]);
  const readiness = sourceStatus === "partial" ? "Partial list - loaded counts"
    : sourceStatus === "loading" ? "Session list loading"
    : sourceStatus === "unavailable" ? "Session list unavailable" : null;
  const attentionLabel = counts
    ? `Needs attention: ${counts.attention}${sourceStatus === "partial" ? " known (partial)" : ""}; ${counts.needsInput} needing input, ${counts.blocked} blocked, ${counts.failed} failed`
    : "Needs attention: filter loaded sessions";
  return <section className="session-status-overview" aria-label="Loaded live session status">
    <p className="session-status-overview-heading">Live sessions{readiness && <span>{readiness}</span>}</p>
    <div className="session-status-overview-counts">
      {counts && <span data-session-status="working">Working <strong>{counts.working}</strong></span>}
      <button type="button" data-session-status="attention" aria-pressed={attentionSelected} aria-label={attentionLabel}
        title={attentionLabel} onClick={onToggleAttention}>Needs attention {counts && <strong>{counts.attention}</strong>}</button>
      {counts && <>
        <span data-session-status="idle">Idle <strong>{counts.idle}</strong></span>
        <span data-session-status="capped">Capped <strong>{counts.capped}</strong></span>
        <span data-session-status="other" title="Other or unknown reported statuses">Other <strong>{counts.other}</strong></span>
      </>}
    </div>
  </section>;
}
