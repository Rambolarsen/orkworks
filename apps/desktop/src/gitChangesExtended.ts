import type {
  GitChangesRequest, GitChangesResult, GitExtendedEligibility, GitExtendedFailure, GitExtendedStatus,
} from "./gitChangesTypes";

export type ExtendedInspectionUpdate =
  | {phase:"starting"}
  | {phase:"cancelling"; view?:GitExtendedStatus}
  | {phase:"observed"; view:GitExtendedStatus}
  | {phase:"failed"; reason:GitExtendedFailure["reason"]; error:string; retryReceipt:boolean};

interface Options {
  sessionId: string;
  eligibility: GitExtendedEligibility;
  read: (request: GitChangesRequest) => Promise<GitChangesResult>;
  onUpdate: (update: ExtendedInspectionUpdate) => void;
  schedule?: (callback: () => void, delayMs: number) => (() => void);
}

const opaqueId = (value: unknown): value is string => typeof value === "string" &&
  /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/.test(value);
const terminal = (view: GitExtendedStatus) => view.status !== "running" && view.status !== "cancelling";
function validView(view: GitExtendedStatus, sessionId: string): boolean {
  const hasCapture = view.status === "complete" || view.status === "partial";
  if (!["running", "cancelling", "complete", "partial", "unavailable", "cancelled"].includes(view.status) ||
    !Number.isSafeInteger(view.elapsedMs) || view.elapsedMs < 0 || !Number.isFinite(Date.parse(view.startedAt)) ||
    (terminal(view) ? typeof view.finishedAt !== "string" || !Number.isFinite(Date.parse(view.finishedAt)) : view.finishedAt !== null)) return false;
  if (!hasCapture) return view.capture === undefined && view.snapshotId === null;
  return opaqueId(view.snapshotId) && !!view.capture && view.capture.sessionId === sessionId &&
    view.capture.comparison === "uncommitted" && view.capture.snapshotId === view.snapshotId &&
    view.capture.partial === (view.status === "partial") && Array.isArray(view.capture.files);
}

export function validExtendedEligibility(value: GitExtendedEligibility | undefined): value is GitExtendedEligibility {
  return !!value && value.reason === "timeBudget" && value.budgetSeconds === 60 && opaqueId(value.receipt) &&
    Number.isSafeInteger(value.backendGeneration) && value.backendGeneration >= 0;
}

const defaultSchedule = (callback: () => void, delay: number) => {
  const timer = setTimeout(callback, delay);
  return () => clearTimeout(timer);
};

/** One explicit operation, owned by the panel's exact scope. It never
 * restarts, retargets, renews after disposal, or polls concurrently. */
export function startExtendedInspection({sessionId, eligibility, read, onUpdate, schedule = defaultSchedule}: Options) {
  let operationId: string | null = null;
  let disposed = false;
  let finished = false;
  let cancelRequested = false;
  let cancelSent = false;
  let pollInFlight = false;
  let cancelInFlight = false;
  let lastView: GitExtendedStatus | undefined;
  let retireTimer: (() => void) | null = null;
  const backendGeneration = eligibility.backendGeneration;

  function clearPoll() {
    retireTimer?.();
    retireTimer = null;
  }
  function request(value: GitChangesRequest): Promise<GitChangesResult> {
    try { return read(value); }
    catch (error) { return Promise.reject(error); }
  }
  function emit(update: ExtendedInspectionUpdate) {
    if (!disposed) onUpdate(update);
  }
  function fail(error: unknown, reason: GitExtendedFailure["reason"] = "unavailable", retryReceipt = false) {
    if (disposed || finished) return;
    if (operationId) sendCancel(true);
    finished = true;
    clearPoll();
    emit({phase:"failed", reason, error:error instanceof Error ? error.message : String(error),
      retryReceipt: retryReceipt && !cancelRequested});
  }
  function acceptView(result: GitChangesResult) {
    if (disposed || finished) return;
    if ("kind" in result && result.kind === "extendedFailure" && result.backendGeneration === backendGeneration) {
      fail(result.error, result.reason);
      return;
    }
    if (!("kind" in result) || result.kind !== "extendedStatus" || result.operationId !== operationId ||
      result.backendGeneration !== backendGeneration ||
      !validView(result, sessionId)) {
      fail("Inspection source changed; refresh.", "stale");
      return;
    }
    lastView = result;
    if (terminal(result)) {
      finished = true;
      clearPoll();
      emit({phase:"observed", view:result});
    } else if (cancelRequested && result.status === "running") {
      emit({phase:"cancelling", view:result});
    } else {
      emit({phase:"observed", view:result});
    }
  }
  function schedulePoll(delay = 1000) {
    if (disposed || finished || !operationId || pollInFlight || cancelInFlight || retireTimer) return;
    retireTimer = schedule(() => {
      retireTimer = null;
      if (disposed || finished || !operationId || pollInFlight) return;
      pollInFlight = true;
      void request({sessionId,kind:"extendedObserve",operationId,backendGeneration})
        .then(acceptView, error => fail(error))
        .finally(() => {pollInFlight = false; schedulePoll();});
    }, delay);
  }
  function sendCancel(silent = false) {
    if (!operationId || cancelSent || finished) return;
    cancelSent = true;
    clearPoll();
    const pending = request({sessionId,kind:"extendedCancel",operationId,backendGeneration});
    if (silent || disposed) {
      // A lost/replaced transport is recovered by the server observation lease.
      void pending.catch(() => {});
      return;
    }
    cancelInFlight = true;
    void pending.then(acceptView, error => fail(error))
      .finally(() => {cancelInFlight = false; schedulePoll();});
  }

  emit({phase:"starting"});
  if (!validExtendedEligibility(eligibility)) {
    fail("Inspection eligibility expired; refresh.", "stale");
  } else {
    void request({sessionId,kind:"extendedStart",receipt:eligibility.receipt,backendGeneration})
      .then(result => {
        if ("kind" in result && result.kind === "extendedFailure" && result.backendGeneration === backendGeneration) {
          fail(result.error, result.reason, result.reason === "busy");
          return;
        }
        if (!("kind" in result) || result.kind !== "extendedStart" ||
          result.backendGeneration !== backendGeneration || !opaqueId(result.operationId)) {
          fail("Inspection start unavailable; refresh.", "stale");
          return;
        }
        operationId = result.operationId;
        // A response can arrive after the scope's cleanup, including after
        // navigating away while start was still in flight.
        if (disposed) { sendCancel(true); return; }
        if (cancelRequested) sendCancel();
        else schedulePoll(0);
      }, error => fail(error));
  }

  return {
    cancel() {
      if (disposed || finished || cancelRequested) return;
      cancelRequested = true;
      emit({phase:"cancelling", ...(lastView ? {view:lastView} : {})});
      sendCancel();
    },
    dispose() {
      if (disposed) return;
      disposed = true;
      clearPoll();
      sendCancel(true);
    },
  };
}
