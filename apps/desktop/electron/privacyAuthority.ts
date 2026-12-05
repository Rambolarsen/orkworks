/** Fixed desktop-main transport for stored provider authority, not grant issuance. */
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
  | { action: "revokeGrant"; expectedRevision: PrivacyRevision | null; grantRevision: PrivacyRevision }
  | { action: "revokeAll"; expectedRevision: PrivacyRevision | null }
  | { action: "recoverPending"; pendingId: string }
  | { action: "recoverCorrupt"; recoveryToken: number[] };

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

function invalidResponse(): never { throw Error("Invalid privacy authority response"); }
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

function current(context: PrivacyContext): void {
  context.assertCurrent();
  if (context.signal.aborted) throw Error("Sidecar changed; refresh stored provider authority");
}
async function readView(response: Response, context: PrivacyContext): Promise<PrivacyAuthorityView> {
  if (!response.ok) {
    await response.body?.cancel().catch(() => {});
    throw Error(`Privacy authority request failed (${response.status})`);
  }
  if (!response.body) return invalidResponse();
  const reader = response.body.getReader();
  const chunks: Uint8Array[] = [];
  let size = 0, complete = false;
  try {
    while (true) {
      current(context);
      const { done, value } = await reader.read();
      current(context);
      if (done) { complete = true; break; }
      if (value.byteLength > MAX_RESPONSE - size) throw Error("Privacy authority response too large");
      size += value.byteLength;
      chunks.push(value);
    }
    let parsed: unknown;
    try { parsed = JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(Buffer.concat(chunks, size))); }
    catch { return invalidResponse(); }
    return view(parsed);
  } finally {
    if (!complete) await reader.cancel().catch(() => {});
    reader.releaseLock();
  }
}
async function request(context: PrivacyContext, payload: PrivacyAuthorityMutation | undefined, fetcher: SidecarFetchImpl): Promise<PrivacyAuthorityView> {
  current(context);
  if (!Number.isInteger(context.port) || context.port < 1 || context.port > 65535 || !context.token) throw Error("Privacy authority unavailable");
  const response = await fetcher(sidecarUrl(context.port, "settings/privacy/authority"), {
    method: payload ? "POST" : "GET",
    headers: { "x-orkworks-open-plan-token": context.token, ...(payload ? { "Content-Type": "application/json" } : {}) },
    ...(payload ? { body: JSON.stringify(payload) } : {}),
    redirect: "error", cache: "no-store", signal: AbortSignal.any([context.signal, AbortSignal.timeout(15_000)]),
  });
  current(context);
  const result = await readView(response, context);
  current(context);
  if (payload && (result.state !== "stored" || result.revision === null)) return invalidResponse();
  return result;
}

export function installPrivacyAuthorityIpc(deps: PrivacyAuthorityIpcDependencies): void {
  const fetcher = deps.fetcher ?? fetch;
  deps.handle("get-privacy-authority", async () => deps.withReady(context => request(context, undefined, fetcher)));
  deps.handle("mutate-privacy-authority", async (_event, raw) => {
    const payload = mutation(raw);
    // Capture the ready generation before waiting on the settings queue.
    return deps.withReady(context => deps.enqueueSettingsWrite(() => request(context, payload, fetcher)));
  });
}
