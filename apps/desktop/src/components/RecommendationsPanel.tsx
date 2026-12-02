import { adviceIsSupported, isUnverifiedAdvice, unverifiedAdviceWarning } from '../advice.ts';
import { getAdviceRunStatus, requestAdviceAnalysis, requestAdviceAssessment } from '../adviceApi.ts';
import ReadinessRecommendation from "./ReadinessRecommendation";
import type { ReadinessSnapshot } from "../readiness";
import ReadinessPanel from "./ReadinessPanel";
import { useActionsRecommendations, type ActionsRecommendationSnapshot } from "../useActionsRecommendations";
import { useCallback, useEffect, useId, useRef, useState } from "react";
import {
  ApiError,
  dismissTaskmasterRecommendation,
  getAdviceRecommendation as getTaskmasterRecommendation,
  runAdviceAudit as runTaskmasterAudit,
  type ObservationDiagnostic,
  type ProposedChange,
  type WorkflowRecommendation,
} from "../api.ts";
import {
  formatImpact,
  formatPacketEvidence,
  formatPacketReadiness,
  formatProposedChange,
  formatRecurrence,
  formatTargetSurface,
  recommendationOrigin,
  filterPanelRecommendations,
  panelEmptyMessage,
  type PanelOriginFilter,
  type PanelProblemAreaFilter,
  problemAreaFilters,
  problemAreaLabels,
  recommendationProblemAreas,
  recommendationProblemAreaGroup,
  recommendationProblemAreaCounts,
} from "../taskmaster.ts";
import {
  formatTaskmasterAssessmentAction,
  formatTaskmasterAnalysisAction,
  shouldFocusAssessmentRecommendation,
  taskmasterAnalysisRequestBusy,
  taskmasterAssessmentRequestBusy,
  taskmasterAssessmentForWorkspace,
  type TaskmasterRunStatus,
} from "../taskmasterSettings.ts";
import { analysisStatusAdvanced } from "../taskmasterAnalysisFeedback.ts";
import TaskmasterAnalysisStatus from "./TaskmasterAnalysisStatus";
import EmptyState from "./EmptyState";
import CleanupAuditBlock from "./CleanupAuditBlock";
import RecommendationEvidence from "./RecommendationEvidence";
import TaskmasterAssessmentSummary from "./TaskmasterAssessmentSummary";
import RecommendationMenu from "./RecommendationMenu";
import { improvementHandoffLabel, readImprovementIntent, readImprovementReference } from "../improvement";

interface RecommendationsPanelProps {
  recommendationSource?: ActionsRecommendationSnapshot;
  hasWorkspace: boolean;
  workspacePath: string | null;
  taskmasterReady: boolean;
  canFixWithAi: boolean;
  onSelectSession?: (id: string) => void;
  onFixWithAi?: (recommendation: WorkflowRecommendation) => void;
  onRunCleanup?: (recommendation: WorkflowRecommendation) => void | PromiseLike<unknown>;
  focusedRecommendationId?: string | null;
  expandedRecommendationId: string | null;
  onToggleRecommendation: (id: string) => void;
  focusRecommendationId: string | null;
  onRecommendationFocusHandled: (id: string) => void;
  onOpenSettings?: () => void;
}

const originLabels: Record<PanelOriginFilter, string> = {
  all: "All",
  analysis: "Analysis",
  observations: "Observations",
  cleanup: "Cleanup",
};

function isActiveBrainRecommendation(recommendation: WorkflowRecommendation): boolean {
  return recommendationOrigin(recommendation.dedupeKey) === "analysis"
    && recommendation.type === "improve_workflow"
    && (recommendation.status === "proposed"
      || recommendation.status === "accepted"
      || recommendation.status === "executing");
}

function activeRecommendationMessage(recommendation: WorkflowRecommendation): string {
  return recommendation.status === "proposed"
    ? "A Brain recommendation is already waiting. Implement it with Fix with AI before requesting another analysis."
    : "A Brain recommendation is already being handled. Complete it before requesting another analysis.";
}

