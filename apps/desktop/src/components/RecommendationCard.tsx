import type { KnownSessionIds } from "../applicationShellHelpers.ts";
import { useEffect, useId, useRef } from "react";
import { adviceIsSupported, isUnverifiedAdvice, unverifiedAdviceWarning } from "../advice.ts";
import type { ObservationDiagnostic, ProposedChange, WorkflowRecommendation } from "../api.ts";
import {
  formatImpact,
  formatPacketEvidence,
  formatPacketReadiness,
  formatProposedChange,
  formatRecommendationUpdateTime,
  formatRecurrence,
  formatTargetSurface,
  improvementHandoffLabel,
  readImprovementIntent,
  readImprovementReference,
  recommendationOrigin,
} from "../taskmaster.ts";
import {
  cardFlags,
  extractEvidencePaths,
  fixButtonTitle,
  formatConceptLabel,
  inProgressMessage,
  ORIGIN_BADGE_LABELS,
} from "../recommendationsPresentation.ts";
import { canDraftRecommendationInNewSession } from "../taskmasterFixHandoff.ts";
import RecommendationEvidence, { EvidenceSessionLink } from "./RecommendationEvidence";
import { RecommendationOutcomeDetails, RecommendationOutcomeSummary } from "./RecommendationOutcome";
import ResurfacedLineage from "./ResurfacedLineage";

export function DiagnosticList({ diagnostics }: Readonly<{ diagnostics: ObservationDiagnostic[] }>) {
  if (diagnostics.length === 0) return null;
  return (
    <div className="recommendations-diagnostics" role="status">
      <strong>Evidence diagnostics</strong>
      {diagnostics.map((diagnostic) => (
        <p key={`${diagnostic.code}-${diagnostic.sessionId ?? "workspace"}`}>{diagnostic.message}</p>
      ))}
    </div>
  );
}

function ProposedChangeBlock({ change }: Readonly<{ change: ProposedChange }>) {
  const view = formatProposedChange(change);
  return (
    <section className="recommendation-proposed-change" aria-label="Proposed change">
      <strong>
        Proposed change <span className="recommendation-proposed-change-note">(model-written hypothesis)</span>
      </strong>
      <p>{view.summary}</p>
      <ul>
        {view.targets.map((target, index) => (
          <li key={`${index}:${target.label}`}>
            {target.label}: {target.instruction}
            {target.sensitive && (
              <span className="recommendation-sensitive-badge" title="Can change hooks, permissions, or CI">
                {" "}Sensitive
              </span>
            )}
          </li>
        ))}
      </ul>
      <p>Verify: {view.verification}</p>
    </section>
  );
}

