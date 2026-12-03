import { adviceIsSupported, isUnverifiedAdvice, unverifiedAdviceWarning } from '../advice.ts';
import { getAdviceRunStatus, requestAdviceAnalysis, requestAdviceAssessment, getAdviceRecommendationInbox, inboxTotalKeys, recommendationInboxView } from '../adviceApi.ts';
import ReadinessRecommendation from "./ReadinessRecommendation";
import type { ReadinessSnapshot } from "../readiness";
import ReadinessPanel from "./ReadinessPanel";
import { useActionsRecommendations, type ActionsRecommendationSnapshot } from "../useActionsRecommendations";
import { useCallback, useEffect, useId, useMemo, useRef, useState } from "react";
import {
  ApiError,
  dismissTaskmasterRecommendation,
  getAdviceRecommendation as getTaskmasterRecommendation,
  runAdviceAudit as runTaskmasterAudit,
  type ObservationDiagnostic,
  type ProposedChange,
  type WorkflowRecommendation,
  type RecommendationInboxResponse,
  type RecommendationInboxView,
} from "../api.ts";
import {
  formatImpact,
  formatRecommendationUpdateTime,
  formatPacketEvidence,
  formatPacketReadiness,
  formatProposedChange,
  formatRecurrence,
  retainedResurfacingReasons,
  retainedCompletionEvidence,
  formatTargetSurface,
  recommendationOrigin,
  filterPanelRecommendations,
  bestNextImprovement,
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
  type TaskmasterSettingsStatus,
} from "../taskmasterSettings.ts";
import { analysisStatusAdvanced } from "../taskmasterAnalysisFeedback.ts";
import TaskmasterAnalysisStatus, { presentAnalysisStatus } from "./TaskmasterAnalysisStatus";
import { discoveryAvailability, inboxEmptyState, workflowStatusLabel } from "../taskmasterPresentation.ts";
import EmptyState from "./EmptyState";
import CleanupAuditBlock from "./CleanupAuditBlock";
import RecommendationEvidence, { EvidenceSessionLink } from "./RecommendationEvidence";
import { RecommendationOutcomeSummary, RecommendationOutcomeDetails } from "./RecommendationOutcome";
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
  knownSessionIds?: ReadonlySet<string>;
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

const lifecycleLabels: Record<RecommendationInboxView, string> = {
  "to-review": "To review", "in-progress": "In progress",
  "needs-attention": "Needs attention", history: "History",
};
const lifecycleViews = Object.keys(lifecycleLabels) as RecommendationInboxView[];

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

function RecommendationActionExplanation({ recommendation, unsupportedIntent }: {
  recommendation: WorkflowRecommendation;
  unsupportedIntent: boolean;
}) {
  const intent = readImprovementIntent(recommendation.assessment);
  return <div className="recommendation-action-explanation">
    {recommendation.type === "cleanup"
      ? <p>Run cleanup approves dismissal of eligible flagged recommendations; changed entries may be skipped. This does not edit files or send terminal input.</p>
      : !unsupportedIntent && (intent === "investigation"
        ? <p>Investigate with AI opens a confirmation. Confirming sends an investigation-only request to the current live session to review evidence and report findings and uncertainty, not implement changes.</p>
        : recommendation.completionPacket
          ? <p>Fix with AI opens a confirmation for the recorded completion-packet action and exact revision. Confirming hands it to the current live session; delivery is not proof of verification or completion.</p>
          : <p>Fix with AI opens a confirmation. Confirming hands the proposed improvement to the current live session to check its applicability and act within existing permissions; it does not itself verify or complete the work.</p>)}
    {recommendation.type !== "cleanup" && !recommendation.proposedChange && !recommendation.completionPacket && intent !== "investigation"
      && <p>No specific verification check reported. Review current evidence and verify independently before relying on the result.</p>}
    <p>Dismiss closes this recommendation without performing the proposed work.</p>
  </div>;
}

