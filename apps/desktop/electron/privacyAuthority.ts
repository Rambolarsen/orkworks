/** Fixed desktop-main transport for stored provider authority and reviewed Peon grant approval. */
import { sidecarUrl, type SidecarFetchImpl } from "./sidecarClient.ts";

export type PrivacyRevision = number[];
export interface PrivacyGrantView {
  grantRevision: PrivacyRevision;
  workspace: string;
  purpose: "peon" | "taskmaster_manual" | "taskmaster_background";
  provider: string;
  model: string;
  endpoint: string | null;
  execution: "local" | "external" | "unknown";
  context: "peon_terminal" | "session_observations" | "workflow" | "source_code";
  exclusions: string[];
  disclosureVersion: number;
}
export type PrivacyAuthorityView = { dispatchIntegration: "not-integrated" } & (
  { state: "stored"; revision: PrivacyRevision | null; locallyDenied: boolean; grants: PrivacyGrantView[] }
  | { state: "recovery-required"; pendingId: string }
  | { state: "corrupt"; recoveryToken: number[] }
);
export type PrivacyAuthorityMutation =
  | { action: "approvePeon"; expectedRevision: PrivacyRevision | null; reviewToken: number[] }
  | { action: "revokeGrant"; expectedRevision: PrivacyRevision | null; grantRevision: PrivacyRevision }
  | { action: "revokeAll"; expectedRevision: PrivacyRevision | null }
  | { action: "recoverPending"; pendingId: string }
  | { action: "recoverCorrupt"; recoveryToken: number[] };

export interface PeonDisclosureContextLimits {
  outputPrefixMaxScalars: number;
  titleInstructionPrefixMaxScalars: number;
  titleRecentOutputSuffixMaxScalars: number;
  derivedPrReferenceMaxCount: number;
  derivedPrReferenceMaxDigits: number;
  derivedPrReferenceSource: {
    outputAndFinalScan: "full-available-terminal-output";
    title: "full-user-instruction";
  };
  titleIncludesContextualRefinementFlag: true;
}

export interface PeonDisclosurePreview {
  state: "preview-only";
  dispatchIntegration: "not-integrated";
  workspace: string;
  purpose: "peon";
  provider: "ollama";
  model: string;
  endpoint: string;
  execution: "local" | "external" | "unknown";
  automatic: true;
  context: "peon_terminal";
  disclosureVersion: number;
  terminalMayContainPrivateContent: true;
  contextLimits: PeonDisclosureContextLimits;
}

export interface PeonDisclosureReview {
  state: "review-ready";
  dispatchIntegration: "not-integrated";
  workspace: string;
  purpose: "peon";
  provider: "ollama";
  model: string;
  endpoint: string;
  execution: "local" | "external" | "unknown";
  automatic: true;
  context: "peon_terminal";
  disclosureVersion: number;
  terminalMayContainPrivateContent: true;
  contextLimits: PeonDisclosureContextLimits;
  expectedRevision: PrivacyRevision | null;
  reviewToken: number[];
}

interface PrivacyContext {
  port: number;
  token: string;
  signal: AbortSignal;
  assertCurrent(): void;
}
interface PrivacyAuthorityIpcDependencies {
  handle(name: string, handler: (event: unknown, ...args: unknown[]) => Promise<unknown>): void;
  withReady<T>(operation: (context: PrivacyContext) => Promise<T>): Promise<T>;
  enqueueSettingsWrite<T>(operation: () => Promise<T>): Promise<T>;
  assertPeonSettingsRestored(): void;
  fetcher?: SidecarFetchImpl;
}
const MAX_RESPONSE = 2 * 1024 * 1024;
const record = (value: unknown): value is Record<string, unknown> => !!value && typeof value === "object" && !Array.isArray(value);
const exactKeys = (value: Record<string, unknown>, keys: string[]) => Object.keys(value).length === keys.length && keys.every(key => Object.hasOwn(value, key));
const bytes = (value: unknown, length: number): value is number[] => Array.isArray(value) && value.length === length && Array.from(value).every(item => Number.isInteger(item) && item >= 0 && item <= 255);
const revision = (value: unknown): value is PrivacyRevision => bytes(value, 16) && (value[6] & 0xf0) === 0x40 && (value[8] & 0xc0) === 0x80;
const expectedRevision = (value: unknown): value is PrivacyRevision | null => value === null || revision(value);
const pendingId = (value: unknown): value is string => typeof value === "string" && /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(value);
const text = (value: unknown, limit: number): value is string => typeof value === "string" && value.length > 0 && Buffer.byteLength(value) <= limit && !/[\x00-\x1f\x7f-\x9f]/u.test(value);
const oneOf = <T extends string>(value: unknown, options: readonly T[]): value is T => typeof value === "string" && options.includes(value as T);