export default function RecommendationCard({
  recommendation,
  showOriginBadge,
  onDismiss,
  onSelectSession,
  knownSessionIds,
  onFixWithAi,
  onDraftInNewSession,
  canFixWithAi,
  dismissing,
  error,
  focused,
  expanded,
  onToggle,
  focusRequested,
  onFocusHandled,
  refreshing,
  evidenceRevision,
}: Readonly<{
  recommendation: WorkflowRecommendation;
  showOriginBadge: boolean;
  onDismiss: (id: string) => void;
  onSelectSession?: (id: string) => void;
  knownSessionIds?: KnownSessionIds;
  onFixWithAi?: (recommendation: WorkflowRecommendation) => void;
  onDraftInNewSession?: (recommendation: WorkflowRecommendation) => void;
  canFixWithAi: boolean;
  dismissing: boolean;
  error?: string;
  focused?: boolean;
  expanded: boolean;
  onToggle: () => void;
  focusRequested: boolean;
  onFocusHandled: () => void;
  refreshing: boolean;
  evidenceRevision: number;
}>) {
  const detailId = useId();
  const disclosure = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    if (!focusRequested) return;
    const active = typeof document !== "undefined" ? document.activeElement : null;
    if (
      disclosure.current
      && (active === document.body || active?.matches?.("[data-shell-page-heading]"))
    ) {
      disclosure.current.focus?.({ preventScroll: true });
      disclosure.current.scrollIntoView?.({ block: "nearest" });
    }
    onFocusHandled();
  }, [focusRequested, onFocusHandled]);

  if (!adviceIsSupported(recommendation)) {
    return (
      <article className="recommendation-card">
        <p role="alert">This recommendation requires an updated advice protocol.</p>
      </article>
    );
  }

  const improvement = recommendation.workflowImprovement;
  const origin = recommendationOrigin(recommendation.dedupeKey);
  const isBrainV2 = recommendation.dedupeKey.startsWith("brain:v2:") || Boolean(recommendation.brainAnalysis);
  const conceptIds = recommendation.brainAnalysis?.conceptIds ?? [];
  const evidencePaths = extractEvidencePaths(recommendation);
  const verificationHint = recommendation.brainAnalysis?.verificationHint ?? null;
  const intent = readImprovementIntent(recommendation.assessment);
  const redacted = recommendation.assessment?.accessRedacted === true;
  const benefitText = improvement.expectedBenefit?.trim() || "";
  const summaryText = recommendation.summary?.trim() || benefitText;
  const disclosureLabel = expanded ? "Hide details" : "Show details";
  const showNonProposedStatus = recommendation.status !== "proposed";
  const isInProgress = recommendation.status === "accepted" || recommendation.status === "executing";
  const { unsupportedIntent, hasRichEvidence } = cardFlags(
    recommendation,
    intent,
    readImprovementReference(recommendation.assessment)?.version ?? 0,
  );
  const canDraftInNewSession = Boolean(onDraftInNewSession) && !unsupportedIntent && canDraftRecommendationInNewSession(recommendation);

  return (
    <article
      data-recommendation-id={recommendation.id}
      aria-busy={refreshing}
      className={`recommendation-card${focused ? " recommendation-card--focused" : ""}${refreshing ? " recommendation-card--refreshing" : ""}`}
    >
      {isUnverifiedAdvice(recommendation) && (
        <p className="advice-warning" role="note">{unverifiedAdviceWarning}</p>
      )}

      <header className="recommendation-card-header">
        <div className="recommendation-card-heading">
          <h3>{recommendation.title}</h3>
          <div className="recommendation-card-badges">
            {showOriginBadge && origin && (
              <span className={`recommendation-origin recommendation-origin--${origin}`}>
                {ORIGIN_BADGE_LABELS[origin]}
              </span>
            )}
            {showNonProposedStatus && (
              <span className={`recommendation-status recommendation-status--${recommendation.status}`}>
                {recommendation.status}
              </span>
            )}
          </div>
        </div>
        <span className={`recommendation-impact recommendation-impact--${recommendation.priority}`}>
          {formatImpact(recommendation.priority)}
        </span>
      </header>

      <div className="recommendation-card-meta">
        {conceptIds.length > 0 ? (
          <span className="recommendation-concepts">
            Improves: {conceptIds.map(formatConceptLabel).join(", ")}
          </span>
        ) : (
          <span className="recommendation-target">{formatTargetSurface(improvement.targetSurface)}</span>
        )}
        {origin === "observations" && improvement.recurrenceCount > 0 && (
          <span className="recommendation-recurrence">{formatRecurrence(recommendation)}</span>
        )}
        <span className="recommendation-updated">
          Updated {formatRecommendationUpdateTime(recommendation.updatedAt)}
        </span>
      </div>

      {summaryText && <p className="recommendation-summary">{summaryText}</p>}

      {isInProgress && (
        <div className="recommendation-handling-session">
          <p>{inProgressMessage(recommendation.status)}</p>
          {recommendation.targetSessionId && knownSessionIds?.has(recommendation.targetSessionId) && onSelectSession ? (
            <button type="button" onClick={() => onSelectSession(recommendation.targetSessionId!)}>
              Open handling session
            </button>
          ) : (
            <p>Handling session unavailable</p>
          )}
        </div>
      )}

      <RecommendationOutcomeSummary recommendation={recommendation} />

      {redacted && (
        <p className="recommendation-card-warning" role="note">
          Evidence access changed. This recommendation cannot be approved or dismissed.
        </p>
      )}

      {unsupportedIntent && (
        <p className="recommendation-card-warning" role="alert">
          Unsupported improvement intent. This recommendation cannot be approved.
        </p>
      )}

      {error && <p className="recommendation-error" role="alert">{error}</p>}
      {dismissing && <p role="status">Dismissing…</p>}

      <div className="recommendation-card-footer">
        <button
          ref={disclosure}
          className="recommendation-expand"
          type="button"
          aria-expanded={expanded}
          aria-controls={detailId}
          aria-label={refreshing ? disclosureLabel : `${disclosureLabel} for ${recommendation.title}`}
          onClick={onToggle}
        >
          {disclosureLabel}
        </button>

        {recommendation.status === "proposed" && !redacted && (
          <div className="recommendation-actions">
            <button
              className="recommendation-fix"
              type="button"
              disabled={refreshing || dismissing || !canFixWithAi || unsupportedIntent}
              title={fixButtonTitle(unsupportedIntent, canFixWithAi)}
              onClick={() => onFixWithAi?.(recommendation)}
            >
              {unsupportedIntent ? "Unsupported recommendation" : improvementHandoffLabel(intent ?? undefined)}
            </button>
            {canDraftInNewSession && (
              <button
                className="recommendation-draft-session"
                type="button"
                disabled={refreshing || dismissing}
                onClick={() => onDraftInNewSession?.(recommendation)}
              >
                Draft in New session…
              </button>
            )}
            <button
              className="recommendation-dismiss"
              type="button"
              disabled={refreshing || dismissing}
              onClick={() => onDismiss(recommendation.id)}
            >
              {dismissing ? "Dismissing…" : "Dismiss"}
            </button>
          </div>
        )}
      </div>

      <div id={detailId} className="recommendation-details" hidden={!expanded}>
        {expanded && (
          <>
            <RecommendationOutcomeDetails
              recommendation={recommendation}
              knownSessionIds={knownSessionIds}
              onSelectSession={onSelectSession}
            />
            <ResurfacedLineage
              recommendation={recommendation}
              refreshing={refreshing}
              evidenceRevision={evidenceRevision}
            />

            {improvement.proposedImprovement && (
              <div className="recommendation-detail-section">
                <strong>Proposed improvement</strong>
                <p className="recommendation-proposal">{improvement.proposedImprovement}</p>
              </div>
            )}

            {benefitText && benefitText !== summaryText && (
              <div className="recommendation-detail-section">
                <strong>
                  {recommendation.status === "completed" ? "Originally expected benefit" : "Expected benefit"}
                </strong>
                <p>{benefitText}</p>
              </div>
            )}

            {verificationHint && (
              <div className="recommendation-detail-section">
                <strong>Verification</strong>
                <p>{verificationHint}</p>
              </div>
            )}

            {isBrainV2 && evidencePaths.length > 0 && (
              <div className="recommendation-detail-section">
                <strong>Repository evidence</strong>
                <ul className="recommendation-evidence-paths">
                  {evidencePaths.map((path) => (
                    <li key={path}><code>{path}</code></li>
                  ))}
                </ul>
              </div>
            )}

            {recommendation.reason.length > 0 && (
              <div className="recommendation-detail-section">
                <strong>Rationale</strong>
                <p className="recommendation-reason">{recommendation.reason.join(" ")}</p>
              </div>
            )}

            {recommendation.proposedChange && <ProposedChangeBlock change={recommendation.proposedChange} />}

            {recommendation.status !== "completed" && recommendation.completionPacket && (
              <section className="completion-packet" aria-label="Completion packet">
                <div className="completion-packet-header">
                  <strong>Completion packet</strong>
                  <span className="recommendation-status">
                    {formatPacketReadiness(recommendation.completionPacket.readiness)}
                  </span>
                </div>
                <p>{formatPacketEvidence(recommendation.completionPacket)}</p>
                <p>
                  Observed {recommendation.completionPacket.observedAt} · revision {recommendation.completionPacket.revision}
                </p>
              </section>
            )}

            {!isBrainV2 && recommendation.rollupMemberIds.length > 0 && (
              <p className="recommendation-rollup-meta">
                Rollup of {recommendation.rollupMemberIds.length} exact families · {formatRecurrence(recommendation)}
                {recommendation.rollupGeneration === null ? "" : ` · Generation ${recommendation.rollupGeneration}`}
              </p>
            )}

            {!isInProgress && (recommendation.sourceSessionIds.length > 0 || improvement.affectedSessionIds.length > 0) && (
              <div className="recommendation-sessions" aria-label="Source sessions">
                {[...new Set([...recommendation.sourceSessionIds, ...improvement.affectedSessionIds])].map((sessionId) => (
                  <EvidenceSessionLink
                    key={sessionId}
                    sessionId={sessionId}
                    label="Source session"
                    knownSessionIds={knownSessionIds}
                    onSelectSession={onSelectSession}
                  />
                ))}
              </div>
            )}

            {(!isBrainV2 || hasRichEvidence) && (
              <RecommendationEvidence
                recommendation={recommendation}
                onSelectSession={onSelectSession}
                knownSessionIds={knownSessionIds}
                refreshing={refreshing}
                evidenceRevision={evidenceRevision}
              />
            )}
          </>
        )}
      </div>
    </article>
  );
}
