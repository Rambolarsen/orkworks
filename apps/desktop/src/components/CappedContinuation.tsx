import type { ProviderRuntimeResponse } from "../api";
import type { HarnessConfig } from "../harnessTypes";
import { cappedContinuation, type CapacitySession } from "../cappedContinuation";
import { isHandoverNoteStale, STALE_HANDOVER_NOTE_MS } from "../ordinaryContinuation";
import { nextRelativeTimeRefreshMs, relativeTime } from "../labels";
import { useStableRelativeTimeNow } from "../useStableRelativeTimeNow";
import Button from "./Button";

interface Props {
  predecessorId: string;
  sessions: readonly CapacitySession[];
  checkpointAt?: string;
  selectable: HarnessConfig[];
  selectedId: string;
  providerRuntime: ProviderRuntimeResponse | null;
  detecting: boolean;
  busy: boolean;
  onStartClaude?: (button: HTMLButtonElement) => void;
  canStartClaude: boolean;
  onSwitch: (id: string) => void;
}

function age(timestamp: string | undefined, now: Date) {
  if (!timestamp || Date.parse(timestamp) > now.getTime()) return "age unknown";
  return relativeTime(timestamp, now) || "age unknown";
}

export default function CappedContinuation({
  predecessorId, sessions, checkpointAt, selectable, selectedId, providerRuntime, detecting, busy, onSwitch, onStartClaude, canStartClaude,
}: Props) {
  const advice = cappedContinuation(predecessorId, sessions, selectable, providerRuntime?.providers ?? null);
  const now = useStableRelativeTimeNow(current => {
    if (!advice) return null;
    const cap = nextRelativeTimeRefreshMs(advice.detectedAt, current);
    const note = nextRelativeTimeRefreshMs(checkpointAt, current);
    const staleAt = checkpointAt && !isHandoverNoteStale(checkpointAt, current.getTime())
      ? Date.parse(checkpointAt) + STALE_HANDOVER_NOTE_MS - current.getTime()
      : null;
    const delays = [cap, note, staleAt !== null && Number.isFinite(staleAt) && staleAt > 0 ? staleAt : null]
      .filter((delay): delay is number => delay !== null);
    return delays.length ? Math.min(...delays) : null;
  });
  if (!advice) return null;
  const { alternative, candidates, detectedAt, inherited } = advice;
  const sourceName = selectable.find(tool => tool.id === advice.sourceId)?.name ?? "Previous tool";
  const selected = candidates.some(tool => tool.id === selectedId);
  return (
    <div className="new-session-workspace-context" data-capped-continuation role="status">
      <div>
        {sourceName} · {inherited ? "Inherited cap" : "Cap detected"} · {age(detectedAt, now)} · {" "}
        {checkpointAt
          ? `Checkpoint: ${age(checkpointAt, now)}${isHandoverNoteStale(checkpointAt, now.getTime()) ? " (stale — verify before use)" : ""}`
          : "No dated checkpoint. Review the handover."}
      </div>
      {!providerRuntime ? "Capacity unverified. Check tool usage or choose a coding tool manually."
        : detecting && !alternative ? "Checking installed coding tools…" : !alternative
        ? "No alternative to suggest. Check tool usage or enable another coding tool in Settings."
        : <>
          {!selected && <Button size="sm" disabled={busy} onClick={() => onSwitch(alternative.id)}>
            Switch to {alternative.name}
          </Button>}
          {onStartClaude && <Button size="sm" disabled={busy || !canStartClaude}
            onClick={event => onStartClaude(event.currentTarget)}>
            Start with Claude Code
          </Button>}
          {" "}Remaining quota unknown. Review before starting.
        </>}
    </div>
  );
}