function mutation(raw: unknown): PrivacyAuthorityMutation {
  if (record(raw)) {
    if (raw.action === "approvePeon" && exactKeys(raw, ["action", "expectedRevision", "reviewToken"]) && expectedRevision(raw.expectedRevision) && bytes(raw.reviewToken, 32))
      return { action: raw.action, expectedRevision: raw.expectedRevision && [...raw.expectedRevision], reviewToken: [...raw.reviewToken] };
    if (raw.action === "revokeAll" && exactKeys(raw, ["action", "expectedRevision"]) && expectedRevision(raw.expectedRevision))
      return { action: raw.action, expectedRevision: raw.expectedRevision && [...raw.expectedRevision] };
    if (raw.action === "revokeGrant" && exactKeys(raw, ["action", "expectedRevision", "grantRevision"]) && expectedRevision(raw.expectedRevision) && revision(raw.grantRevision))
      return { action: raw.action, expectedRevision: raw.expectedRevision && [...raw.expectedRevision], grantRevision: [...raw.grantRevision] };
    if (raw.action === "recoverPending" && exactKeys(raw, ["action", "pendingId"]) && pendingId(raw.pendingId))
      return { action: raw.action, pendingId: raw.pendingId };
    if (raw.action === "recoverCorrupt" && exactKeys(raw, ["action", "recoveryToken"]) && bytes(raw.recoveryToken, 32))
      return { action: raw.action, recoveryToken: [...raw.recoveryToken] };
  }
  throw Error("Invalid privacy authority request");
}

function invalidResponse(label = "Invalid privacy authority response"): never { throw Error(label); }
const positiveInt = (value: unknown): value is number => typeof value === "number" && Number.isInteger(value) && value >= 1 && value <= 0xffffffff;
function canonicalOrigin(value: unknown): value is string {
  return typeof value === "string" && endpoint(value) && !value.endsWith("/") && !value.includes("?") && !value.includes("#");
}
function endpoint(value: unknown): value is string | null {
  if (value === null) return true;
  if (!text(value, 2048)) return false;
  try {
    const url = new URL(value);
    return ["http:", "https:"].includes(url.protocol) && !url.username && !url.password && url.pathname === "/" && !url.search && !url.hash;
  } catch { return false; }
}
function grant(raw: unknown): PrivacyGrantView {
  if (!record(raw) || !revision(raw.grantRevision) || !text(raw.workspace, 4096)
    || !oneOf(raw.purpose, ["peon", "taskmaster_manual", "taskmaster_background"] as const)
    || !text(raw.provider, 256) || !text(raw.model, 512) || !endpoint(raw.endpoint)
    || !oneOf(raw.execution, ["local", "external", "unknown"] as const)
    || !oneOf(raw.context, ["peon_terminal", "session_observations", "workflow", "source_code"] as const)
    || !Array.isArray(raw.exclusions) || raw.exclusions.length > 64 || !raw.exclusions.every(value => text(value, 512))
    || typeof raw.disclosureVersion !== "number" || !Number.isInteger(raw.disclosureVersion) || raw.disclosureVersion < 1 || raw.disclosureVersion > 0xffffffff) invalidResponse();
  if ((raw.provider === "ollama" && raw.endpoint === null)
    || (raw.purpose === "peon" ? raw.context !== "peon_terminal" || raw.exclusions.length !== 0 : raw.context === "peon_terminal")) invalidResponse();
  return { grantRevision: raw.grantRevision, workspace: raw.workspace, purpose: raw.purpose,
    provider: raw.provider, model: raw.model, endpoint: raw.endpoint, execution: raw.execution,
    context: raw.context, exclusions: raw.exclusions, disclosureVersion: raw.disclosureVersion };
}
function view(raw: unknown): PrivacyAuthorityView {
  if (!record(raw) || raw.dispatchIntegration !== "not-integrated") invalidResponse();
  const dispatchIntegration = raw.dispatchIntegration;
  if (raw.state === "stored" && expectedRevision(raw.revision) && typeof raw.locallyDenied === "boolean"
    && Array.isArray(raw.grants) && raw.grants.length <= 256 && (raw.revision !== null || raw.grants.length === 0)) {
    const grants = raw.grants.map(grant);
    if (new Set(grants.map(item => JSON.stringify(item.grantRevision))).size !== grants.length) invalidResponse();
    return { dispatchIntegration, state: raw.state, revision: raw.revision, locallyDenied: raw.locallyDenied, grants };
  }
  if (raw.state === "recovery-required" && pendingId(raw.pendingId))
    return { dispatchIntegration, state: raw.state, pendingId: raw.pendingId };
  if (raw.state === "corrupt" && bytes(raw.recoveryToken, 32))
    return { dispatchIntegration, state: raw.state, recoveryToken: raw.recoveryToken };
  return invalidResponse();
}

