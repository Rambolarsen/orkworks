import { useMemo, type ReactNode } from "react";
import { CircleAlert } from "lucide-react";
import ToolbarCommands from "./ToolbarCommands";
import type { SessionInfo } from "../api";
import type { ActionsSourceStatus } from "../actionsOverview";
import { countLiveSessionStatuses } from "../sessionSort";

interface Props {
  children: ReactNode;
  sessions: readonly SessionInfo[];
  sourceStatus: ActionsSourceStatus;
  attentionSelected: boolean;
  onToggleAttention: () => void;
}

export default function SessionStatusOverview({ children, sessions, sourceStatus, attentionSelected, onToggleAttention }: Props) {
  const counts = useMemo(() => sourceStatus === "ready" || sourceStatus === "partial"
    ? countLiveSessionStatuses(sessions) : null, [sessions, sourceStatus]);
  const readiness = sourceStatus === "partial" ? "Partial list - loaded counts"
    : sourceStatus === "loading" ? "Session list loading"
    : sourceStatus === "unavailable" ? "Session list unavailable" : null;
  const attentionLabel = counts
    ? `Needs attention: ${counts.attention}${sourceStatus === "partial" ? " known (partial)" : ""}; ${counts.needsInput} needing input, ${counts.blocked} blocked, ${counts.failed} failed`
    : `Needs attention: filter loaded sessions. ${readiness}`;
  const controls = <>
    <button type="button" data-session-status="attention" aria-pressed={attentionSelected} aria-label={attentionLabel}
      title={attentionLabel} onClick={onToggleAttention}>
      <CircleAlert size={14} aria-hidden="true" /><span>Needs attention</span>
      {counts ? <strong>{counts.attention}</strong> : sourceStatus === "loading" ? "…" : "?"}
    </button>
    {children}
  </>;
  return <section className="session-status-overview" data-source={sourceStatus} aria-label="Loaded live session status">
    <ToolbarCommands variant="counts" context={controls}>
      <div className="session-status-overview-counts">
        <strong className="session-status-overview-heading">Live sessions</strong>
        {readiness && <span>{readiness}</span>}
        {counts && <>
          <span data-session-status="working">Working <strong>{counts.working}</strong></span>
          <span className="session-attention-total">Needs attention <strong>{counts.attention}</strong></span>
          <span data-session-status="idle">Idle <strong>{counts.idle}</strong></span>
          <span data-session-status="capped">Capped <strong>{counts.capped}</strong></span>
          <span data-session-status="other" title="Other or unknown reported statuses">Other <strong>{counts.other}</strong></span>
        </>}
      </div>
    </ToolbarCommands>
  </section>;
}
