import { unverifiedAdviceWarning } from '../advice.ts';
import { useLayoutEffect, useRef } from "react";
import type { ActionRow, ActionsOverviewModel } from "../actionsOverview";
import { attentionDetailLabel, attentionRowLabel } from "../labels";

interface Props {
  model: ActionsOverviewModel;
  focusRequest: number;
  inspected: ActionRow | null;
  onInspectAction: (row: ActionRow | null) => void;
  onFocusHandled: () => void;
  onOpenSession: (id: string) => void;
  onOpenRecommendation: (id: string) => void;
}

const EMPTY_STATE_PRIORITY = ["unavailable", "loading", "partial"] as const;
const EMPTY_STATES = {
  ready: { title: "No current actions", detail: "There are no session items or workspace recommendations to inspect." },
  loading: { title: "Loading actions", detail: "Waiting for the remaining source information." },
  partial: { title: "No actions in available data", detail: "Only part of the source information is available." },
  unavailable: { title: "Actions unavailable", detail: "Some source information could not be loaded." },
};

export default function ActionsOverview({
  model, focusRequest, inspected, onInspectAction, onFocusHandled, onOpenSession, onOpenRecommendation,
}: Props) {
  const root = useRef<HTMLDivElement>(null);
  const current = inspected && !inspected.unavailable
    ? model.rows.find(row => row.key === inspected.key && row.revision === inspected.revision && !row.unavailable)
    : undefined;
  const lastFocusRequest = useRef(0);
  const emptyStatus = EMPTY_STATE_PRIORITY.find(status =>
    status === model.sessionsStatus || status === model.recommendationsStatus) ?? "ready";
  const emptyState = EMPTY_STATES[emptyStatus];

  useLayoutEffect(() => {
    if (!focusRequest || lastFocusRequest.current === focusRequest) return;
    lastFocusRequest.current = focusRequest;
    const first = model.rows.find(row => !row.unavailable);
    onInspectAction(first ?? null);
    onFocusHandled();
    const row = Array.from(root.current?.querySelectorAll<HTMLElement>("[data-action-key]") ?? [])
      .find(element => element.dataset.actionKey === first?.key);
    if (row) {
      row.focus({ preventScroll: true });
      row.scrollIntoView({ block: "nearest" });
    } else {
      root.current?.focus({ preventScroll: true });
    }
  }, [focusRequest, model, onInspectAction, onFocusHandled]);

  useLayoutEffect(() => {
    // Once stale, an inspection requires a new user choice even if identical bytes return.
    if (inspected && !inspected.unavailable && !current && !focusRequest) {
      onInspectAction({ ...inspected, unavailable: true });
    }
  }, [inspected, current, focusRequest, onInspectAction]);

  return <div className="actions-overview" ref={root} tabIndex={-1}>
    <dl className="actions-source-summary" aria-label="Action sources">
      <div><dt>Session attention</dt><dd>{model.sessionCountValue}</dd></div>
      <div><dt>Recommendations</dt><dd>{model.recommendationCountValue}</dd></div>
    </dl>
    {!model.rows.length && <div className="actions-empty" role="status">
      <h3>{emptyState.title}</h3>
      <p>{emptyState.detail}</p>
    </div>}
    {[...new Set(model.rows.map(row => row.group))].map(group => <section key={group} aria-label={group}>
      <h3>{group}</h3>
      {model.rows.filter(row => row.group === group).map(row => {
        const reasonSuffix = row.source === "session" && row.attentionReason
          ? ` · ${attentionRowLabel("needs_you", row.attentionReason)}`
          : "";
        const sourceLabel = (row.source === "session" ? `Session${reasonSuffix}` : "Recommendation")
          + (row.unavailable ? " · Unavailable — refresh pending" : "");
        return <div key={row.key} className="actions-row">
          {row.unverifiedAdvice && <p className="advice-warning" role="note">{unverifiedAdviceWarning}</p>}
          <button type="button" data-action-key={row.key} aria-pressed={current?.key === row.key}
            aria-label={row.title} aria-description={sourceLabel} onClick={() => onInspectAction(row)}>
            <span className="actions-row-title">{row.title}</span>
            <span className="actions-row-source" aria-hidden="true">{sourceLabel}</span>
          </button>
          {current?.key === row.key && <section className="actions-inspection" data-actions-detail aria-label="Inspected action">
            {current.unverifiedAdvice && <p className="advice-warning" role="note">{unverifiedAdviceWarning}</p>}
            <p className="actions-detail-source">
              {current.source === "session"
                ? (current.attentionReason
                  ? `Session · ${attentionDetailLabel("needs_you", current.attentionReason)}`
                  : `Session · ${current.group}`)
                : "Recommendation"}
            </p>
            <h3>{current.title}</h3>
            <p className="actions-detail-summary">{current.summary || "No additional details reported."}</p>
            {current.source === "session"
              ? <button type="button" data-open-live-terminal onClick={() => onOpenSession(current.id)}>Open live terminal</button>
              : <button type="button" onClick={() => onOpenRecommendation(current.id)}>Open recommendation</button>}
          </section>}
        </div>;
      })}
    </section>)}
    {inspected && !current && <div className="actions-inspection" role="status">
      <p>{inspected.unverifiedAdvice ? 'Inspected recommendation' : inspected.title} · Inspected action unavailable or changed. Inspect a current row for updated details.</p>
    </div>}
  </div>;
}
