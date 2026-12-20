import type { BrowserWindow, IpcMain, IpcMainInvokeEvent } from "electron";
import type { BackendLifecycleEvent } from "./backendLifecycleEvent.ts";
import type { WorkspaceRuntime } from "./workspaceRuntime.ts";

export const STAGED_SESSION_READ_PROTOCOL = 2 as const;
export const PAGED_SESSION_READ_GET_BINDING_CHANNEL = "paged-session-read:get-binding";
export const PAGED_SESSION_READ_FENCE_CHANNEL = "orkworks:paged-session-read-fence";

export type PagedSessionReadFenceReason =
  | "workspace-closing"
  | "workspace-switched"
  | "backend-unavailable"
  | "protocol-disabled";

export interface PagedSessionReadBindingSnapshot {
  fenceToken: string;
  generation: number;
  backendUrl: string;
  workspaceIdentity: string;
  sessionReadProtocol: typeof STAGED_SESSION_READ_PROTOCOL;
}

export type PagedSessionReadIpcEvent =
  | { kind: "ready"; binding: PagedSessionReadBindingSnapshot }
  | { kind: "fenced"; fenceToken: string | null; reason: PagedSessionReadFenceReason };

const FENCE_TOKEN_MAX_LEN = 256;
const WORKSPACE_IDENTITY_MAX_LEN = 4096;
const CONTROL_CHAR_PATTERN = /[\p{Cc}\p{Cf}]/u;
const LOOPBACK_HOSTS = new Set(["127.0.0.1", "localhost", "[::1]"]);
const FENCE_REASONS: ReadonlySet<string> = new Set<PagedSessionReadFenceReason>([
  "workspace-closing",
  "workspace-switched",
  "backend-unavailable",
  "protocol-disabled",
]);

function hasExactKeys(value: object, expected: readonly string[]): boolean {
  const keys = Reflect.ownKeys(value);
  return keys.length === expected.length && expected.every((key) => keys.includes(key));
}

function isBoundedText(value: unknown, maxLength: number): value is string {
  return typeof value === "string"
    && value.length > 0
    && value.length <= maxLength
    && !CONTROL_CHAR_PATTERN.test(value);
}

function isLoopbackHttpUrl(value: unknown): value is string {
  if (!isBoundedText(value, 2048)) return false;
  const parsed = URL.parse(value);
  if (!parsed || parsed.username || parsed.password) return false;
  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") return false;
  if (parsed.port === "0") return false;
  return LOOPBACK_HOSTS.has(parsed.hostname);
}

export function canonicalizePagedSessionReadBinding(data: unknown): PagedSessionReadBindingSnapshot | null {
  if (!data || typeof data !== "object" || Array.isArray(data)) return null;
  try {
    if (!hasExactKeys(data, [
      "fenceToken",
      "generation",
      "backendUrl",
      "workspaceIdentity",
      "sessionReadProtocol",
    ])) return null;

    const raw = data as Record<string, unknown>;
    if (!isBoundedText(raw.fenceToken, FENCE_TOKEN_MAX_LEN)) return null;
    if (typeof raw.generation !== "number" || !Number.isSafeInteger(raw.generation) || raw.generation < 1) return null;
    if (!isLoopbackHttpUrl(raw.backendUrl)) return null;
    if (!isBoundedText(raw.workspaceIdentity, WORKSPACE_IDENTITY_MAX_LEN)) return null;
    if (raw.sessionReadProtocol !== STAGED_SESSION_READ_PROTOCOL) return null;

    return {
      fenceToken: raw.fenceToken,
      generation: raw.generation,
      backendUrl: raw.backendUrl,
      workspaceIdentity: raw.workspaceIdentity,
      sessionReadProtocol: STAGED_SESSION_READ_PROTOCOL,
    };
  } catch {
    return null;
  }
}

export function canonicalizePagedSessionReadIpcEvent(data: unknown): PagedSessionReadIpcEvent | null {
  if (!data || typeof data !== "object" || Array.isArray(data)) return null;
  try {
    const raw = data as Record<string, unknown>;
    if (raw.kind === "ready") {
      if (!hasExactKeys(data, ["kind", "binding"])) return null;
      const binding = canonicalizePagedSessionReadBinding(raw.binding);
      return binding ? { kind: "ready", binding } : null;
    }
    if (raw.kind === "fenced") {
      if (!hasExactKeys(data, ["kind", "fenceToken", "reason"])) return null;
      const fenceToken = raw.fenceToken;
      if (fenceToken !== null && !isBoundedText(fenceToken, FENCE_TOKEN_MAX_LEN)) return null;
      if (typeof raw.reason !== "string" || !FENCE_REASONS.has(raw.reason)) return null;
      return { kind: "fenced", fenceToken, reason: raw.reason as PagedSessionReadFenceReason };
    }
  } catch {
    return null;
  }
  return null;
}