function peonDisclosureFields<State extends "preview-only" | "review-ready">(
  raw: unknown,
  expectedState: State,
  invalidMessage: string,
): Omit<PeonDisclosurePreview, "state"> & { state: State } {
  if (!record(raw)
    || raw.state !== expectedState
    || raw.dispatchIntegration !== "not-integrated"
    || !text(raw.workspace, 4096)
    || raw.purpose !== "peon"
    || raw.provider !== "ollama"
    || !text(raw.model, 512)
    || !canonicalOrigin(raw.endpoint)
    || !oneOf(raw.execution, ["local", "external", "unknown"] as const)
    || raw.automatic !== true
    || raw.context !== "peon_terminal"
    || !positiveInt(raw.disclosureVersion)
    || raw.terminalMayContainPrivateContent !== true
    || !record(raw.contextLimits)) invalidResponse(invalidMessage);
  const limits = raw.contextLimits;
  if (!positiveInt(limits.outputPrefixMaxScalars)
    || !positiveInt(limits.titleInstructionPrefixMaxScalars)
    || !positiveInt(limits.titleRecentOutputSuffixMaxScalars)
    || !positiveInt(limits.derivedPrReferenceMaxCount)
    || !positiveInt(limits.derivedPrReferenceMaxDigits)
    || !record(limits.derivedPrReferenceSource)
    || limits.derivedPrReferenceSource.outputAndFinalScan !== "full-available-terminal-output"
    || limits.derivedPrReferenceSource.title !== "full-user-instruction"
    || limits.titleIncludesContextualRefinementFlag !== true) invalidResponse(invalidMessage);
  return {
    state: expectedState,
    dispatchIntegration: raw.dispatchIntegration,
    workspace: raw.workspace,
    purpose: raw.purpose,
    provider: raw.provider,
    model: raw.model,
    endpoint: raw.endpoint,
    execution: raw.execution,
    automatic: raw.automatic,
    context: raw.context,
    disclosureVersion: raw.disclosureVersion,
    terminalMayContainPrivateContent: raw.terminalMayContainPrivateContent,
    contextLimits: {
      outputPrefixMaxScalars: limits.outputPrefixMaxScalars,
      titleInstructionPrefixMaxScalars: limits.titleInstructionPrefixMaxScalars,
      titleRecentOutputSuffixMaxScalars: limits.titleRecentOutputSuffixMaxScalars,
      derivedPrReferenceMaxCount: limits.derivedPrReferenceMaxCount,
      derivedPrReferenceMaxDigits: limits.derivedPrReferenceMaxDigits,
      derivedPrReferenceSource: {
        outputAndFinalScan: limits.derivedPrReferenceSource.outputAndFinalScan,
        title: limits.derivedPrReferenceSource.title,
      },
      titleIncludesContextualRefinementFlag: limits.titleIncludesContextualRefinementFlag,
    },
  };
}

function peonDisclosure(raw: unknown): PeonDisclosurePreview {
  return peonDisclosureFields(raw, "preview-only", "Invalid Peon disclosure response");
}

function peonDisclosureReview(raw: unknown): PeonDisclosureReview {
  const base = peonDisclosureFields(raw, "review-ready", "Invalid Peon disclosure review response");
  if (!record(raw) || !expectedRevision(raw.expectedRevision) || !bytes(raw.reviewToken, 32)) {
    invalidResponse("Invalid Peon disclosure review response");
  }
  return {
    ...base,
    expectedRevision: raw.expectedRevision && [...raw.expectedRevision],
    reviewToken: [...raw.reviewToken],
  };
}

function current(context: PrivacyContext): void {
  context.assertCurrent();
  if (context.signal.aborted) throw Error("Sidecar changed; refresh stored provider authority");
}
async function readJsonBody(response: Response, context: PrivacyContext, failurePrefix: string, invalidMessage: string): Promise<unknown> {
  try {
    current(context);
  } catch (err) {
    await response.body?.cancel().catch(() => {});
    throw err;
  }
  if (!response.ok) {
    await response.body?.cancel().catch(() => {});
    throw Error(`${failurePrefix} (${response.status})`);
  }
  if (!response.body) return invalidResponse(invalidMessage);
  const reader = response.body.getReader();
  const chunks: Uint8Array[] = [];
  let size = 0, complete = false;
  try {
    while (true) {
      current(context);
      const { done, value } = await reader.read();
      current(context);
      if (done) { complete = true; break; }
      if (value.byteLength > MAX_RESPONSE - size) throw Error(`${failurePrefix} response too large`);
      size += value.byteLength;
      chunks.push(value);
    }
    try { return JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(Buffer.concat(chunks, size))); }
    catch { return invalidResponse(invalidMessage); }
  } finally {
    if (!complete) await reader.cancel().catch(() => {});
    reader.releaseLock();
  }
}
type PreferenceRevocation = { action: "revokePeon"; expectedRevision: PrivacyRevision | null };

