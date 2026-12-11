import type { GitChangesRequest, GitChangesResult, GitChangesCapture, GitExtendedEligibility, GitExtendedOperationStatus, GitExtendedStatus } from "./gitChangesTypes.ts";

const record = (value: unknown): value is Record<string, unknown> => !!value && typeof value === "object" && !Array.isArray(value);
const opaque = (value: unknown): value is string => typeof value === "string" && /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/.test(value);
const generation = (value: unknown): value is number => typeof value === "number" && Number.isSafeInteger(value) && value >= 0;
const onlyKeys = (value: Record<string, unknown>, allowed: readonly string[]) => Object.keys(value).every(key => allowed.includes(key));

export function validateGitChangesRequest(value: unknown): asserts value is GitChangesRequest {
  if (!record(value)) throw new Error("Invalid changes request.");
  const r = value;
  const id = (v: unknown) => typeof v === "string" && v.length <= 256 && /^[a-zA-Z0-9_-]+$/.test(v);
  const validBaseRef = (v: unknown) => typeof v === "string" && v.length <= 4096 && /^refs\/(heads|remotes)\/[^\s~^:?*\[\]\\]+$/.test(v);
  const validCommitOid = (v: unknown) => typeof v === "string" && /^[0-9a-f]{40}$/.test(v);
  if (!id(r.sessionId)) throw new Error("Invalid session ID.");
  if (r.kind === "bases") return;
  if (r.kind === "capture" && (r.comparison === "uncommitted" || r.comparison === "branch") &&
    (r.baseRef === undefined || validBaseRef(r.baseRef)) &&
    (r.commitOid === undefined || (r.comparison === "branch" && validBaseRef(r.baseRef) && validCommitOid(r.commitOid)))) return;
  if (r.kind === "file" && id(r.snapshotId) && id(r.fileId)) return;
  if (r.kind === "extendedStart" && opaque(r.receipt) && generation(r.backendGeneration) &&
    onlyKeys(r, ["sessionId", "kind", "receipt", "backendGeneration"])) return;
  if ((r.kind === "extendedObserve" || r.kind === "extendedCancel") && opaque(r.operationId) && generation(r.backendGeneration) &&
    onlyKeys(r, ["sessionId", "kind", "operationId", "backendGeneration"])) return;
  throw new Error("Invalid changes request.");
}

function typedEligibility(value: unknown, backendGeneration: number | undefined): GitExtendedEligibility | null {
  if (!generation(backendGeneration) || !record(value) || value.reason !== "timeBudget" ||
    value.budgetSeconds !== 60 || !opaque(value.receipt)) return null;
  return { reason: "timeBudget", budgetSeconds: 60, receipt: value.receipt, backendGeneration };
}

const statusValues: readonly GitExtendedOperationStatus[] = ["running", "cancelling", "complete", "partial", "unavailable", "cancelled"];
const isoTime = (value: unknown): value is string => typeof value === "string" && Number.isFinite(Date.parse(value));
function extendedStatus(body: unknown, input: Extract<GitChangesRequest, {kind:"extendedObserve"|"extendedCancel"}>): GitExtendedStatus {
  if (!record(body) || body.operationId !== input.operationId ||
    !statusValues.includes(body.status as GitExtendedOperationStatus) ||
    typeof body.elapsedMs !== "number" || !Number.isSafeInteger(body.elapsedMs) || body.elapsedMs < 0 ||
    !isoTime(body.startedAt)) throw new Error("Invalid extended inspection response.");
  const status = body.status as GitExtendedOperationStatus;
  const active = status === "running" || status === "cancelling";
  const hasCapture = status === "complete" || status === "partial";
  if ((active ? body.finishedAt !== null : !isoTime(body.finishedAt)) ||
    (hasCapture ? !opaque(body.snapshotId) : body.snapshotId !== null)) throw new Error("Invalid extended inspection response.");
  if (hasCapture) {
    if (!record(body.capture) || body.capture.sessionId !== input.sessionId ||
      body.capture.comparison !== "uncommitted" || body.capture.snapshotId !== body.snapshotId ||
      body.capture.partial !== (status === "partial") || !Array.isArray(body.capture.files)) {
      throw new Error("Inspection source changed; refresh.");
    }
  } else if (body.capture !== undefined) {
    throw new Error("Invalid extended inspection response.");
  }
  // Renderer generation is an Electron-owned witness, never a sidecar field.
  return {
    kind: "extendedStatus", backendGeneration: input.backendGeneration, operationId: input.operationId,
    status, elapsedMs: body.elapsedMs, startedAt: body.startedAt,
    finishedAt: body.finishedAt as string | null, snapshotId: body.snapshotId as string | null,
    ...(hasCapture ? {capture: body.capture as unknown as GitChangesCapture} : {}),
  };
}