function DiagnosticList({ diagnostics }: { diagnostics: ObservationDiagnostic[] }) {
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

function ProposedChangeBlock({ change }: { change: ProposedChange }) {
  const view = formatProposedChange(change);
  return (
    <section className="recommendation-proposed-change" aria-label="Proposed change">
      <strong>Proposed change <span className="recommendation-proposed-change-note">(model-written hypothesis)</span></strong>
      <p>{view.summary}</p>
      <ul>
        {view.targets.map((target, index) => (
          <li key={`${index}:${target.label}`}>
            {target.label}: {target.instruction}
            {target.sensitive && <span className="recommendation-sensitive-badge" title="Can change hooks, permissions, or CI"> Sensitive</span>}
          </li>
        ))}
      </ul>
      <p>Verify: {view.verification}</p>
    </section>
  );
}

function RecommendationCard({
  recommendation,
  readinessSnapshots,
  onOpenReadiness,
  onDismiss,
  onSelectSession,
  onFixWithAi,
  onRunCleanup,
  canFixWithAi,
  dismissing,
  cleanupRunning,
  error,
  focused, expanded, onToggle, focusRequested, onFocusHandled,
}: {
  recommendation: WorkflowRecommendation;
  readinessSnapshots: ReadinessSnapshot[];
  onOpenReadiness: (id: string) => void;
  onDismiss: (id: string) => void;
  onSelectSession?: (id: string) => void;
  onFixWithAi?: (recommendation: WorkflowRecommendation) => void;
  onRunCleanup?: (recommendation: WorkflowRecommendation) => void;
  canFixWithAi: boolean;
  dismissing: boolean;
  cleanupRunning: boolean;
  error?: string;
  focused?: boolean;
  expanded: boolean;
  onToggle: () => void;
  focusRequested: boolean;
  onFocusHandled: () => void;
}) {
  const detailId = useId();
  const disclosure = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (!focusRequested) return;
    const active = document.activeElement;
    // Do not steal focus if the user moved to another control while the
    // requested record was being loaded.
    if (disclosure.current && (active === document.body || active?.matches("[data-shell-page-heading]"))) {
      disclosure.current.focus({ preventScroll: true });
      disclosure.current.scrollIntoView({ block: "nearest" });
    }
    onFocusHandled();
  }, [focusRequested, onFocusHandled]);
  if (!adviceIsSupported(recommendation)) return <article className="recommendation-card"><p role="alert">This recommendation requires an updated advice protocol.</p></article>;
  const improvement = recommendation.workflowImprovement;
  const intent = readImprovementIntent(recommendation.assessment);
  const unsupportedIntent = intent === null || ([2,3].includes(readImprovementReference(recommendation.assessment)?.version ?? 0) && Boolean(recommendation.completionPacket));
  const origin = recommendationOrigin(recommendation.dedupeKey);
  const isCleanup = recommendation.type === "cleanup";
  const confidence = ["low", "medium", "high"].includes(recommendation.confidence)
    ? `${formatImpact(recommendation.confidence)} confidence` : "Unknown confidence";
  const benefit = typeof improvement.expectedBenefit === "string" ? improvement.expectedBenefit.trim() : "";
  const sensitive = recommendation.proposedChange?.targets.some(target => target.sensitive);
  return (
    <article className={`recommendation-card${focused ? " recommendation-card--focused" : ""}`}>
      {isUnverifiedAdvice(recommendation) && <p className="advice-warning" role="note">{unverifiedAdviceWarning}</p>}
      <header className="recommendation-card-header">
        <div>
          <h3>{recommendation.title}</h3>
          {!isCleanup && <span className="recommendation-target">{formatTargetSurface(improvement.targetSurface)}</span>}
          {origin && (
            <span className={`recommendation-origin recommendation-origin--${origin}`}>
              {originLabels[origin]}
            </span>
          )}
        </div>
        <span className={`recommendation-impact recommendation-impact--${recommendation.priority}`}>
          {formatImpact(recommendation.priority)} impact
        </span>
      </header>
      <p className="recommendation-area-note">Areas: {recommendationProblemAreas(recommendation).map(area => problemAreaLabels[area]).join(", ")}</p>

      <div className="recommendation-status-row">
        <span className={`recommendation-status recommendation-status--${recommendation.status}`}>
          {recommendation.status}
        </span>
        <span>{confidence}</span>
        <span className="recommendation-updated">Updated {recommendation.updatedAt}</span>
      </div>
      {intent === "investigation" && <p className="recommendation-card-warning">Investigation only. Use Investigate with AI to report findings; do not implement changes.</p>}
      {(benefit || !isCleanup) && <p className={`recommendation-benefit${expanded ? " recommendation-benefit--expanded" : ""}`}>Expected benefit: {benefit || "Not reported"}</p>}
      {sensitive && <p className="recommendation-card-warning">Sensitive proposed changes · review before approval.</p>}
      {recommendation.completionPacket && <p className="recommendation-card-warning">
        Completion packet: {formatPacketReadiness(recommendation.completionPacket.readiness)}
      </p>}
      {!isCleanup && unsupportedIntent && <p className="recommendation-card-warning" role="alert">Unsupported improvement intent. This recommendation cannot be approved.</p>}
      {error && <p className="recommendation-error" role="alert">{error}</p>}
      {(dismissing || cleanupRunning) && <p role="status">{dismissing ? "Dismissing…" : "Running cleanup…"}</p>}
      <button ref={disclosure} className="recommendation-expand" type="button" aria-expanded={expanded} aria-controls={detailId}
        aria-label={`${expanded ? "Hide" : "Show"} details for ${recommendation.title}`} onClick={onToggle}>
        {expanded ? "Hide details" : "Show details"}
      </button>
      <div id={detailId} hidden={!expanded}>
        {expanded && <>
          <ReadinessRecommendation recommendation={recommendation} snapshots={readinessSnapshots} onOpen={onOpenReadiness} />
          {intent === "investigation" ? (
            <RecommendationEvidence recommendation={recommendation} onSelectSession={onSelectSession} />
          ) : <>
            <p className="recommendation-proposal">{improvement.proposedImprovement}</p>
            <p className="recommendation-reason">{recommendation.reason.join(" ")}</p>
            {isCleanup
              ? <CleanupAuditBlock recommendation={recommendation} />
              : <WorkflowEvidenceBlocks
                  recommendation={recommendation}
                  improvement={improvement}
                  onSelectSession={onSelectSession}
                />}
          </>}
          {recommendation.status === "proposed" && (
            <div className="recommendation-actions">
              {isCleanup ? (
                <button
                  className="recommendation-fix"
                  type="button"
                  disabled={dismissing || cleanupRunning}
                  onClick={() => onRunCleanup?.(recommendation)}
                >
                  {cleanupRunning ? "Running…" : "Run cleanup"}
                </button>
              ) : (
                <button
                  className="recommendation-fix"
                  type="button"
                  disabled={dismissing || !canFixWithAi || unsupportedIntent}
                  title={unsupportedIntent ? "This recommendation uses an unsupported improvement intent" : canFixWithAi ? undefined : "Open a session to send this fix to"}
                  onClick={() => onFixWithAi?.(recommendation)}
                >
                  {unsupportedIntent ? "Unsupported recommendation" : improvementHandoffLabel(intent ?? undefined)}
                </button>
              )}
              <button className="recommendation-dismiss" type="button" disabled={dismissing || cleanupRunning} onClick={() => onDismiss(recommendation.id)}>
                {dismissing ? "Dismissing…" : "Dismiss"}
              </button>
            </div>
          )}
        </>}
      </div>
    </article>
  );
}

