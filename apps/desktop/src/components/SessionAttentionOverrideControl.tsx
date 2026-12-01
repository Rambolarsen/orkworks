import { useEffect, useLayoutEffect, useRef, useState } from "react";
import {
  isManualAttention,
  MANUAL_ATTENTION_OPTIONS,
  manualAttentionFromObservedStatus,
  type SessionAttentionOverrideRequest,
} from "../sessionAttentionOverrideTypes";

export default function SessionAttentionOverrideControl({
  sessionId,
  workspaceIdentity,
  attention,
  observedStatus,
  attentionSource,
  onUpdated,
}: Readonly<{
  sessionId: string;
  workspaceIdentity: string;
  attention?: string;
  observedStatus?: string;
  attentionSource?: string;
  onUpdated?: () => void;
}>) {
  const userOverride = attentionSource === "user";
  let derivedValue = "automatic";
  if (userOverride) {
    const manual = isManualAttention(attention) ? attention : manualAttentionFromObservedStatus(observedStatus);
    derivedValue = manual ?? "automatic";
  }
  const isCapped = attention === "capped";
  const [selected, setSelected] = useState<string>(derivedValue);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState("");
  const mounted = useRef(true);
  const busy = useRef(false);

  useLayoutEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  useEffect(() => {
    setSelected(derivedValue);
  }, [derivedValue]);

  const invoke = window.orkworks?.sessionAttentionOverride;
  if (typeof invoke !== "function") return null;

  const isManual = selected !== "automatic" || userOverride;

  async function applySelection(nextValue: string) {
    if (busy.current || !invoke) return;
    const automatic = nextValue === "automatic";
    const restoringOverride = automatic && userOverride;
    if (nextValue === selected && !restoringOverride) return;
    if (!automatic && !isManualAttention(nextValue)) {
      throw new Error("Invalid status override.");
    }
    const request: SessionAttentionOverrideRequest = automatic
      ? { sessionId, workspaceIdentity, action: "automatic" }
      : { sessionId, workspaceIdentity, action: "set", attention: nextValue };
    const previous = selected;
    busy.current = true;
    setPending(true);
    setError("");
    setSelected(nextValue);
    try {
      const result = await invoke(request);
      if (!mounted.current) return;
      const confirmedAttention = result.attention ?? undefined;
      setSelected(!result.automatic && isManualAttention(confirmedAttention) ? confirmedAttention : "automatic");
      onUpdated?.();
    } catch (err) {
      if (mounted.current) {
        setSelected(previous);
        setError(err instanceof Error ? err.message : "Could not update session status.");
      }
    } finally {
      busy.current = false;
      if (mounted.current) setPending(false);
    }
  }

  return (
    <div className="session-status-override" data-session-status-override>
      <div className="session-detail-label">Status override</div>
      <div className="session-status-override-controls">
        <select
          aria-label="Session status override"
          data-status-override-select
          value={selected}
          disabled={pending}
          onChange={(event) => {
            void applySelection(event.target.value);
          }}
        >
          <option value="automatic">Automatic (observed)</option>
          {MANUAL_ATTENTION_OPTIONS.map((option) => (
            <option key={option.value} value={option.value}>
              {option.label}
            </option>
          ))}
        </select>
        {isManual && (
          <button
            type="button"
            data-status-override-restore
            disabled={pending}
            onClick={() => {
              void applySelection("automatic");
            }}
          >
            {pending ? "Saving…" : "Restore automatic"}
          </button>
        )}
      </div>
      {isManual && (
        <p className="session-title-help">
          {isCapped
            ? "Usage-limit Capped takes precedence over the displayed status until capacity resets; your manual override remains saved until you restore automatic observation or the session ends."
            : "Manual status stays active until you restore automatic observation or the session ends."}
        </p>
      )}
      {error && <p role="alert">{error}</p>}
    </div>
  );
}
