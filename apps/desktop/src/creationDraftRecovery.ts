export interface CreationDraftScope {
  readonly workspaceIdentity: string;
  readonly generation: number;
}

export interface CreationDraftSnapshot {
  readonly prompt: string;
  readonly harnessId: string;
  readonly model: string;
  readonly reasoningEffort: string;
  readonly customModel: boolean;
}

export type CreationDraftOutcome = "not-submitted" | "unconfirmed" | "workspace-unavailable" | "accepted";
export type CreationReceiptOutcome = Exclude<CreationDraftOutcome, "not-submitted">;

interface RecoveryEntry {
  readonly id: number;
  readonly draft: CreationDraftSnapshot;
  readonly outcome: Exclude<CreationDraftOutcome, "accepted">;
  readonly bytes: number;
}

export interface CreationDraftRecoveryView {
  readonly entry: RecoveryEntry | null;
  readonly restored: { readonly id: number; readonly outcome: CreationDraftOutcome } | null;
}

export type StartReservation = { kind: "reserved"; id: number } | { kind: "stale" | "unavailable" | "proceed" | "acknowledgment-required" };

export interface CreationDraftRecoveryControls extends CreationDraftRecoveryView {
  begin(snapshot: CreationDraftSnapshot | null, withoutRecovery?: boolean, acknowledgment?: CreationDraftRecoveryView["restored"]): StartReservation;
  restore(id: number): CreationDraftSnapshot | null;
  discard(id: number): void;
}

const MAX_WORKSPACES = 8;
const MAX_SNAPSHOT_BYTES = 256 * 1024;
const MAX_TOTAL_BYTES = 1024 * 1024;
const emptyView: CreationDraftRecoveryView = { entry: null, restored: null };

/** Renderer-local presentation owner. A recovery record never admits a request. */
export function createCreationDraftRecovery(onChange: () => void = () => {}) {
  const entries = new Map<string, RecoveryEntry>();
  let current: CreationDraftScope | null = null;
  let visible: { id: number; restored: boolean; accepted: boolean } | null = null;
  let nextId = 0;
  let disposed = false;

  const isCurrent = (scope: CreationDraftScope) => !disposed && current !== null
    && current.workspaceIdentity === scope.workspaceIdentity && current.generation === scope.generation;

  function transition(scope: CreationDraftScope | null) {
    if (disposed) return;
    current = scope;
    visible = null;
    onChange();
  }

  function begin(
    scope: CreationDraftScope,
    snapshot: CreationDraftSnapshot | null,
    withoutRecovery = false,
    acknowledgment?: CreationDraftRecoveryView["restored"],
  ): StartReservation {
    if (!isCurrent(scope)) return { kind: "stale" };
    const restored = view(scope).restored;
    if ((restored?.outcome === "unconfirmed" || restored?.outcome === "accepted")
      && (acknowledgment?.id !== restored.id || acknowledgment.outcome !== restored.outcome)) {
      return { kind: "acknowledgment-required" };
    }
    if (withoutRecovery || snapshot === null) {
      if (snapshot === null) entries.delete(scope.workspaceIdentity);
      visible = null;
      onChange();
      return { kind: "proceed" };
    }
    const previous = entries.get(scope.workspaceIdentity);
    const bytes = new TextEncoder().encode(JSON.stringify(snapshot)).byteLength;
    const totalBytes = [...entries.values()].reduce((total, entry) => total + entry.bytes, 0) - (previous?.bytes ?? 0);
    if (!scope.workspaceIdentity || bytes > MAX_SNAPSHOT_BYTES || totalBytes + bytes > MAX_TOTAL_BYTES
      || (!previous && entries.size >= MAX_WORKSPACES)) return { kind: "unavailable" };
    const id = ++nextId;
    entries.set(scope.workspaceIdentity, { id, draft: { ...snapshot }, bytes, outcome: "not-submitted" });
    visible = { id, restored: false, accepted: false };
    onChange();
    return { kind: "reserved", id };
  }

  function observe(id: number, outcome: CreationReceiptOutcome) {
    const found = [...entries].find(([, entry]) => entry.id === id);
    if (!found) return;
    const [workspace, entry] = found;
    if (outcome === "unconfirmed" ? entry.outcome !== "not-submitted" : entry.outcome !== "unconfirmed") return;
    if (outcome === "accepted") {
      entries.delete(workspace);
      if (visible?.id === id) visible = visible.restored ? { ...visible, accepted: true } : null;
    } else {
      entries.set(workspace, { ...entry, outcome });
    }
    onChange();
  }

  function view(scope: CreationDraftScope): CreationDraftRecoveryView {
    if (!isCurrent(scope)) return emptyView;
    const entry = entries.get(scope.workspaceIdentity);
    const restored = visible?.restored
      ? { id: visible.id, outcome: visible.accepted ? "accepted" as const : entry?.outcome ?? "not-submitted" as const }
      : null;
    return { entry: entry && entry.id !== visible?.id ? entry : null, restored };
  }

  function restore(scope: CreationDraftScope, id: number): CreationDraftSnapshot | null {
    const entry = view(scope).entry;
    if (!entry || entry.id !== id) return null;
    visible = { id, restored: true, accepted: false };
    onChange();
    return { ...entry.draft };
  }

  function discard(scope: CreationDraftScope, id: number) {
    if (!isCurrent(scope) || entries.get(scope.workspaceIdentity)?.id !== id) return;
    entries.delete(scope.workspaceIdentity);
    if (visible?.id === id) visible = null;
    onChange();
  }

  function abandon(scope: CreationDraftScope) {
    if (!isCurrent(scope) || !visible) return;
    if (entries.get(scope.workspaceIdentity)?.id === visible.id) entries.delete(scope.workspaceIdentity);
    visible = null;
    onChange();
  }

  function dispose() {
    disposed = true;
    current = null;
    visible = null;
    entries.clear();
  }

  const ownsAttempt = (scope: CreationDraftScope, id: number) => isCurrent(scope)
    && visible?.id === id && !visible.restored && entries.get(scope.workspaceIdentity)?.id === id;

  return { isCurrent, ownsAttempt, transition, begin, observe, view, restore, discard, abandon, dispose };
}