function WorkflowEvidenceBlocks({
  recommendation,
  improvement,
  onSelectSession,
}: {
  recommendation: WorkflowRecommendation;
  improvement: WorkflowRecommendation["workflowImprovement"];
  onSelectSession?: (id: string) => void;
}) {
  return (
    <>
      <ResurfacedLineage recommendation={recommendation} />
      {recommendation.rollupMemberIds.length > 0 && (
        <p className="recommendation-rollup-meta">
          Rollup of {recommendation.rollupMemberIds.length} exact families · {formatRecurrence(recommendation)}
          {recommendation.rollupGeneration === null ? "" : ` · Generation ${recommendation.rollupGeneration}`}
        </p>
      )}
      {recommendation.proposedChange && <ProposedChangeBlock change={recommendation.proposedChange} />}
      <dl className="recommendation-facts">
        <div><dt>{recommendation.rollupMemberIds.length > 0 ? "Combined evidence" : "Evidence origin"}</dt><dd>{recommendation.evidence.length ? formatRecurrence(recommendation) : "Repository discovery"}</dd></div>
      </dl>
      {recommendation.completionPacket && (
        <section className="completion-packet" aria-label="Completion packet">
          <div className="completion-packet-header">
            <strong>Completion packet</strong>
            <span className="recommendation-status">{formatPacketReadiness(recommendation.completionPacket.readiness)}</span>
          </div>
          <p>{formatPacketEvidence(recommendation.completionPacket)}</p>
          <p>Observed {recommendation.completionPacket.observedAt} · revision {recommendation.completionPacket.revision}</p>
          {(recommendation.completionPacket.missingEvidence.length > 0 || recommendation.completionPacket.conflictingEvidence.length > 0) && (
            <ul>
              {[...recommendation.completionPacket.missingEvidence, ...recommendation.completionPacket.conflictingEvidence].map((issue, index) => (
                <li key={`${issue.kind}-${index}`}>{issue.kind}: {issue.detail}</li>
              ))}
            </ul>
          )}
        </section>
      )}
      <div className="recommendation-sessions">
        {improvement.affectedSessionIds.map((sessionId) => (
          <button key={sessionId} type="button" onClick={() => onSelectSession?.(sessionId)}>
            Session {sessionId.slice(0, 8)}
          </button>
        ))}
      </div>
      <RecommendationEvidence recommendation={recommendation} onSelectSession={onSelectSession} />
    </>
  );
}