export function subscribePagedSessionReadFence(
  registerLive: (listener: (data: unknown) => void) => () => void,
  loadBinding: () => Promise<unknown>,
  callback: (event: PagedSessionReadIpcEvent) => void,
): () => void {
  let active = true;
  let receivedLiveEvent = false;
  const unregisterLive = registerLive((data) => {
    if (!active) return;
    const event = canonicalizePagedSessionReadIpcEvent(data);
    if (!event) return;
    receivedLiveEvent = true;
    callback(event);
  });

  void Promise.resolve()
    .then(loadBinding)
    .then((data) => {
      if (!active || receivedLiveEvent) return;
      const binding = canonicalizePagedSessionReadBinding(data);
      if (binding) callback({ kind: "ready", binding });
    })
    .catch(() => {
      // A live fence event can still arrive if initial binding lookup fails.
    });

  return () => {
    if (!active) return;
    active = false;
    unregisterLive();
  };
}

export interface PagedSessionReadIpcDeps {
  ipc: Pick<IpcMain, "handle">;
  runtime: Pick<WorkspaceRuntime, "getGeneration">;
  getWindow(): BrowserWindow | null;
  /** Gates staged protocol-2 capability advertisement until storage cutover activates. */
  isProtocolEnabled(): boolean;
  mintFenceToken?: (generation: number, sequence: number) => string;
}

export interface PagedSessionReadIpcOwner {
  onLifecycleChange(event: BackendLifecycleEvent): void;
  getCurrentBinding(): PagedSessionReadBindingSnapshot | null;
  assertFenceCurrent(fenceToken: string): boolean;
}

function defaultMintFenceToken(generation: number, sequence: number): string {
  return `${generation}:${sequence}:${globalThis.crypto.randomUUID()}`;
}

function fenceReasonForLifecycle(event: BackendLifecycleEvent): PagedSessionReadFenceReason {
  if (event.state === "closing" || event.state === "opening" || event.state === "picker") {
    return "workspace-closing";
  }
  return "backend-unavailable";
}

export function installPagedSessionReadIpc(deps: PagedSessionReadIpcDeps): PagedSessionReadIpcOwner {
  const mintFenceToken = deps.mintFenceToken ?? defaultMintFenceToken;
  let openingSequence = 0;
  let currentBinding: PagedSessionReadBindingSnapshot | null = null;

  function activeMainFrame() {
    const window = deps.getWindow();
    if (!window || window.isDestroyed() || window.webContents.isDestroyed()) return null;
    return window.webContents.mainFrame;
  }

  function sendToMainFrame(event: PagedSessionReadIpcEvent): void {
    const frame = activeMainFrame();
    if (frame) frame.send(PAGED_SESSION_READ_FENCE_CHANNEL, event);
  }

  function fenceCurrent(reason: PagedSessionReadFenceReason): void {
    if (!currentBinding) return;
    const retiredToken = currentBinding.fenceToken;
    currentBinding = null;
    sendToMainFrame({ kind: "fenced", fenceToken: retiredToken, reason });
  }

  deps.ipc.handle(PAGED_SESSION_READ_GET_BINDING_CHANNEL, (event: IpcMainInvokeEvent) => {
    const mainFrame = activeMainFrame();
    if (!mainFrame || event.senderFrame !== mainFrame) return null;
    if (!deps.isProtocolEnabled()) return null;
    return currentBinding ? { ...currentBinding } : null;
  });

  return {
    onLifecycleChange(event: BackendLifecycleEvent): void {
      if (!deps.isProtocolEnabled()) {
        fenceCurrent("protocol-disabled");
        return;
      }
      if (event.state !== "ready" || !event.workspace
        || !Number.isInteger(event.port) || event.port < 1 || event.port > 65_535) {
        fenceCurrent(fenceReasonForLifecycle(event));
        return;
      }
      const generation = deps.runtime.getGeneration();
      const candidate = canonicalizePagedSessionReadBinding({
        fenceToken: mintFenceToken(generation, ++openingSequence),
        generation,
        backendUrl: `http://127.0.0.1:${event.port}`,
        workspaceIdentity: event.workspace.workspaceIdentity,
        sessionReadProtocol: STAGED_SESSION_READ_PROTOCOL,
      });
      if (!candidate) {
        fenceCurrent("backend-unavailable");
        return;
      }
      if (currentBinding) {
        fenceCurrent("workspace-switched");
      }
      currentBinding = candidate;
      sendToMainFrame({ kind: "ready", binding: { ...candidate } });
    },

    getCurrentBinding(): PagedSessionReadBindingSnapshot | null {
      return currentBinding && deps.isProtocolEnabled() ? { ...currentBinding } : null;
    },

    assertFenceCurrent(fenceToken: string): boolean {
      return deps.isProtocolEnabled() && currentBinding !== null && currentBinding.fenceToken === fenceToken;
    },
  };
}