export async function readGitChanges(
  baseUrl: string,
  input: unknown,
  token: string,
  fetchImpl: typeof fetch,
  signal: AbortSignal,
  backendGeneration?: number,
): Promise<GitChangesResult> {
  validateGitChangesRequest(input);
  const root = baseUrl + "/sessions/" + encodeURIComponent(input.sessionId);
  const init: RequestInit = {headers: {"x-orkworks-open-plan-token": token}, signal};
  let path: string;
  if (input.kind === "bases") path = root + "/git-change-bases";
  else if (input.kind === "file") path = root + "/git-changes/" + encodeURIComponent(input.snapshotId) + "/files/" + encodeURIComponent(input.fileId);
  else if (input.kind === "extendedStart" || input.kind === "extendedObserve" || input.kind === "extendedCancel") {
    if (input.backendGeneration !== backendGeneration) return {kind:"extendedFailure", reason:"stale",
      error:"Inspection backend changed; refresh.", backendGeneration:input.backendGeneration};
    path = root + "/git-changes/extended";
    if (input.kind === "extendedStart") {
      init.method = "POST";
      init.headers = {"x-orkworks-open-plan-token": token, "content-type": "application/json"};
      init.body = JSON.stringify({receipt: input.receipt});
    } else {
      path += "/" + encodeURIComponent(input.operationId);
      init.method = input.kind === "extendedObserve" ? "GET" : "DELETE";
    }
  } else {
    const query = new URLSearchParams({ comparison: input.comparison });
    if (input.comparison === "branch" && input.baseRef) query.set("baseRef", input.baseRef);
    if (input.comparison === "branch" && input.commitOid) query.set("commitOid", input.commitOid);
    path = root + "/git-changes?" + query;
  }

  const response = await fetchImpl(path, init);
  const body: unknown = await response.json();
  const eligible = input.kind === "capture" && input.comparison === "uncommitted" &&
    input.baseRef === undefined && input.commitOid === undefined && record(body)
    ? typedEligibility(body.extendedEligibility, backendGeneration) : null;
  if (!response.ok) {
    const error = record(body) && typeof body.error === "string" ? body.error : "Changes unavailable; refresh.";
    if (response.status === 422 && eligible) return {kind: "captureUnavailable", error, extendedEligibility: eligible};
    if (input.kind === "extendedStart" || input.kind === "extendedObserve" || input.kind === "extendedCancel") {
      return {kind: "extendedFailure", reason: response.status === 429 ? "busy" : response.status === 409 ? "stale" : "unavailable",
        error, backendGeneration: input.backendGeneration};
    }
    throw new Error(error);
  }
  if (input.kind === "extendedStart") {
    if (response.status !== 202 || !record(body) || !opaque(body.operationId)) throw new Error("Invalid extended inspection response.");
    return {kind: "extendedStart", operationId: body.operationId, backendGeneration: input.backendGeneration};
  }
  if (input.kind === "extendedObserve" || input.kind === "extendedCancel") return extendedStatus(body, input);
  if (record(body) && "extendedEligibility" in body) {
    const {extendedEligibility: _, ...ordinary} = body;
    // No action for a complete result, an unrelated comparison, an older
    // or untyped backend response, or missing Electron generation evidence.
    return (eligible && input.kind === "capture" && body.sessionId === input.sessionId && body.comparison === "uncommitted" && body.partial === true ? {...ordinary, extendedEligibility: eligible} : ordinary) as unknown as GitChangesResult;
  }
  return body as GitChangesResult;
}