async function request(context: PrivacyContext, payload: PrivacyAuthorityMutation | PreferenceRevocation | undefined, fetcher: SidecarFetchImpl): Promise<PrivacyAuthorityView> {
  current(context);
  if (!Number.isInteger(context.port) || context.port < 1 || context.port > 65535 || !context.token) throw Error("Privacy authority unavailable");
  const response = await fetcher(sidecarUrl(context.port, "settings/privacy/authority"), {
    method: payload ? "POST" : "GET",
    headers: { "x-orkworks-open-plan-token": context.token, ...(payload ? { "Content-Type": "application/json" } : {}) },
    ...(payload ? { body: JSON.stringify(payload) } : {}),
    redirect: "error", cache: "no-store", signal: AbortSignal.any([context.signal, AbortSignal.timeout(15_000)]),
  });
  const result = view(await readJsonBody(response, context, "Privacy authority request failed", "Invalid privacy authority response"));
  current(context);
  if (payload && (result.state !== "stored" || result.revision === null)) return invalidResponse();
  return result;
}
async function requestPeonDisclosure(context: PrivacyContext, fetcher: SidecarFetchImpl): Promise<PeonDisclosurePreview> {
  current(context);
  if (!Number.isInteger(context.port) || context.port < 1 || context.port > 65535 || !context.token) throw Error("Peon disclosure unavailable");
  const response = await fetcher(sidecarUrl(context.port, "settings/privacy/peon-disclosure"), {
    method: "GET",
    headers: { "x-orkworks-open-plan-token": context.token },
    redirect: "error", cache: "no-store", signal: AbortSignal.any([context.signal, AbortSignal.timeout(15_000)]),
  });
  const result = peonDisclosure(await readJsonBody(response, context, "Peon disclosure request failed", "Invalid Peon disclosure response"));
  current(context);
  return result;
}
async function requestPeonDisclosureReview(context: PrivacyContext, fetcher: SidecarFetchImpl): Promise<PeonDisclosureReview> {
  current(context);
  if (!Number.isInteger(context.port) || context.port < 1 || context.port > 65535 || !context.token) throw Error("Peon disclosure review unavailable");
  const response = await fetcher(sidecarUrl(context.port, "settings/privacy/peon-disclosure/review"), {
    method: "POST",
    headers: { "x-orkworks-open-plan-token": context.token, "Content-Type": "application/json" },
    body: "{}",
    redirect: "error", cache: "no-store", signal: AbortSignal.any([context.signal, AbortSignal.timeout(15_000)]),
  });
  const result = peonDisclosureReview(await readJsonBody(response, context, "Peon disclosure review request failed", "Invalid Peon disclosure review response"));
  current(context);
  return result;
}

// Internal desktop preference transaction only, never accepted by renderer IPC.
export async function revokePeonBeforePreferenceChange(context: PrivacyContext, fetcher: SidecarFetchImpl = fetch): Promise<void> {
  const observed = await request(context, undefined, fetcher);
  if (observed.state !== "stored") throw Error("Peon authority requires recovery before changing provider preferences");
  const revoked = await request(context, { action: "revokePeon", expectedRevision: observed.revision }, fetcher);
  if (revoked.state !== "stored" || revoked.locallyDenied || revoked.grants.some(grant => grant.purpose === "peon")) {
    throw Error("Peon authority could not be durably revoked");
  }
}

export function installPrivacyAuthorityIpc(deps: PrivacyAuthorityIpcDependencies): void {
  const fetcher = deps.fetcher ?? fetch;
  deps.handle("get-privacy-authority", async () => deps.withReady(context => request(context, undefined, fetcher)));
  deps.handle("get-peon-disclosure", async () => deps.withReady(context => requestPeonDisclosure(context, fetcher)));
  deps.handle("prepare-peon-disclosure-review", async () =>
    deps.withReady(context => deps.enqueueSettingsWrite(async () => {
      deps.assertPeonSettingsRestored();
      return requestPeonDisclosureReview(context, fetcher);
    })));
  deps.handle("mutate-privacy-authority", async (_event, raw) => {
    const payload = mutation(raw);
    // Capture the ready generation before waiting on the settings queue.
    return deps.withReady(context => deps.enqueueSettingsWrite(async () => {
      if (payload.action === "approvePeon") deps.assertPeonSettingsRestored();
      return request(context, payload, fetcher);
    }));
  });
}