function RecommendationCard({
  recommendation,
  readinessSnapshots,
  onOpenReadiness,
  onDismiss,
  onSelectSession,
  knownSessionIds,
  onFixWithAi,
  onRunCleanup,
  canFixWithAi,
  dismissing,
  cleanupRunning,
  error,
  focused, expanded, onToggle, focusRequested, onFocusHandled, refreshing, evidenceRevision,
}: {
  recommendation: WorkflowRecommendation;
  readinessSnapshots: ReadinessSnapshot[];
  onOpenReadiness: (id: string) => void;
  onDismiss: (id: string) => void;
  onSelectSession?: (id: string) => void;
  knownSessionIds?: ReadonlySet<string>;
  onFixWithAi?: (recommendation: WorkflowRecommendation) => void;
  onRunCleanup?: (recommendation: WorkflowRecommendation) => void;
  canFixWithAi: boolean;
  dismissing: boolean;
  cleanupRunning: boolean;
  error?: string;
  focused?: boolean;
  refreshing: boolean;
  evidenceRevision: number;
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
    if (disclosure.current && (active === document.body || active?.matches("[data-shell-page-heading], [data-best-next-review], [data-review-blocking], [data-readiness-recommendation]"))) {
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
  const redacted = recommendation.assessment?.accessRedacted === true;
  const confidence = ["low", "medium", "high"].includes(recommendation.confidence)
    ? `${formatImpact(recommendation.confidence)} confidence` : "Unknown confidence";
  const benefit = typeof improvement.expectedBenefit === "string" ? improvement.expectedBenefit.trim() : "";
  const sensitive = recommendation.proposedChange?.targets.some(target => target.sensitive);
  return (
    <article data-recommendation-id={recommendation.id} aria-busy={refreshing} className={`recommendation-card${focused ? " recommendation-card--focused" : ""}${refreshing ? " recommendation-card--refreshing" : ""}`}>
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
        <span className="recommendation-updated">Updated {formatRecommendationUpdateTime(recommendation.updatedAt)}</span>
      </div>
      {(recommendation.status === "accepted" || recommendation.status === "executing") && (
        <div className="recommendation-handling-session">
          <p>{recommendation.status === "accepted" ? "Approved / delivered; awaiting completion." : "Delivery reserved; completion not recorded."}</p>
          {recommendation.targetSessionId && knownSessionIds?.has(recommendation.targetSessionId) && onSelectSession
            ? <button type="button" onClick={() => onSelectSession(recommendation.targetSessionId!)}>Open handling session</button>
            : <p>Handling session unavailable</p>}
          {recommendation.sourceSessionIds.length > 0 && <div>Source sessions: {recommendation.sourceSessionIds.map(id =>
            knownSessionIds?.has(id) && onSelectSession
              ? <button key={id} type="button" onClick={() => onSelectSession(id)}>Open source {id}</button>
              : <span key={id}>{id} (unavailable) </span>)}</div>}
        </div>
      )}
      <RecommendationOutcomeSummary recommendation={recommendation} />
      {intent === "investigation" && <p className="recommendation-card-warning">Investigation only. Use Investigate with AI to report findings; do not implement changes.</p>}
      {(benefit || !isCleanup) && <p className={`recommendation-benefit${expanded ? " recommendation-benefit--expanded" : ""}`}>{recommendation.status === "completed" ? "Originally expected benefit" : "Expected benefit"}: {benefit || "Not reported"}</p>}
      {sensitive && <p className="recommendation-card-warning">Sensitive proposed changes · review before approval.</p>}
      {redacted && <p className="recommendation-card-warning" role="note">Evidence access changed. This recommendation cannot be approved or dismissed.</p>}
      {recommendation.status !== "completed" && recommendation.completionPacket && <p className="recommendation-card-warning">
        Completion packet: {formatPacketReadiness(recommendation.completionPacket.readiness)}
      </p>}
      {!isCleanup && unsupportedIntent && <p className="recommendation-card-warning" role="alert">Unsupported improvement intent. This recommendation cannot be approved.</p>}
      {error && <p className="recommendation-error" role="alert">{error}</p>}
      {(dismissing || cleanupRunning) && <p role="status">{dismissing ? "Dismissing…" : "Running cleanup…"}</p>}
      <button ref={disclosure} className="recommendation-expand" type="button" aria-expanded={expanded} aria-controls={detailId}
        aria-label={refreshing ? `${expanded ? "Hide" : "Show"} details` : `${expanded ? "Hide" : "Show"} details for ${recommendation.title}`} onClick={onToggle}>
        {expanded ? "Hide details" : "Show details"}
      </button>
      <div id={detailId} hidden={!expanded}>
        {expanded && <>
          <RecommendationOutcomeDetails recommendation={recommendation} knownSessionIds={knownSessionIds} onSelectSession={onSelectSession} />
          <ReadinessRecommendation recommendation={recommendation} snapshots={readinessSnapshots} onOpen={onOpenReadiness} />
          <ResurfacedLineage recommendation={recommendation} refreshing={refreshing} evidenceRevision={evidenceRevision} />
          {recommendation.reason.length > 0
            && <p className="recommendation-reason"><strong>Recorded rationale (not verification):</strong> {recommendation.reason.join(" ")}</p>}
          {recommendation.status !== "accepted" && recommendation.status !== "executing" && recommendation.sourceSessionIds?.length > 0
            && <div className="recommendation-sessions" aria-label="Source sessions">
              {recommendation.sourceSessionIds.map(sessionId =>
                <EvidenceSessionLink key={sessionId} sessionId={sessionId} label="Source session" knownSessionIds={knownSessionIds} onSelectSession={onSelectSession} />)}
            </div>}
          {intent === "investigation" ? (
            <RecommendationEvidence recommendation={recommendation} onSelectSession={onSelectSession} knownSessionIds={knownSessionIds} refreshing={refreshing} evidenceRevision={evidenceRevision} />
          ) : <>
            {improvement.proposedImprovement && <p className="recommendation-proposal">{improvement.proposedImprovement}</p>}
            {isCleanup
              ? <CleanupAuditBlock recommendation={recommendation} />
              : <WorkflowEvidenceBlocks
                  recommendation={recommendation}
                  improvement={improvement}
                  onSelectSession={onSelectSession}
                  knownSessionIds={knownSessionIds}
                  refreshing={refreshing}
                  evidenceRevision={evidenceRevision}
                />}
          </>}
          {recommendation.status === "proposed" && !redacted && <>
            <RecommendationActionExplanation recommendation={recommendation} unsupportedIntent={unsupportedIntent} />
            <div className="recommendation-actions">
              {isCleanup ? (
                <button
                  className="recommendation-fix"
                  type="button"
                  disabled={refreshing || dismissing || cleanupRunning}
                  onClick={() => onRunCleanup?.(recommendation)}
                >
                  {cleanupRunning ? "Running…" : "Run cleanup"}
                </button>
              ) : (
                <button
                  className="recommendation-fix"
                  type="button"
                  disabled={refreshing || dismissing || !canFixWithAi || unsupportedIntent}
                  title={unsupportedIntent ? "This recommendation uses an unsupported improvement intent" : canFixWithAi ? undefined : "Open a session to send this fix to"}
                  onClick={() => onFixWithAi?.(recommendation)}
                >
                  {unsupportedIntent ? "Unsupported recommendation" : improvementHandoffLabel(intent ?? undefined)}
                </button>
              )}
              <button className="recommendation-dismiss" type="button" disabled={refreshing || dismissing || cleanupRunning} onClick={() => onDismiss(recommendation.id)}>
                {dismissing ? "Dismissing…" : "Dismiss"}
              </button>
            </div>
          </>}
        </>}
      </div>
    </article>
  );
}

function WorkflowEvidenceBlocks({
  recommendation,
  improvement,
  onSelectSession,
  knownSessionIds,
  refreshing,
  evidenceRevision,
}: {
  recommendation: WorkflowRecommendation;
  improvement: WorkflowRecommendation["workflowImprovement"];
  onSelectSession?: (id: string) => void;
  knownSessionIds?: ReadonlySet<string>;
  refreshing: boolean;
  evidenceRevision: number;
}) {
  return (
    <>
      {recommendation.rollupMemberIds.length > 0 && (
        <p className="recommendation-rollup-meta">
          Rollup of {recommendation.rollupMemberIds.length} exact families · {formatRecurrence(recommendation)}
          {recommendation.rollupGeneration === null ? "" : ` · Generation ${recommendation.rollupGeneration}`}
        </p>
      )}
      {recommendation.proposedChange && <ProposedChangeBlock change={recommendation.proposedChange} />}
      {recommendation.evidence.length > 0 && recommendation.rollupMemberIds.length === 0
        && <p>Recorded recurrence: {formatRecurrence(recommendation)}</p>}
      {recommendation.status !== "completed" && recommendation.completionPacket && (
        <section className="completion-packet" aria-label="Completion packet">
          <div className="completion-packet-header">
            <strong>Completion packet</strong>
            <span className="recommendation-status">{formatPacketReadiness(recommendation.completionPacket.readiness)}</span>
          </div>
          <p>{formatPacketEvidence(recommendation.completionPacket)}</p>
          <p>Observed {recommendation.completionPacket.observedAt} · revision {recommendation.completionPacket.revision}</p>
          <p>Recorded packet action: {recommendation.completionPacket.action.role.replaceAll("_", " ")}</p>
          {recommendation.completionPacket.verification
            ? <p>Recorded verification: {recommendation.completionPacket.verification.result} · {recommendation.completionPacket.verification.command} · {recommendation.completionPacket.verification.observedAt}</p>
            : <p>No verification result recorded in this packet.</p>}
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
          <EvidenceSessionLink key={sessionId} sessionId={sessionId} label="Affected session" knownSessionIds={knownSessionIds} onSelectSession={onSelectSession} />
        ))}
      </div>
      <RecommendationEvidence recommendation={recommendation} onSelectSession={onSelectSession} knownSessionIds={knownSessionIds} refreshing={refreshing} evidenceRevision={evidenceRevision} />
    </>
  );
}

function RecommendationsPanel({ recommendationSource, hasWorkspace, workspacePath, taskmasterReady, canFixWithAi, onSelectSession, knownSessionIds, onFixWithAi, onRunCleanup, focusedRecommendationId, expandedRecommendationId, onToggleRecommendation, focusRecommendationId, onRecommendationFocusHandled, onOpenSettings }: RecommendationsPanelProps) {
  const ownSource = useActionsRecommendations(workspacePath ?? "", !recommendationSource && hasWorkspace && taskmasterReady, workspacePath ?? "");
  const source = recommendationSource ?? ownSource;
  const refreshList = source.refresh;
  const latestSource = useRef(source);
  latestSource.current = source;
  const [selection, setSelection] = useState<{ scope: string; view: RecommendationInboxView }>({ scope: source.scope, view: "to-review" });
  const lifecycleView = selection.scope === source.scope ? selection.view : "to-review";
  const [actionResult, setActionResult] = useState<{ scope: string; id: string } | null>(null);
  const actionResultId = actionResult?.scope === source.scope ? actionResult.id : null;
  const [actionResultUnavailable, setActionResultUnavailable] = useState(false);
  const selectLifecycle = (view: RecommendationInboxView) => {
    setSelection({ scope: source.scope, view });
    setActionResult(null);
    setActionResultUnavailable(false);
  };
  const viewKey = useMemo(() => ({ scope: source.scope, view: lifecycleView, enabled: hasWorkspace && taskmasterReady }), [source.scope, lifecycleView, hasWorkspace, taskmasterReady]);
  const currentViewKey = useRef(viewKey);
  currentViewKey.current = viewKey;
  const [loadedViewKey, setLoadedViewKey] = useState<typeof viewKey | null>(null);
  const [pendingViewKey, setPendingViewKey] = useState<typeof viewKey | null>(null);
  const [evidenceRevision, setEvidenceRevision] = useState(0);
  const loadedViewRef = useRef(loadedViewKey);
  loadedViewRef.current = loadedViewKey;
  const [inboxMeta, setInboxMeta] = useState<RecommendationInboxResponse | null>(null);
  const [legacyInbox, setLegacyInbox] = useState(false);
  const pendingInbox = useRef<{ key: typeof viewKey; promise: Promise<RecommendationInboxResponse>; queued?: Promise<RecommendationInboxResponse> } | undefined>(undefined);
  const waitingForLegacy = useRef<{ key: typeof viewKey; revision: number } | null>(null);
  const pendingFocus = useRef<{ key: typeof viewKey; id: string } | undefined>(undefined);
  const mounted = useRef(true);
  const [refreshFocusId, setRefreshFocusId] = useState<string | null>(null);
  const lifecycleControls = useRef<HTMLDivElement>(null);
  const readInbox = useCallback((key: typeof viewKey, baseUrl: string, path: string, afterPending: boolean) => {
    function start(): Promise<RecommendationInboxResponse> {
      if (!mounted.current || currentViewKey.current !== key) return Promise.reject(Error("Recommendation view changed"));
      const promise = getAdviceRecommendationInbox(baseUrl, path, key.view);
      const entry = { key, promise };
      pendingInbox.current = entry;
      void promise.finally(() => { if (pendingInbox.current === entry) pendingInbox.current = undefined; }).catch(() => {});
      return promise;
    }
    const pending = pendingInbox.current;
    if (pending?.key !== key) return start();
    if (!afterPending) return pending.queued ?? pending.promise;
    return pending.queued ??= pending.promise.then(start, start);
  }, []);

  const [recommendations, setRecommendations] = useState<WorkflowRecommendation[]>([]);
  const [baseRecommendations, setBaseRecommendations] = useState<WorkflowRecommendation[]>([]);
  const [originFilter, setOriginFilter] = useState<PanelOriginFilter>("all");
  const [problemAreaFilter, setProblemAreaFilter] = useState<PanelProblemAreaFilter>("all");
  const [groupByArea, setGroupByArea] = useState(false);
  useEffect(() => {
    setOriginFilter("all");
    setProblemAreaFilter("all");
    setGroupByArea(false);
  }, [source.scope]);
  useEffect(() => {
    if (!focusRecommendationId) return;
    setSelection({ scope: source.scope, view: "to-review" });
    setOriginFilter("all");
    setProblemAreaFilter("all");
    setActionResult(null);
  }, [focusRecommendationId, source.scope]);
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
  useEffect(() => { setReadinessSnapshots([]); setReadinessSource(undefined); }, [source.scope]);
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
  const [runStatusScope, setRunStatusScope] = useState<string>();
  const [runStatusPending, setRunStatusPending] = useState(true);
  const [settingsPending, setSettingsPending] = useState(false);
  const [settingsStatus, setSettingsStatus] = useState<{ scope: string; value: TaskmasterSettingsStatus } | null>(null);
  const refreshGeneration = useRef(0);
  const workspaceGeneration = useRef(0);
  const surfacedAssessmentRecommendationIds = useRef(new Set<string>());
  const workspacePathRef = useRef(workspacePath);
  const trackedWorkspacePath = useRef(workspacePath);
  const trackedWorkspaceScope = useRef(source.scope);
  const workspaceScopeRef = useRef(source.scope);
  workspaceScopeRef.current = source.scope;
  const [loadedWorkspacePath, setLoadedWorkspacePath] = useState<string | null>(null);
  workspacePathRef.current = workspacePath;

  const runStatusGeneration = useRef(0);
  const refreshRunStatus = useCallback((baseUrl: string) => {
    const generation = ++runStatusGeneration.current;
    const scope = source.scope;
    const isCurrent = () => generation === runStatusGeneration.current && workspacePathRef.current === workspacePath && workspaceScopeRef.current === scope;
    setRunStatusPending(true);
    setSettingsStatus(null);
    // The existing status refresh also checks effective discovery prerequisites.
    // This is an independent read, not an admission or a new timer.
    const readSettings = window.orkworks.getTaskmasterSettings;
    setSettingsPending(typeof readSettings === "function");
    if (typeof readSettings === "function") {
      void Promise.resolve().then(() => readSettings()).then(value => {
        if (isCurrent() && value.workspacePath === workspacePath) setSettingsStatus({ scope, value });
      }).catch(() => { /* Unknown prerequisites are not an idle/disabled claim. */ }).finally(() => { if (isCurrent()) setSettingsPending(false); });
    }
    void getAdviceRunStatus(workspacePath ?? "").then((status) => {
      if (generation !== runStatusGeneration.current || workspacePathRef.current !== workspacePath || workspaceScopeRef.current !== scope) return;
      setRunStatusScope(scope);
      setRunStatusPending(false);
      if (status.workspacePath !== workspacePath) { setRunStatus(null); setRunStatusError("Analysis status is unavailable for this workspace."); return; }
      setRunStatus(status);
      setRunStatusError(undefined);
      if (status.latestManualRequest) setAnalysisMessage(undefined);
      const recommendationId = status.assessment?.report?.recommendationId;
      if (recommendationId) {
        void getTaskmasterRecommendation(baseUrl, recommendationId, workspacePath ?? "").then((recommendation) => {
          if (generation !== runStatusGeneration.current || workspacePathRef.current !== workspacePath || workspaceScopeRef.current !== scope) return;
          // The selected lifecycle read, not the report, owns list membership.
          if (
            currentViewKey.current.view === "to-review" && isActiveBrainRecommendation(recommendation)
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
      if (isCurrent()) { setRunStatusScope(scope); setRunStatusPending(false); setRunStatus(null); setRunStatusError(cause instanceof Error ? cause.message : "Couldn't load analysis status."); }
    });
  }, [workspacePath, source.scope]);

  useEffect(() => {
    if (!hasWorkspace || !taskmasterReady) { ++runStatusGeneration.current; return; }
    let cancelled = false;
    setRunStatusPending(true);
    setSettingsPending(true);
    setSettingsStatus(null);
    void window.orkworks.getBackendUrl().then(baseUrl => {
      if (!cancelled) refreshRunStatus(baseUrl);
    }).catch(() => { if (!cancelled) { setRunStatus(null); setRunStatusScope(source.scope); setRunStatusPending(false); setSettingsPending(false); setRunStatusError("Couldn't load analysis status."); } });
    return () => { cancelled = true; ++runStatusGeneration.current; };
  }, [hasWorkspace, taskmasterReady, workspacePath, refreshRunStatus, source.revision]);

  const refresh = useCallback(async ({ afterPending = false, sourceRevision, legacyOnly = false }: {
    afterPending?: boolean;
    sourceRevision?: number;
    legacyOnly?: boolean;
  } = {}) => {
    if (!hasWorkspace || !taskmasterReady) return;
    const generation = ++refreshGeneration.current;
    const fromSource = sourceRevision !== undefined;
    const key = viewKey;
    const isCurrent = () => generation === refreshGeneration.current && currentViewKey.current === key
      && workspacePathRef.current === workspacePath
      && (!fromSource || latestSource.current.revision === sourceRevision);
    const focusedId = document.activeElement?.closest("[data-recommendation-id]")?.getAttribute("data-recommendation-id");
    if (focusedId && loadedViewRef.current === key) pendingFocus.current = { key, id: focusedId };
    else if (pendingFocus.current?.key !== key) pendingFocus.current = undefined;
    setPendingViewKey(key);
    // Retain same-view card geometry/focus during background invalidation.
    // The view/workspace key still fences switches, and a failed read hides it.
    if (!fromSource || loadedViewRef.current !== key) {
      setLoadedWorkspacePath(null);
      setInboxMeta(null);
      setDiagnostics([]);
      setActionResultUnavailable(false);
    }
    setRefreshFocusId(null);
    setError(undefined);
    try {
      const baseUrl = await window.orkworks.getBackendUrl();
      if (!isCurrent()) return;
      // Actions keeps its existing source. Its failure does not prevent a
      // separate bounded lifecycle read; only older-sidecar fallback needs it.
      const legacyRefresh = fromSource ? undefined : refreshList(afterPending);
      if (legacyRefresh) {
        void legacyRefresh.catch(() => {});
        refreshRunStatus(baseUrl);
      }
      let response: Awaited<ReturnType<typeof refreshList>>;
      let inbox: RecommendationInboxResponse | null = null;
      if (!legacyOnly) {
        try {
          inbox = await readInbox(key, baseUrl, workspacePath ?? "", afterPending);
        } catch (cause) {
          const missingRoute = cause instanceof ApiError && (cause.status === 404 || cause.status === 426);
          if (!missingRoute || key.view !== "to-review") throw cause;
        }
      }
      if (!isCurrent()) return;
      if (inbox) {
        response = inbox;
      } else {
        if (fromSource) {
          // The shared list may settle before the inbox route reports that it
          // is unsupported. Read the latest snapshot, not the start-time one.
          const latest = latestSource.current;
          if (latest.scope !== key.scope || latest.revision !== sourceRevision) return;
          if (latest.refreshing || latest.status === "loading") {
            waitingForLegacy.current = { key, revision: latest.revision };
            return; // Retry only the compatibility path on settlement.
          }
          if (latest.status === "unavailable") throw Error(latest.error ?? "Couldn't load recommendations.");
          response = latest.response;
        } else {
          response = await legacyRefresh!;
        }
      }
      if (!isCurrent()) return;
      let nextRecommendations = response.recommendations;
      if (blockedRecommendationId) {
        try {
          const blocked = await getTaskmasterRecommendation(baseUrl, blockedRecommendationId, workspacePath ?? "");
          if (!isCurrent()) return;
          if (isActiveBrainRecommendation(blocked)) {
            setBlockedRecommendation(blocked);
            if (!nextRecommendations.some(item => item.id === blocked.id)) nextRecommendations = [...nextRecommendations, blocked];
          } else {
            setBlockedRecommendation(undefined);
            setBlockedRecommendationId(undefined);
            setBlockedRecommendationRecoveryAllowed(false);
            setAnalysisMessage(undefined);
          }
        } catch (cause) {
          if (!isCurrent()) return;
          setBlockedRecommendation(undefined);
          setBlockedRecommendationRecoveryAllowed(false);
          if (cause instanceof ApiError && cause.status === 404) {
            setBlockedRecommendationId(undefined);
            setAnalysisMessage(undefined);
          } else {
            setAnalysisMessage("Blocking recommendation unavailable. Refresh to check its current status.");
          }
        }
      }
      if (
        focusedRecommendationId
        && !nextRecommendations.some((item) => item.id === focusedRecommendationId)
      ) {
        try {
          const detail = await getTaskmasterRecommendation(baseUrl, focusedRecommendationId, workspacePath ?? "");
          if (!isCurrent()) return;
          nextRecommendations = [...nextRecommendations, detail];
        } catch {
          // A stale history link should not make the actionable list fail.
        }
      }
      if (!isCurrent()) return;
      let nextActionResultUnavailable = false;
      if (inbox && actionResultId && !nextRecommendations.some(item => item.id === actionResultId)) {
        try {
          const detail = await getTaskmasterRecommendation(baseUrl, actionResultId, workspacePath ?? "");
          if (!isCurrent()) return;
          nextRecommendations = [...nextRecommendations, detail];
        } catch {
          if (!isCurrent()) return;
          nextActionResultUnavailable = true;
        }
      }
      if (!isCurrent()) return;
      setActionResultUnavailable(nextActionResultUnavailable);
      setBaseRecommendations(response.recommendations);
      setRecommendations(nextRecommendations);
      setLoadedWorkspacePath(workspacePath);
      setLoadedViewKey(key);
      // A successful guarded read can arrive in the same render as admission.
      // Member and predecessor access must be revalidated even when card bytes match.
      setEvidenceRevision(generation);
      setPendingViewKey(null);
      setInboxMeta(inbox);
      setLegacyInbox(inbox === null);
      if (pendingFocus.current?.key === key) {
        setRefreshFocusId(pendingFocus.current.id);
        pendingFocus.current = undefined;
      }
      setDiagnostics(response.diagnostics);
      setError(undefined);
    } catch (cause) {
      if (!isCurrent()) return;
      setLoadedViewKey(null);
      setPendingViewKey(null);
      setInboxMeta(null);
      setError(cause instanceof ApiError && (cause.status === 404 || cause.status === 426) ? "This sidecar does not expose lifecycle history. To review is still available." : cause instanceof Error ? cause.message : "Couldn't load recommendations.");
    }
  }, [blockedRecommendationId, focusedRecommendationId, hasWorkspace, taskmasterReady, workspacePath, refreshList, refreshRunStatus, viewKey, readInbox, actionResultId]);

  useEffect(() => {
    if (trackedWorkspacePath.current === workspacePath && trackedWorkspaceScope.current === source.scope) return;
    trackedWorkspacePath.current = workspacePath;
    trackedWorkspaceScope.current = source.scope;
    ++refreshGeneration.current;
    ++workspaceGeneration.current;
    surfacedAssessmentRecommendationIds.current.clear();
    setLoadedWorkspacePath(null);
    setLoadedViewKey(null);
    setInboxMeta(null);
    setLegacyInbox(false);
    setActionResult(null);
    setActionResultUnavailable(false);
    setBaseRecommendations([]);
    setRefreshFocusId(null);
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
  }, [workspacePath, source.scope]);

  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; ++refreshGeneration.current; ++workspaceGeneration.current; ++runStatusGeneration.current; };
  }, []);

  const lastSourceRead = useRef<{ scope: string; revision: number; refresh: typeof refresh } | null>(null);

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
      lastSourceRead.current = null;
      waitingForLegacy.current = null;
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
      lastSourceRead.current = null;
      waitingForLegacy.current = null;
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
    const previous = lastSourceRead.current;
    const sourceChanged = !previous || previous.scope !== source.scope || previous.revision !== source.revision;
    const retryLegacy = waitingForLegacy.current?.key === viewKey
      && waitingForLegacy.current.revision === source.revision && !source.refreshing && source.status !== "loading";
    if (!sourceChanged && previous?.refresh === refresh && !retryLegacy) return;
    waitingForLegacy.current = null;
    lastSourceRead.current = { scope: source.scope, revision: source.revision, refresh };
    // Invalidation starts an independent guarded inbox query. Completion of
    // the shared Actions list is not another invalidation; only compatibility
    // fallback needs to wait for its settled response.
    void refresh({ afterPending: sourceChanged, sourceRevision: source.revision, legacyOnly: retryLegacy });
  }, [refresh, hasWorkspace, taskmasterReady, source.scope, source.revision, source.refreshing, source.status, viewKey]);

  useEffect(() => {
    setDismissing(undefined);
    setDismissErrors({});
    setCleanupRunning(undefined);
    setCleanupErrors({});
  }, [workspacePath, hasWorkspace, taskmasterReady]);

  function captureWorkspaceGuard() {
    const generation = workspaceGeneration.current;
    const scope = source.scope;
    return () => generation === workspaceGeneration.current && workspacePathRef.current === workspacePath && workspaceScopeRef.current === scope;
  }

  async function analyzeNow() {
    if (!hasWorkspace || !taskmasterReady || analysisRequestBusy || configurationUnavailable) return;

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
        selectLifecycle("to-review");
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
    if (!hasWorkspace || !taskmasterReady || assessmentRequestBusy || configurationUnavailable) return;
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
        setBlockedRecommendation(recommendation);
        setBlockedRecommendationId(recommendation.id);
        selectLifecycle(recommendationInboxView(recommendation.status) ?? "to-review");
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
    const isCurrent = captureWorkspaceGuard();
    setAuditBusy(true);
    setAuditError(undefined);
    setAuditNotice(undefined);
    try {
      const baseUrl = await window.orkworks.getBackendUrl();
      if (!hasWorkspace || !taskmasterReady || !isCurrent()) return;
      const result = await runTaskmasterAudit(baseUrl, workspacePath ?? "");
      if (!hasWorkspace || !taskmasterReady || !isCurrent()) return;
      selectLifecycle("to-review");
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
      if (!isCurrent()) return;
      setAuditError(cause instanceof Error ? cause.message : "Couldn't run the audit.");
    } finally {
      if (isCurrent()) setAuditBusy(false);
    }
  }

  async function dismiss(id: string) {
    if (!hasWorkspace || !taskmasterReady) return;
    const isCurrent = captureWorkspaceGuard();
    const actionView = currentViewKey.current;
    setDismissing(id);
    setDismissErrors((current) => ({ ...current, [id]: "" }));
    try {
      await dismissTaskmasterRecommendation(id, undefined, workspacePath ?? "");
      if (!isCurrent()) return;
      setAuditNotice((current) => current?.recommendationId === id ? undefined : current);
      if (currentViewKey.current === actionView) setActionResult({ scope: source.scope, id });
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
    const actionView = currentViewKey.current;
    const { id } = recommendation;
    setCleanupRunning(id);
    setCleanupErrors((current) => ({ ...current, [id]: "" }));
    try {
      await onRunCleanup?.(recommendation);
      if (!isCurrent()) return;
      setAuditNotice((current) => current?.recommendationId === id ? undefined : current);
      if (currentViewKey.current === actionView) setActionResult({ scope: source.scope, id });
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

  const currentRunStatus = runStatusScope === source.scope && runStatus?.workspacePath === workspacePath ? runStatus : null;
  const currentRunError = runStatusScope === source.scope ? runStatusError : undefined;
  const statusRefreshing = runStatusPending || runStatusScope !== source.scope;
  const currentSettings = settingsStatus?.scope === source.scope ? settingsStatus.value : null;
  const availability = discoveryAvailability(currentSettings);
  // Explicit setup failures can prevent offering an admission; disabled background discovery alone cannot.
  const configurationUnavailable = availability.settings || Boolean(availability.blocked);
  const assessmentStatus = workspacePath ? taskmasterAssessmentForWorkspace(currentRunStatus, workspacePath) : null;
  const analysisRequestBusy = readinessBusy || taskmasterAnalysisRequestBusy(currentRunStatus, analysisBusy, assessmentBusy);
  const assessmentRequestBusy = readinessBusy || taskmasterAssessmentRequestBusy(currentRunStatus, analysisBusy, assessmentBusy);
  const analysisPending = Boolean(analysisRequestBaseline
    && !analysisStatusAdvanced(currentRunStatus, analysisRequestBaseline));
  const viewReady = hasWorkspace && taskmasterReady && loadedWorkspacePath === workspacePath && loadedViewKey === viewKey && !error;
  const viewCurrent = viewReady && pendingViewKey !== viewKey;
  const visibleRecommendations = viewReady
    ? filterPanelRecommendations(
        recommendations,
        originFilter,
        focusedRecommendationId,
        [blockedRecommendationId, legacyInbox ? null : actionResultId].filter((id): id is string => Boolean(id)),
        problemAreaFilter,
        legacyInbox ? undefined : lifecycleView,
      )
    : [];
  const showBestNext = viewCurrent && lifecycleView === "to-review" && !legacyInbox && !blockedRecommendationId && baseRecommendations.length > 0;
  const bestNext = showBestNext ? bestNextImprovement(filterPanelRecommendations(
    baseRecommendations, originFilter, null, [], problemAreaFilter, lifecycleView,
  ).filter(item => item.id !== dismissing && item.id !== cleanupRunning)) : null;
  const emptyState = inboxEmptyState({ status: statusRefreshing ? null : currentRunStatus, settings: currentSettings,
    pending: statusRefreshing || settingsPending, partial: diagnostics.length > 0, busy: analysisBusy || analysisPending || assessmentBusy || readinessBusy, error: Boolean(currentRunError) });
  const areaCounts = recommendationProblemAreaCounts(
    viewReady
      ? filterPanelRecommendations(baseRecommendations, originFilter, null, [], "all", legacyInbox ? undefined : lifecycleView) : [],
  );

  const readinessRecommendations = viewCurrent
    ? filterPanelRecommendations(baseRecommendations, "all", null, [], "all", legacyInbox ? undefined : lifecycleView) : null;
  function openReadinessRecommendation(id: string) {
    if (!readinessRecommendations?.some(item => item.id === id)) return;
    setOriginFilter("all");
    setProblemAreaFilter("all");
    if (expandedRecommendationId !== id) onToggleRecommendation(id);
    setRefreshFocusId(id);
  }

  useEffect(() => {
    if (!viewReady || !refreshFocusId || visibleRecommendations.some(item => item.id === refreshFocusId)) return;
    if (document.activeElement === document.body) lifecycleControls.current?.querySelector<HTMLButtonElement>('[aria-pressed="true"]')?.focus();
    setRefreshFocusId(null);
  }, [viewReady, refreshFocusId, visibleRecommendations]);

  return (
    <section className="recommendations-panel">
      <ReadinessPanel recommendationLinks={{ items: readinessRecommendations, viewLabel: lifecycleLabels[lifecycleView], onOpen: openReadinessRecommendation }}
        onHistory={setReadinessSnapshots} requestedSnapshot={readinessSource} key={source.scope} workspacePath={workspacePath ?? ''} enabled={hasWorkspace && taskmasterReady} configurationUnavailable={configurationUnavailable} disabled={configurationUnavailable || analysisBusy || assessmentBusy || Boolean(currentRunStatus?.activeAttempt)} analysisActive={analysisBusy || assessmentBusy || Boolean(currentRunStatus?.activeAttempt)} onBusyChange={setReadinessBusy} onSuggestion={(id) => { void refresh(); if (id) { selectLifecycle("to-review"); setOriginFilter("analysis"); setProblemAreaFilter("all"); } }} renderActions={readinessActions => <>
      <div className="recommendations-panel-header">
        <div><h2>Recommendations</h2><p>Review what matters. Choose what happens next.</p></div>
        <div className="recommendations-panel-actions">
          <div className="recommendation-assessment-actions">
            {readinessActions.findImprovement}
            <RecommendationMenu label="Other assessment options" primary>
              <div className="recommendation-menu-item">
                <button type="button" disabled={!hasWorkspace || !taskmasterReady || assessmentRequestBusy || configurationUnavailable} onClick={() => void assessWorkflow()}>
                  {assessmentBusy ? "Assessing…" : formatTaskmasterAssessmentAction(assessmentStatus)}
                </button>
                <p>Suggest one improvement without updating readiness.</p>
              </div>
              <div className="recommendation-menu-item">
                {readinessActions.checkReadiness}
                <p>Check how well this repository supports coding agents, and save the assessment for comparison.</p>
              </div>
              <div className="recommendation-menu-item recommendation-menu-item--separated">
                <button type="button" disabled={!hasWorkspace || !taskmasterReady || analysisRequestBusy || configurationUnavailable} onClick={() => void analyzeNow()}>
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
      {hasWorkspace && taskmasterReady && <section className="recommendation-status-strip" aria-label="Taskmaster status">
        <p className="recommendation-area-note">{settingsPending ? "Checking discovery prerequisites" : availability.label}{!settingsPending && availability.settings && onOpenSettings && <> · <button type="button" onClick={onOpenSettings}>Taskmaster settings</button></>}</p>
        <details className="recommendation-run-details">
          <summary aria-live="polite">Discovery: {statusRefreshing && !analysisBusy && !analysisPending ? "Checking status" : presentAnalysisStatus({status: currentRunStatus, requesting: analysisBusy, pending: analysisPending, error: currentRunError}, Date.now()).title}</summary>
          {statusRefreshing && !analysisBusy && !analysisPending ? <p role="status">Checking discovery status…</p> : <TaskmasterAnalysisStatus status={currentRunStatus} requesting={analysisBusy} pending={analysisPending} error={currentRunError} />}
        </details>
        <details className="recommendation-assessment-details">
          <summary aria-live="polite">Workflow review: {assessmentBusy ? "Requesting" : statusRefreshing ? "Checking status" : currentRunError ? "Unavailable" : workflowStatusLabel(assessmentStatus, Boolean(currentRunStatus))}</summary>
          {statusRefreshing && <p role="status">Checking workflow review status. {assessmentStatus?.report ? "Showing the last saved workflow report, not a currentness claim." : "Waiting for current status."}</p>}
          {assessmentStatus && (!statusRefreshing || assessmentStatus.report) ? <TaskmasterAssessmentSummary assessment={assessmentStatus} /> : !statusRefreshing && <p role="status">Workflow review status is unavailable or unknown.</p>}
        </details>
        <p className="recommendation-area-note" role="status">Readiness: {readinessActions.readinessStatus} · Improvement investigation: {readinessActions.improvementStatus}</p>
      </section>}
      </>} />
      {analysisMessage && <div className="recommendation-analysis-status" role="status">
        {viewCurrent && isUnverifiedAdvice(blockedRecommendation) && <p className="advice-warning" role="note">{unverifiedAdviceWarning}</p>}
        {viewCurrent && blockedRecommendation && <strong>{blockedRecommendation.title}</strong>}
        <p>{analysisMessage}</p>
        {viewCurrent && blockedRecommendation && visibleRecommendations.some(item => item.id === blockedRecommendation.id) && <button type="button" data-review-blocking onClick={() => reviewRecommendation(blockedRecommendation.id)}>Review blocking recommendation</button>}
        {viewCurrent && blockedRecommendation?.status === "executing" && blockedRecommendationRecoveryAllowed && <button
          type="button"
          disabled={dismissing === blockedRecommendation.id}
          onClick={() => void dismiss(blockedRecommendation.id)}
        >{dismissing === blockedRecommendation.id ? "Recovering…" : "Recover stuck recommendation"}</button>}
      </div>}
      {analysisError && <p className="recommendation-error" role="alert">{analysisError}</p>}
      {assessmentMessage && <div className="recommendation-analysis-run" role="status"><p>{assessmentMessage}</p>
        {!analysisMessage && viewCurrent && blockedRecommendation && visibleRecommendations.some(item => item.id === blockedRecommendation.id) && <button type="button" data-review-blocking onClick={() => reviewRecommendation(blockedRecommendation.id)}>Review blocking recommendation</button>}
      </div>}
      {assessmentError && <p className="recommendation-error" role="alert">{assessmentError}</p>}
      {auditNotice && <div className="recommendation-analysis-status" role="status"><p>{auditNotice.message}</p></div>}
      {auditError && <p className="recommendation-error" role="alert">{auditError}</p>}
      {!hasWorkspace ? <EmptyState message="Choose a workspace to view recommendations." /> : !taskmasterReady ? <p role="status">Taskmaster is unavailable while the workspace or backend is not ready.</p> : null}
      {error && <><p className="recommendation-error" role="alert">{error}</p>{hasWorkspace && taskmasterReady && <button type="button" onClick={() => void refresh()}>Refresh recommendations</button>}</>}
      <DiagnosticList diagnostics={viewCurrent ? diagnostics : []} />
      <div ref={lifecycleControls} className="recommendation-lifecycle-controls" role="group" aria-label="Filter by lifecycle">
        {lifecycleViews.map(view => (
          <button key={view} type="button" data-recommendation-view={view} aria-pressed={lifecycleView === view}
            onClick={() => selectLifecycle(view)}>
            {lifecycleLabels[view]}{viewReady && inboxMeta ? " (" + inboxMeta.totals[inboxTotalKeys[view]] + ")" : ""}
          </button>
        ))}
      </div>
      {viewReady && inboxMeta && <p className="recommendation-area-note recommendation-lifecycle-note" role="status">{viewCurrent ? "Lifecycle totals include all origins and areas available in this snapshot." : "Last loaded totals — refreshing recommendations; not current."}</p>}
      {viewReady && inboxMeta?.historyWindow && <p className="recommendation-history-window">
        History: {inboxMeta.recommendations.length} of {inboxMeta.totals.history} available records.
        {inboxMeta.historyWindow.hasOlder ? " Older records are not loaded." : ""} Filters apply to loaded cards.
      </p>}
      {viewCurrent && legacyInbox && <p className="recommendation-area-note">Lifecycle views unavailable on this sidecar. Showing the existing actionable list.</p>}
      {!viewCurrent && !error && hasWorkspace && taskmasterReady && !(viewReady && inboxMeta) && <p role="status">{viewReady ? "Last loaded counts — refreshing recommendations; not current." : "Loading recommendations..."}</p>}
      <div className="recommendations-list-heading">
        <h3>{lifecycleLabels[lifecycleView]} {viewReady && <span>{areaCounts[problemAreaFilter]}</span>}</h3>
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
            {problemAreaFilters.map(area => <option key={area} value={area}>{problemAreaLabels[area]}{viewReady ? " (" + areaCounts[area] + ")" : ""}</option>)}
          </select>
        </label>
        <label htmlFor="recommendation-group-areas">
          <input id="recommendation-group-areas" type="checkbox" checked={groupByArea}
            onChange={event => setGroupByArea(event.target.checked)} /> Group by area
        </label>
        <button className="recommendation-clear-filters" type="button" disabled={originFilter === "all" && problemAreaFilter === "all"}
          onClick={() => { setOriginFilter("all"); setProblemAreaFilter("all"); }}>Clear filters</button>
      </div>
      {viewCurrent && actionResultUnavailable && <p role="status" className="recommendation-area-note">The recorded action result is unavailable. No completion is inferred.</p>}
      {viewCurrent && visibleRecommendations.length > areaCounts[problemAreaFilter] && (
        <p className="recommendation-area-note">Linked, blocking, or latest action-result recommendations are also shown outside the filters.</p>
      )}
      {visibleRecommendations.length === 0 && viewCurrent && problemAreaFilter !== "all" && (
        <p className="recommendations-filter-empty" role="status">No recommendations match this problem area and origin.</p>
      )}
      {visibleRecommendations.length === 0 && viewCurrent
        && originFilter !== "all" && problemAreaFilter === "all" && (
        originFilter === "cleanup" && lifecycleView === "to-review" ? (
          <div className="recommendations-filter-empty" role="status">
            <p>{panelEmptyMessage("cleanup")}</p>
            <button type="button" disabled={auditBusy} onClick={() => void runAudit()}>
              {auditBusy ? "Checking backlog…" : "Check recommendation backlog"}
            </button>
          </div>
        ) : (
          <p className="recommendations-filter-empty" role="status">{lifecycleView === "to-review" ? panelEmptyMessage(originFilter) : "No recommendations match this filter in the loaded view."}</p>
        )
      )}
      {visibleRecommendations.length === 0 && viewCurrent
        && originFilter === "all" && problemAreaFilter === "all"
        && !analysisMessage && !blockedRecommendation && (
        <EmptyState message={lifecycleView === "to-review" ? emptyState.message : diagnostics.length ? "No matching records in this partial result." : "No recommendations in this view."}
          action={lifecycleView === "to-review" && emptyState.action === "settings" && onOpenSettings ? { label: "Taskmaster settings", onClick: onOpenSettings }
            : lifecycleView === "to-review" && emptyState.action === "refresh" ? { label: "Refresh status", onClick: () => void refresh() } : undefined} />
      )}
      {showBestNext && <section className="recommendation-best-next" aria-label="Best next improvement">
        <h3>Best next improvement</h3>
        {bestNext ? <>
          <strong>{bestNext.recommendation.title}</strong>
          <p>{bestNext.reason}</p>
          <p className="recommendation-area-note">Suggested for review among matching eligible proposals: impact, then confidence; recurrence only breaks observation ties.</p>
          {isUnverifiedAdvice(bestNext.recommendation) && <p className="advice-warning" role="note">{unverifiedAdviceWarning}</p>}
          <button type="button" data-best-next-review onClick={() => reviewRecommendation(bestNext.recommendation.id)}>Review details</button>
        </> : <p>No qualifying or clearly preferred improvement in this view.</p>}
      </section>}
      {visibleRecommendations.length > 0 && (groupByArea
        ? problemAreaFilters.filter(area => area !== "all").flatMap(area => {
          const cards = visibleRecommendations.filter(recommendation => recommendationProblemAreaGroup(recommendation) === area);
          return cards.length ? [<h4 key={`area-${area}`} className="recommendation-area-heading">{`${problemAreaLabels[area]} (${cards.length})`}</h4>, ...cards.map(renderCard)] : [];
        })
        : visibleRecommendations.map(renderCard))}
    </section>
  );

  function reviewRecommendation(id: string) {
    if (!viewCurrent || currentViewKey.current !== viewKey || !visibleRecommendations.some(item => item.id === id)) return;
    if (expandedRecommendationId !== id) onToggleRecommendation(id);
    setRefreshFocusId(id);
  }

  function renderCard(recommendation: WorkflowRecommendation) {
    return (
      <RecommendationCard
        key={recommendation.id}
        recommendation={recommendation}
        readinessSnapshots={readinessSnapshots}
        onOpenReadiness={(snapshotId) => setReadinessSource({ snapshotId })}
        onDismiss={dismiss}
        onSelectSession={onSelectSession}
        knownSessionIds={knownSessionIds}
        onFixWithAi={onFixWithAi}
        onRunCleanup={runCleanup}
        canFixWithAi={canFixWithAi}
        dismissing={dismissing === recommendation.id}
        cleanupRunning={cleanupRunning === recommendation.id}
        error={dismissErrors[recommendation.id] || cleanupErrors[recommendation.id] || undefined}
        refreshing={!viewCurrent}
        evidenceRevision={evidenceRevision}
        focused={recommendation.id === focusedRecommendationId}
        expanded={recommendation.id === expandedRecommendationId}
        onToggle={() => onToggleRecommendation(recommendation.id)}
        focusRequested={recommendation.id === focusRecommendationId || recommendation.id === refreshFocusId}
        onFocusHandled={() => {
          if (recommendation.id === refreshFocusId) setRefreshFocusId(null);
          if (recommendation.id === focusRecommendationId) onRecommendationFocusHandled(recommendation.id);
        }}
      />
    );
  }
}

function ResurfacedLineage({ recommendation, refreshing, evidenceRevision }: { recommendation: WorkflowRecommendation; refreshing: boolean; evidenceRevision: number }) {
  const supersedesRecommendationId = recommendation.workflowImprovement.supersedesRecommendationId;
  const redacted = recommendation.assessment?.accessRedacted === true;
  const key = JSON.stringify([recommendation.workspaceId, recommendation.id, recommendation.updatedAt, supersedesRecommendationId, redacted, evidenceRevision]);
  const [lookup, setLookup] = useState<{ key: string; predecessor: WorkflowRecommendation | null } | null>(null);

  useEffect(() => {
    setLookup(null);
    if (!supersedesRecommendationId || refreshing || redacted) return;
    let cancelled = false;
    void (async () => {
      try {
        const baseUrl = await window.orkworks.getBackendUrl();
        if (cancelled) return;
        const detail = await getTaskmasterRecommendation(baseUrl, supersedesRecommendationId, recommendation.workspaceId);
        if (cancelled) return;
        if (detail.id !== supersedesRecommendationId) throw new Error("Invalid lineage detail");
        setLookup({ key, predecessor: detail });
      } catch {
        if (!cancelled) setLookup({ key, predecessor: null });
      }
    })();
    return () => { cancelled = true; };
  }, [key, refreshing, redacted]);

  if (!supersedesRecommendationId) return null;
  const predecessor = !refreshing && lookup?.key === key ? lookup.predecessor : null;
  if (redacted) {
    return <p className="recommendation-lineage" role="status">Evidence access changed; earlier recommendation details unavailable. Recorded predecessor: {supersedesRecommendationId}.</p>;
  }
  if (predecessor?.assessment?.accessRedacted) {
    return <p className="recommendation-lineage" role="status">Earlier recommendation evidence access changed. Recorded predecessor: {supersedesRecommendationId}.</p>;
  }
  if (refreshing || lookup?.key !== key) {
    return <p className="recommendation-lineage" role="status">Loading earlier recommendation ({supersedesRecommendationId})…</p>;
  }
  if (predecessor?.status === "dismissed") {
    const reasons = retainedResurfacingReasons(recommendation, predecessor);
    const dismissedAt = predecessor.workflowImprovement.dismissalWatermark?.dismissedAt;
    return (
      <p className="recommendation-lineage" role="status">
        {isUnverifiedAdvice(predecessor) && <><span className="advice-warning">{unverifiedAdviceWarning}</span>{' '}</>}
        Resurfaced after a recorded dismissal of “{predecessor.title}”{dismissedAt ? ` at ${dismissedAt}` : " (dismissal time unavailable)"}.
        {" "}Replaces {supersedesRecommendationId}. {reasons.length ? reasons.join(" ") : "Qualifying new evidence is not established by the retained record."}
      </p>
    );
  }
  if (predecessor) {
    const laterEvidence = retainedCompletionEvidence(recommendation, predecessor);
    return (
      <p className="recommendation-lineage" role="status">
        {isUnverifiedAdvice(predecessor) && <><span className="advice-warning">{unverifiedAdviceWarning}</span>{' '}</>}
        Replaces “{predecessor.title}” ({predecessor.status}, {supersedesRecommendationId}).
        {laterEvidence === null && " Later evidence not established from this retained record."}
        {laterEvidence && (
          <> Retained evidence dated after recorded completion: {laterEvidence.count} retained observation{laterEvidence.count === 1 ? "" : "s"} in this successor
            (recorded completion {laterEvidence.completedAt}; latest qualifying observation {laterEvidence.latestObservedAt}).
            {" "}This compares recorded dates only, not evidence of effectiveness or when friction occurred.</>
        )}
      </p>
    );
  }
  return (
    <p className="recommendation-lineage" role="status">
      Replaces an earlier recommendation ({supersedesRecommendationId}). Earlier recommendation details unavailable.
    </p>
  );
}

export default RecommendationsPanel;