function RecommendationsPanel({ recommendationSource, hasWorkspace, workspacePath, taskmasterReady, canFixWithAi, onSelectSession, onFixWithAi, onRunCleanup, focusedRecommendationId, expandedRecommendationId, onToggleRecommendation, focusRecommendationId, onRecommendationFocusHandled, onOpenSettings }: RecommendationsPanelProps) {
  const ownSource = useActionsRecommendations(workspacePath ?? "", !recommendationSource && hasWorkspace && taskmasterReady, workspacePath ?? "");
  const source = recommendationSource ?? ownSource;
  const refreshList = source.refresh;
  const [recommendations, setRecommendations] = useState<WorkflowRecommendation[]>([]);
  const [originFilter, setOriginFilter] = useState<PanelOriginFilter>("all");
  const [problemAreaFilter, setProblemAreaFilter] = useState<PanelProblemAreaFilter>("all");
  const [groupByArea, setGroupByArea] = useState(false);
  useEffect(() => {
    setOriginFilter("all");
    setProblemAreaFilter("all");
    setGroupByArea(false);
  }, [source.scope]);
  const [diagnostics, setDiagnostics] = useState<ObservationDiagnostic[]>([]);
  const [error, setError] = useState<string>();
  const [dismissing, setDismissing] = useState<string>();
  const [dismissErrors, setDismissErrors] = useState<Record<string, string>>({});
  const [cleanupRunning, setCleanupRunning] = useState<string>();
  const [cleanupErrors, setCleanupErrors] = useState<Record<string, string>>({});
  const [analysisBusy, setAnalysisBusy] = useState(false);
  const [analysisRequestBaseline, setAnalysisRequestBaseline] = useState<TaskmasterRunStatus | null>(null);
  const [analysisMessage, setAnalysisMessage] = useState<string>();
  const [analysisError, setAnalysisError] = useState<string>();
  const [assessmentBusy, setAssessmentBusy] = useState(false);
  const [readinessBusy, setReadinessBusy] = useState(false);
  const [readinessSnapshots, setReadinessSnapshots] = useState<ReadinessSnapshot[]>([]);
  const [readinessSource, setReadinessSource] = useState<{ snapshotId: string }>();
  useEffect(() => { setReadinessSnapshots([]); setReadinessSource(undefined); }, [workspacePath]);
  const [assessmentMessage, setAssessmentMessage] = useState<string>();
  const [assessmentError, setAssessmentError] = useState<string>();
  const [auditBusy, setAuditBusy] = useState(false);
  const [auditNotice, setAuditNotice] = useState<{ message: string; recommendationId?: string }>();
  const [auditError, setAuditError] = useState<string>();
  const [blockedRecommendation, setBlockedRecommendation] = useState<WorkflowRecommendation>();
  const [blockedRecommendationId, setBlockedRecommendationId] = useState<string>();
  const [blockedRecommendationRecoveryAllowed, setBlockedRecommendationRecoveryAllowed] = useState(false);
  const [runStatus, setRunStatus] = useState<TaskmasterRunStatus | null>(null);
  const [runStatusError, setRunStatusError] = useState<string>();
  const refreshGeneration = useRef(0);
  const workspaceGeneration = useRef(0);
  const surfacedAssessmentRecommendationIds = useRef(new Set<string>());
  const workspacePathRef = useRef(workspacePath);
  const trackedWorkspacePath = useRef(workspacePath);
  const [loadedWorkspacePath, setLoadedWorkspacePath] = useState<string | null>(null);
  workspacePathRef.current = workspacePath;

  const runStatusGeneration = useRef(0);
  const refreshRunStatus = useCallback((baseUrl: string) => {
    const generation = ++runStatusGeneration.current;
    void getAdviceRunStatus(workspacePath ?? "").then((status) => {
      if (generation !== runStatusGeneration.current || workspacePathRef.current !== workspacePath) return;
      if (status.workspacePath !== workspacePath) { setRunStatus(null); setRunStatusError(undefined); return; }
      setRunStatus(status);
      setRunStatusError(undefined);
      if (status.latestManualRequest) setAnalysisMessage(undefined);
      const recommendationId = status.assessment?.report?.recommendationId;
      if (recommendationId) {
        void getTaskmasterRecommendation(baseUrl, recommendationId, workspacePath ?? "").then((recommendation) => {
          if (generation !== runStatusGeneration.current || workspacePathRef.current !== workspacePath) return;
          setRecommendations((current) => current.some((item) => item.id === recommendation.id)
            ? current : [...current, recommendation]);
          if (
            isActiveBrainRecommendation(recommendation)
            && shouldFocusAssessmentRecommendation(
              recommendation.id,
              recommendation.status,
              surfacedAssessmentRecommendationIds.current,
            )
          ) {
            setOriginFilter("analysis");
            setProblemAreaFilter("all");
          }
        }).catch(() => undefined);
      }
    }).catch((cause: unknown) => {
      if (generation === runStatusGeneration.current && workspacePathRef.current === workspacePath) { setRunStatus(null); setRunStatusError(cause instanceof Error ? cause.message : "Couldn't load analysis status."); }
    });
  }, [workspacePath]);

  useEffect(() => {
    if (!hasWorkspace || !taskmasterReady) { ++runStatusGeneration.current; return; }
    let cancelled = false;
    void window.orkworks.getBackendUrl().then(baseUrl => {
      if (!cancelled) refreshRunStatus(baseUrl);
    }).catch(() => { if (!cancelled) setRunStatusError("Couldn't load analysis status."); });
    return () => { cancelled = true; ++runStatusGeneration.current; };
  }, [hasWorkspace, taskmasterReady, workspacePath, refreshRunStatus, source.revision]);

  const refresh = useCallback(async ({ provided, afterPending = false }: { provided?: Awaited<ReturnType<typeof refreshList>>; afterPending?: boolean } = {}) => {
    if (!hasWorkspace || !taskmasterReady) return;
    const generation = ++refreshGeneration.current;
    try {
      const baseUrl = await window.orkworks.getBackendUrl();
      if (!hasWorkspace || !taskmasterReady || generation !== refreshGeneration.current || workspacePathRef.current !== workspacePath) return;
      if (!provided) refreshRunStatus(baseUrl);
      const response = provided ?? await refreshList(afterPending);
      let nextRecommendations = response.recommendations;
      if (blockedRecommendationId) {
        try {
          const blocked = await getTaskmasterRecommendation(baseUrl, blockedRecommendationId, workspacePath ?? "");
          if (generation !== refreshGeneration.current || workspacePathRef.current !== workspacePath) return;
          if (isActiveBrainRecommendation(blocked)) {
            setBlockedRecommendation(blocked);
          } else {
            setBlockedRecommendation(undefined);
            setBlockedRecommendationId(undefined);
            setBlockedRecommendationRecoveryAllowed(false);
            setAnalysisMessage(undefined);
          }
        } catch (cause) {
          if (cause instanceof ApiError && cause.status === 404) {
            if (generation !== refreshGeneration.current || workspacePathRef.current !== workspacePath) return;
            setBlockedRecommendation(undefined);
            setBlockedRecommendationId(undefined);
            setBlockedRecommendationRecoveryAllowed(false);
            setAnalysisMessage(undefined);
          }
        }
      }
      if (
        focusedRecommendationId
        && !nextRecommendations.some((item) => item.id === focusedRecommendationId)
      ) {
        try {
          const detail = await getTaskmasterRecommendation(baseUrl, focusedRecommendationId, workspacePath ?? "");
          if (generation !== refreshGeneration.current || workspacePathRef.current !== workspacePath) return;
          nextRecommendations = [...nextRecommendations, detail];
        } catch {
          // A stale history link should not make the actionable list fail.
        }
      }
      if (generation !== refreshGeneration.current || workspacePathRef.current !== workspacePath) return;
      setRecommendations(nextRecommendations);
      setLoadedWorkspacePath(workspacePath);
      setDiagnostics(response.diagnostics);
      setError(undefined);
    } catch (cause) {
      if (generation !== refreshGeneration.current || workspacePathRef.current !== workspacePath) return;
      setError(cause instanceof Error ? cause.message : "Couldn't load recommendations.");
    }
  }, [blockedRecommendationId, focusedRecommendationId, hasWorkspace, taskmasterReady, workspacePath, refreshList, refreshRunStatus]);

  useEffect(() => {
    if (trackedWorkspacePath.current === workspacePath) return;
    trackedWorkspacePath.current = workspacePath;
    ++refreshGeneration.current;
    ++workspaceGeneration.current;
    surfacedAssessmentRecommendationIds.current.clear();
    setLoadedWorkspacePath(null);
    setRecommendations([]);
    setDiagnostics([]);
    setRunStatus(null);
    setRunStatusError(undefined);
    setBlockedRecommendation(undefined);
    setBlockedRecommendationId(undefined);
    setBlockedRecommendationRecoveryAllowed(false);
    setAnalysisRequestBaseline(null);
    setAnalysisBusy(false);
    setAnalysisMessage(undefined);
    setAnalysisError(undefined);
    setAssessmentBusy(false);
    setAssessmentMessage(undefined);
    setAssessmentError(undefined);
    setAuditBusy(false);
    setAuditNotice(undefined);
    setAuditError(undefined);
    setError(undefined);
  }, [workspacePath]);

  useEffect(() => {
    // The panel mounts as part of the default layout, before the sidecar's
    // async /workspace bootstrap has necessarily completed, and hasWorkspace
    // also drops while App.tsx is mid-switch to a different workspace (see
    // isSwitchingWorkspace there). Fetching in either window races a 409
    // (no workspace set yet on the current/new sidecar) into the console
    // and the error banner, so wait for a ready workspace instead — and
    // drop whatever was on screen for the previous one rather than leaving
    // it visible until the next successful poll.
    if (!hasWorkspace) {
      ++refreshGeneration.current;
      ++workspaceGeneration.current;
      setRecommendations([]);
      setDiagnostics([]);
      setBlockedRecommendation(undefined);
      setBlockedRecommendationId(undefined);
      setBlockedRecommendationRecoveryAllowed(false);
      setAnalysisRequestBaseline(null);
      setAnalysisBusy(false);
      setAnalysisMessage(undefined);
      setAnalysisError(undefined);
      setAssessmentBusy(false);
      setAssessmentMessage(undefined);
      setAssessmentError(undefined);
      setAuditBusy(false);
      setAuditNotice(undefined);
      setAuditError(undefined);
      setRunStatus(null);
      setRunStatusError(undefined);
      setLoadedWorkspacePath(null);
      setError(undefined);
      return;
    }
    if (!taskmasterReady) {
      ++refreshGeneration.current;
      ++workspaceGeneration.current;
      setRecommendations([]);
      setDiagnostics([]);
      setBlockedRecommendation(undefined);
      setBlockedRecommendationId(undefined);
      setBlockedRecommendationRecoveryAllowed(false);
      setAnalysisRequestBaseline(null);
      setAnalysisBusy(false);
      setAnalysisMessage(undefined);
      setAnalysisError(undefined);
      setAssessmentBusy(false);
      setAssessmentMessage(undefined);
      setAssessmentError(undefined);
      setAuditBusy(false);
      setAuditNotice(undefined);
      setAuditError(undefined);
      setRunStatus(null);
      setRunStatusError(undefined);
      setLoadedWorkspacePath(null);
      setError(undefined);
      return;
    }
    if (source.status === "ready" || source.status === "partial") void refresh({ provided: source.response });
    else if (source.status === "unavailable") setError(source.error ?? "Couldn't load recommendations.");
  }, [refresh, hasWorkspace, taskmasterReady, source.response, source.status, source.error]);

  useEffect(() => {
    setDismissing(undefined);
    setDismissErrors({});
    setCleanupRunning(undefined);
    setCleanupErrors({});
  }, [workspacePath, hasWorkspace, taskmasterReady]);

  function captureWorkspaceGuard() {
    const generation = workspaceGeneration.current;
    return () => generation === workspaceGeneration.current && workspacePathRef.current === workspacePath;
  }

  async function analyzeNow() {
    if (!hasWorkspace || !taskmasterReady || analysisRequestBusy) return;

    setAnalysisRequestBaseline(null);
    setAnalysisBusy(true);
    setAnalysisError(undefined);
    setAnalysisMessage(undefined);
    const isCurrent = captureWorkspaceGuard();
    try {
      const baseline = currentRunStatus ?? await getAdviceRunStatus(workspacePath ?? "");
      if (!isCurrent()) return;
      const result = await requestAdviceAnalysis(workspacePath ?? "");
      if (!hasWorkspace || !taskmasterReady || !isCurrent()) return;
      if (result.status === "active_recommendation" && result.recommendation) {
        setBlockedRecommendation(result.recommendation);
        setBlockedRecommendationId(result.recommendation.id);
        setBlockedRecommendationRecoveryAllowed(result.recoveryAllowed);
        setAnalysisMessage(activeRecommendationMessage(result.recommendation));
      } else {
        setBlockedRecommendation(undefined);
        setBlockedRecommendationId(undefined);
        setBlockedRecommendationRecoveryAllowed(false);
        setAnalysisMessage(result.status === "scheduled" ? undefined : result.message);
      }
      if (result.status === "scheduled") {
        // A scheduled analysis will surface a Brain recommendation on a later
        // poll; land the user on the Analysis view so the result (and its
        // Fix with AI action) is actually visible when it arrives.
        // already_running is deliberately excluded: it can mean another
        // workspace's analysis holds the installation-wide lease, and no
        // recommendation would arrive here.
        setOriginFilter("analysis");
        setProblemAreaFilter("all");
        setAnalysisRequestBaseline(baseline);
      }
      if (
        result.status === "scheduled"
        || result.status === "already_running"
        || result.status === "active_recommendation"
      ) void refresh();
    } catch (cause) {
      if (!isCurrent()) return;
      setAnalysisError(cause instanceof Error ? cause.message : "Couldn't start Brain analysis.");
    } finally {
      if (isCurrent()) setAnalysisBusy(false);
    }
  }

  async function assessWorkflow() {
    if (!hasWorkspace || !taskmasterReady || assessmentRequestBusy) return;
    const isCurrent = captureWorkspaceGuard();
    setAssessmentBusy(true);
    setAssessmentError(undefined);
    setAssessmentMessage(undefined);
    try {
      const result = await requestAdviceAssessment(workspacePath ?? "");
      if (!hasWorkspace || !taskmasterReady || !isCurrent()) return;
      if (result.status === "active_recommendation" && result.recommendation) {
        const baseUrl = await window.orkworks.getBackendUrl();
        if (!isCurrent()) return;
        const recommendation = await getTaskmasterRecommendation(baseUrl, result.recommendation.id, workspacePath ?? "");
        if (!isCurrent()) return;
        setRecommendations((current) => current.some((item) => item.id === recommendation.id)
          ? current : [...current, recommendation]);
        surfacedAssessmentRecommendationIds.current.add(recommendation.id);
        setOriginFilter("analysis");
        setProblemAreaFilter("all");
      }
      const messages = {
        scheduled: "Workflow assessment scheduled.",
        cached: "The previous assessment was reused because its inputs are unchanged.",
        active_recommendation: "An active recommendation is waiting; it is available in Analysis below.",
        already_running: "Another Taskmaster analysis is already running.",
        unavailable: "Workflow assessment is unavailable for this workspace.",
      } as const;
      setAssessmentMessage(result.message ?? messages[result.status]);
      if (result.status === "scheduled" || result.status === "cached" || result.status === "already_running") void refresh();
    } catch (cause) {
      if (!isCurrent()) return;
      setAssessmentError(cause instanceof Error ? cause.message : "Couldn't assess this workflow.");
    } finally {
      if (isCurrent()) setAssessmentBusy(false);
    }
  }

  async function runAudit() {
    if (!hasWorkspace || !taskmasterReady || auditBusy) return;
    const generation = workspaceGeneration.current;
    setAuditBusy(true);
    setAuditError(undefined);
    setAuditNotice(undefined);
    try {
      const baseUrl = await window.orkworks.getBackendUrl();
      if (!hasWorkspace || !taskmasterReady || generation !== workspaceGeneration.current) return;
      const result = await runTaskmasterAudit(baseUrl, workspacePath ?? "");
      if (!hasWorkspace || !taskmasterReady || generation !== workspaceGeneration.current) return;
      setOriginFilter("cleanup");
      setProblemAreaFilter("all");
      setAuditNotice({
        recommendationId: result.recommendation?.id,
        message: result.recommendation
          ? "Audit proposed a cleanup card — review it below and run cleanup to apply it."
          : "Audit complete — all proposed recommendations are healthy.",
      });
      await refresh();
    } catch (cause) {
      if (generation !== workspaceGeneration.current) return;
      setAuditError(cause instanceof Error ? cause.message : "Couldn't run the audit.");
    } finally {
      if (generation === workspaceGeneration.current) setAuditBusy(false);
    }
  }

  async function dismiss(id: string) {
    if (!hasWorkspace || !taskmasterReady) return;
    const isCurrent = captureWorkspaceGuard();
    setDismissing(id);
    setDismissErrors((current) => ({ ...current, [id]: "" }));
    try {
      await dismissTaskmasterRecommendation(id, undefined, workspacePath ?? "");
      if (!isCurrent()) return;
      setAuditNotice((current) => current?.recommendationId === id ? undefined : current);
      await refresh({ afterPending: true });
    } catch (cause) {
      if (!isCurrent()) return;
      setDismissErrors((current) => ({
        ...current,
        [id]: cause instanceof Error ? cause.message : "Couldn't dismiss recommendation.",
      }));
    } finally {
      if (isCurrent()) setDismissing((current) => current === id ? undefined : current);
    }
  }

  async function runCleanup(recommendation: WorkflowRecommendation) {
    if (!hasWorkspace || !taskmasterReady || cleanupRunning) return;
    const isCurrent = captureWorkspaceGuard();
    const { id } = recommendation;
    setCleanupRunning(id);
    setCleanupErrors((current) => ({ ...current, [id]: "" }));
    try {
      await onRunCleanup?.(recommendation);
      if (!isCurrent()) return;
      setAuditNotice((current) => current?.recommendationId === id ? undefined : current);
      await refresh({ afterPending: true });
    } catch (cause) {
      if (!isCurrent()) return;
      setCleanupErrors((current) => ({
        ...current,
        [id]: cause instanceof Error ? cause.message : "Couldn't run the cleanup.",
      }));
    } finally {
      if (isCurrent()) setCleanupRunning(undefined);
    }
  }

  const currentRunStatus = runStatus?.workspacePath === workspacePath ? runStatus : null;
  const assessmentStatus = workspacePath ? taskmasterAssessmentForWorkspace(currentRunStatus, workspacePath) : null;
  const analysisRequestBusy = readinessBusy || taskmasterAnalysisRequestBusy(currentRunStatus, analysisBusy, assessmentBusy);
  const assessmentRequestBusy = readinessBusy || taskmasterAssessmentRequestBusy(currentRunStatus, analysisBusy, assessmentBusy);
  const analysisPending = Boolean(analysisRequestBaseline
    && !analysisStatusAdvanced(currentRunStatus, analysisRequestBaseline));
  const visibleRecommendations = hasWorkspace && taskmasterReady && loadedWorkspacePath === workspacePath
    ? filterPanelRecommendations(
        recommendations,
        originFilter,
        focusedRecommendationId,
        blockedRecommendationId ? [blockedRecommendationId] : [],
        problemAreaFilter,
      )
    : [];
  const areaCounts = recommendationProblemAreaCounts(
    hasWorkspace && taskmasterReady && loadedWorkspacePath === workspacePath
      ? filterPanelRecommendations(recommendations, originFilter) : [],
  );

  return (
    <section className="recommendations-panel">
      <ReadinessPanel onHistory={setReadinessSnapshots} requestedSnapshot={readinessSource} key={workspacePath ?? 'none'} workspacePath={workspacePath ?? ''} enabled={hasWorkspace && taskmasterReady} disabled={analysisBusy || assessmentBusy || Boolean(currentRunStatus?.activeAttempt)} analysisActive={analysisBusy || assessmentBusy || Boolean(currentRunStatus?.activeAttempt)} onBusyChange={setReadinessBusy} onSuggestion={(id) => { void refresh(); if (id) { setOriginFilter("analysis"); setProblemAreaFilter("all"); } }} renderActions={readinessActions => <>
      <div className="recommendations-panel-header">
        <div><h2>Recommendations</h2><p>Review what matters. Choose what happens next.</p></div>
        <div className="recommendations-panel-actions">
          <div className="recommendation-assessment-actions">
            {readinessActions.findImprovement}
            <RecommendationMenu label="Other assessment options" primary>
              <div className="recommendation-menu-item">
                <button type="button" disabled={!hasWorkspace || !taskmasterReady || assessmentRequestBusy} onClick={() => void assessWorkflow()}>
                  {assessmentBusy ? "Assessing…" : formatTaskmasterAssessmentAction(assessmentStatus)}
                </button>
                <p>Suggest one improvement without updating readiness.</p>
              </div>
              <div className="recommendation-menu-item">
                {readinessActions.checkReadiness}
                <p>Check how well this repository supports coding agents, and save the assessment for comparison.</p>
              </div>
              <div className="recommendation-menu-item recommendation-menu-item--separated">
                <button type="button" disabled={!hasWorkspace || !taskmasterReady || analysisRequestBusy} onClick={() => void analyzeNow()}>
                  {analysisBusy ? "Requesting…" : formatTaskmasterAnalysisAction(currentRunStatus)}
                </button>
                <p>Look for recommendations using background discovery analysis.</p>
              </div>
            </RecommendationMenu>
          </div>
          <RecommendationMenu label="Recommendation maintenance">
            <div className="recommendation-menu-item">
              <button type="button" disabled={!hasWorkspace || !taskmasterReady || auditBusy} onClick={() => void runAudit()}>
                {auditBusy ? "Checking backlog…" : "Check recommendation backlog"}
              </button>
              <p>Identify outdated or duplicate recommendations for review. Nothing is dismissed without approval.</p>
            </div>
            <div className="recommendation-menu-item">
              <button type="button" disabled={!hasWorkspace || !taskmasterReady} onClick={() => void refresh()}>Refresh list</button>
              <p>Load the latest saved results without starting an assessment.</p>
            </div>
            {onOpenSettings && <div className="recommendation-menu-item recommendation-menu-item--separated">
              <button type="button" onClick={onOpenSettings}>Taskmaster settings</button>
              <p>Model, context access, and background discovery.</p>
            </div>}
          </RecommendationMenu>
        </div>
      </div>
      </>} />
      {hasWorkspace && taskmasterReady && <details className="recommendation-run-details" open={Boolean(analysisBusy || analysisPending || currentRunStatus?.activeAttempt || runStatusError || currentRunStatus?.latestOutcome?.state === 'failed' || currentRunStatus?.latestOutcome?.state === 'interrupted')}>
        <summary>Discovery status</summary>
        <TaskmasterAnalysisStatus
        status={currentRunStatus}
        requesting={analysisBusy}
        pending={analysisPending}
        error={runStatusError}
      /></details>}
      {analysisMessage && <div className="recommendation-analysis-status" role="status">
        {isUnverifiedAdvice(blockedRecommendation) && <p className="advice-warning" role="note">{unverifiedAdviceWarning}</p>}
        {blockedRecommendation && <strong>{blockedRecommendation.title}</strong>}
        <p>{analysisMessage}</p>
        {blockedRecommendation?.status === "executing" && blockedRecommendationRecoveryAllowed && <button
          type="button"
          disabled={dismissing === blockedRecommendation.id}
          onClick={() => void dismiss(blockedRecommendation.id)}
        >{dismissing === blockedRecommendation.id ? "Recovering…" : "Recover stuck recommendation"}</button>}
      </div>}
      {analysisError && <p className="recommendation-error" role="alert">{analysisError}</p>}
      {assessmentStatus && assessmentStatus.state !== "idle" && (
        assessmentStatus.state === "unavailable" && !assessmentStatus.report
          ? <details className="recommendation-assessment-details"><summary>Workflow assessment unavailable</summary><TaskmasterAssessmentSummary assessment={assessmentStatus} /></details>
          : <details className="recommendation-assessment-details" open={assessmentStatus.state === 'running' || assessmentStatus.state === 'queued' || assessmentStatus.state === 'failed' || assessmentStatus.state === 'interrupted'}><summary>Workflow review report</summary><TaskmasterAssessmentSummary assessment={assessmentStatus} /></details>
      )}
      {assessmentMessage && <p className="recommendation-analysis-run" role="status">{assessmentMessage}</p>}
      {assessmentError && <p className="recommendation-error" role="alert">{assessmentError}</p>}
      {auditNotice && <div className="recommendation-analysis-status" role="status"><p>{auditNotice.message}</p></div>}
      {auditError && <p className="recommendation-error" role="alert">{auditError}</p>}
      {error && <p className="recommendation-error" role="alert">{error}</p>}
      <DiagnosticList diagnostics={diagnostics} />
      <div className="recommendations-list-heading">
        <h3>To review <span>{visibleRecommendations.length}</span></h3>
        <div className="recommendation-origin-filter" role="group" aria-label="Filter by origin">
          {(["all", "analysis", "observations", "cleanup"] as const).map((value) => (
            <button key={value} type="button" className={`recommendation-origin-filter-option${originFilter === value ? " recommendation-origin-filter-option--active" : ""}`} aria-pressed={originFilter === value} onClick={() => setOriginFilter(value)}>
              {originLabels[value]}
            </button>
          ))}
        </div>
      </div>
      <div className="recommendation-area-controls">
        <label htmlFor="recommendation-problem-area">Problem area
          <select id="recommendation-problem-area" value={problemAreaFilter}
            onChange={event => setProblemAreaFilter(event.target.value as PanelProblemAreaFilter)}>
            {problemAreaFilters.map(area => <option key={area} value={area}>{problemAreaLabels[area]} ({areaCounts[area]})</option>)}
          </select>
        </label>
        <label htmlFor="recommendation-group-areas">
          <input id="recommendation-group-areas" type="checkbox" checked={groupByArea}
            onChange={event => setGroupByArea(event.target.checked)} /> Group by area
        </label>
        <button className="recommendation-clear-filters" type="button" disabled={originFilter === "all" && problemAreaFilter === "all"}
          onClick={() => { setOriginFilter("all"); setProblemAreaFilter("all"); }}>Clear filters</button>
      </div>
      {visibleRecommendations.length > areaCounts[problemAreaFilter] && (
        <p className="recommendation-area-note">Linked or blocking recommendations are also shown outside the filters.</p>
      )}
      {visibleRecommendations.length === 0 && !error && hasWorkspace && taskmasterReady && problemAreaFilter !== "all" && (
        <p className="recommendations-filter-empty" role="status">No recommendations match this problem area and origin.</p>
      )}
      {visibleRecommendations.length === 0 && !error
        && hasWorkspace && taskmasterReady && originFilter !== "all" && problemAreaFilter === "all" && (
        originFilter === "cleanup" ? (
          <div className="recommendations-filter-empty" role="status">
            <p>{panelEmptyMessage("cleanup")}</p>
            <button type="button" disabled={auditBusy} onClick={() => void runAudit()}>
              {auditBusy ? "Checking backlog…" : "Check recommendation backlog"}
            </button>
          </div>
        ) : (
          <p className="recommendations-filter-empty" role="status">{panelEmptyMessage(originFilter)}</p>
        )
      )}
      {visibleRecommendations.length === 0 && !error
        && hasWorkspace && taskmasterReady && originFilter === "all" && problemAreaFilter === "all"
        && diagnostics.length === 0 && !analysisMessage && !blockedRecommendation && (
        <EmptyState message={panelEmptyMessage("all")} />
      )}
      {visibleRecommendations.length > 0 && (groupByArea
        ? problemAreaFilters.filter(area => area !== "all").flatMap(area => {
          const cards = visibleRecommendations.filter(recommendation => recommendationProblemAreaGroup(recommendation) === area);
          return cards.length ? [<h4 key={`area-${area}`} className="recommendation-area-heading">{problemAreaLabels[area]} ({cards.length})</h4>, ...cards.map(renderCard)] : [];
        })
        : visibleRecommendations.map(renderCard))}
    </section>
  );

  function renderCard(recommendation: WorkflowRecommendation) {
    return (
      <RecommendationCard
        key={recommendation.id}
        recommendation={recommendation}
        readinessSnapshots={readinessSnapshots}
        onOpenReadiness={(snapshotId) => setReadinessSource({ snapshotId })}
        onDismiss={dismiss}
        onSelectSession={onSelectSession}
        onFixWithAi={onFixWithAi}
        onRunCleanup={runCleanup}
        canFixWithAi={canFixWithAi}
        dismissing={dismissing === recommendation.id}
        cleanupRunning={cleanupRunning === recommendation.id}
        error={dismissErrors[recommendation.id] || cleanupErrors[recommendation.id] || undefined}
        focused={recommendation.id === focusedRecommendationId}
        expanded={recommendation.id === expandedRecommendationId}
        onToggle={() => onToggleRecommendation(recommendation.id)}
        focusRequested={recommendation.id === focusRecommendationId}
        onFocusHandled={() => onRecommendationFocusHandled(recommendation.id)}
      />
    );
  }
}

function ResurfacedLineage({ recommendation }: { recommendation: WorkflowRecommendation }) {
  const supersedesRecommendationId = recommendation.workflowImprovement.supersedesRecommendationId;
  const [predecessor, setPredecessor] = useState<WorkflowRecommendation | null>(null);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    setPredecessor(null);
    setFailed(false);
    if (!supersedesRecommendationId) return;
    let cancelled = false;
    void (async () => {
      try {
        const baseUrl = await window.orkworks.getBackendUrl();
        if (cancelled) return;
        const detail = await getTaskmasterRecommendation(baseUrl, supersedesRecommendationId, recommendation.workspaceId);
        if (cancelled) return;
        if (detail.id !== supersedesRecommendationId) throw new Error("Invalid lineage detail");
        setPredecessor(detail);
      } catch {
        if (!cancelled) setFailed(true);
      }
    })();
    return () => { cancelled = true; };
  }, [supersedesRecommendationId]);

  if (!supersedesRecommendationId) return null;
  if (!predecessor && !failed) return null;
  if (predecessor?.status === "dismissed") {
    return (
      <p className="recommendation-lineage" role="status">
        {isUnverifiedAdvice(predecessor) && <><span className="advice-warning">{unverifiedAdviceWarning}</span>{' '}</>}
        Resurfaced after you dismissed “{predecessor.title}” on {predecessor.updatedAt} — newer
        evidence qualified again. Replaces {supersedesRecommendationId.slice(0, 8)}.
      </p>
    );
  }
  if (predecessor) {
    // The predecessor can be terminal for reasons other than supersession
    // (accepted, completed, expired, failed), so the status is shown as-is
    // rather than hardcoded to "superseded".
    return (
      <p className="recommendation-lineage" role="status">
        {isUnverifiedAdvice(predecessor) && <><span className="advice-warning">{unverifiedAdviceWarning}</span>{' '}</>}
        Replaces “{predecessor.title}” ({predecessor.status}, {supersedesRecommendationId.slice(0, 8)}).
      </p>
    );
  }
  return (
    <p className="recommendation-lineage" role="status">
      Replaces an earlier recommendation ({supersedesRecommendationId.slice(0, 8)}).
    </p>
  );
}

export default RecommendationsPanel;
