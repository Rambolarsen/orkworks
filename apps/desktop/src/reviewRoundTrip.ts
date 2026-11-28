import type { PlanDocumentKind, SessionInfo } from "./api.ts";
import type { GitChangeBases, GitChangesCapture, GitComparison } from "./gitChangesTypes.ts";

export const DIFF_ROW_BATCH_SIZE = 1000;

export interface RoundTripScope {
  workspaceGeneration: number;
  sessionId: string;
  worktree: string;
  branch: string;
}

export interface ReviewReadingAnchor {
  blockIndex: number;
  blockTag: string;
  blockText: string;
  offsetFraction: number;
}

export interface ReviewReadingPosition {
  kind: PlanDocumentKind | undefined;
  selectionId: string | undefined;
  contentDigest: string;
  anchor: ReviewReadingAnchor | null;
}

export interface DiffReadingAnchor {
  rowIndex: number;
  mode: "unified" | "split";
  rowText: string;
  offsetFraction: number;
  scrollLeft: number;
}

export interface ChangesReadingPosition {
  worktree: string;
  branch: string;
  comparison: GitComparison;
  baseRef: string | null;
  commitOid?: string | null;
  baselineOid: string | null;
  baseOid: string | null;
  headOid: string | null;
  filter: string;
  diffMode: "unified" | "split";
  selectedFile: {
    path: string;
    oldPath: string | null;
  } | null;
  patch: string | null;
  revealedRows: number;
  anchor: DiffReadingAnchor | null;
}

export interface RoundTripState {
  scope: RoundTripScope | null;
  review: ReviewReadingPosition | null;
  changes: ChangesReadingPosition | null;
  pendingResetNotice: string | null;
}

export function createRoundTripState(): RoundTripState {
  return {
    scope: null,
    review: null,
    changes: null,
    pendingResetNotice: null,
  };
}

export function clearRoundTrip(): RoundTripState {
  return createRoundTripState();
}

export function deriveRoundTripScope(
  workspaceGeneration: number,
  session: Pick<SessionInfo, "id" | "cwd" | "repoRoot" | "worktreeBinding" | "branch" | "planDocuments"> | null | undefined,
): RoundTripScope | null {
  if (!session) return null;
  return {
    workspaceGeneration,
    sessionId: session.id,
    worktree: session.worktreeBinding?.root ?? session.repoRoot ?? session.cwd ?? "",
    branch: session.planDocuments?.branch ?? session.branch ?? "",
  };
}

function describeLocationReset(previous: RoundTripScope, next: RoundTripScope): string | null {
  if (previous.worktree !== next.worktree) {
    return "Effective worktree changed. Saved reading positions were reset.";
  }
  if (previous.branch !== next.branch) {
    if (previous.branch && next.branch) {
      return `Branch changed from ${previous.branch} to ${next.branch}. Saved reading positions were reset.`;
    }
    return "Branch changed. Saved reading positions were reset.";
  }
  return null;
}

export function syncRoundTripScope(
  state: RoundTripState,
  nextScope: RoundTripScope | null,
): RoundTripState {
  if (!state.scope) return state;
  if (
    !nextScope
    || nextScope.workspaceGeneration !== state.scope.workspaceGeneration
    || nextScope.sessionId !== state.scope.sessionId
  ) {
    return clearRoundTrip();
  }
  const locationReason = describeLocationReset(state.scope, nextScope);
  if (!locationReason) return state;
  if (!state.review && !state.changes) {
    return {
      ...state,
      scope: nextScope,
    };
  }
  return {
    scope: nextScope,
    review: null,
    changes: null,
    pendingResetNotice: locationReason,
  };
}

export function invalidateRoundTripForScopeChange(
  state: RoundTripState,
  nextScope: RoundTripScope | null,
  reason: string | null = null,
): RoundTripState {
  if (!nextScope) return clearRoundTrip();
  if (
    state.scope
    && (state.scope.workspaceGeneration !== nextScope.workspaceGeneration
      || state.scope.sessionId !== nextScope.sessionId)
  ) {
    return clearRoundTrip();
  }
  return {
    scope: nextScope,
    review: null,
    changes: null,
    pendingResetNotice: reason,
  };
}

export function enterChangesFromReview(
  state: RoundTripState,
  currentScope: RoundTripScope | null,
  capturedReview: ReviewReadingPosition | null,
): {
  state: RoundTripState;
  restoreChanges: ChangesReadingPosition | null;
  resetNotice: string | null;
} {
  if (!currentScope) {
    return { state: clearRoundTrip(), restoreChanges: null, resetNotice: null };
  }
  const synced = syncRoundTripScope(state, currentScope);
  const resetNotice = synced.pendingResetNotice;
  const restoreChanges = resetNotice ? null : synced.changes;
  const nextState: RoundTripState = {
    scope: currentScope,
    review: resetNotice ? null : capturedReview ?? synced.review,
    changes: restoreChanges,
    pendingResetNotice: null,
  };
  return { state: nextState, restoreChanges, resetNotice };
}

export function enterReviewFromChanges(
  state: RoundTripState,
  currentScope: RoundTripScope | null,
  capturedChanges: ChangesReadingPosition | null,
): {
  state: RoundTripState;
  restoreReview: ReviewReadingPosition | null;
  resetNotice: string | null;
} {
  if (!currentScope) {
    return { state: clearRoundTrip(), restoreReview: null, resetNotice: null };
  }
  const synced = syncRoundTripScope(state, currentScope);
  const resetNotice = synced.pendingResetNotice;
  const restoreReview = resetNotice ? null : synced.review;
  const nextState: RoundTripState = {
    scope: currentScope,
    review: restoreReview,
    changes: resetNotice ? null : capturedChanges ?? synced.changes,
    pendingResetNotice: null,
  };
  return { state: nextState, restoreReview, resetNotice };
}

export function evaluateReviewReturn(
  saved: ReviewReadingPosition,
  actual: { kind?: PlanDocumentKind; selectionId?: string; artifactId: string },
): { action: "restore" | "reset-replaced"; reason: string | null } {
  if (
    actual.kind === saved.kind
    && actual.selectionId === saved.selectionId
    && actual.artifactId === saved.contentDigest
  ) {
    return { action: "restore", reason: null };
  }
  return {
    action: "reset-replaced",
    reason: "Document changed since your last visit. Showing the current document from the start.",
  };
}

export function evaluateChangesBaseReturn(
  saved: ChangesReadingPosition,
  bases: GitChangeBases,
): { action: "capture" | "reset-missing-base"; baseRef: string; reason: string | null } {
  if (saved.comparison !== "branch") {
    return { action: "capture", baseRef: "", reason: null };
  }
  if (bases.unavailableReason || !saved.baseRef || !bases.refs.includes(saved.baseRef)) {
    return {
      action: "reset-missing-base",
      baseRef: "",
      reason: bases.unavailableReason
        ?? "Saved base branch is no longer available. Choose a new base branch.",
    };
  }
  return { action: "capture", baseRef: saved.baseRef, reason: null };
}

export function evaluateChangesCaptureReturn(
  saved: ChangesReadingPosition,
  capture: GitChangesCapture,
): {
  action: "load-patch" | "reset-scope" | "reset-missing-file" | "reset-file-changed";
  selectedPath: string | null;
  endpointsMatch: boolean;
  reason: string | null;
} {
  if (capture.worktree !== saved.worktree) {
    return {
      action: "reset-scope",
      selectedPath: null,
      endpointsMatch: false,
      reason: "Effective worktree changed. Saved reading positions were reset.",
    };
  }
  if (capture.branch !== saved.branch) {
    const reason = saved.branch && capture.branch
      ? `Branch changed from ${saved.branch} to ${capture.branch}. Saved reading positions were reset.`
      : "Branch changed. Saved reading positions were reset.";
    return {
      action: "reset-scope",
      selectedPath: null,
      endpointsMatch: false,
      reason,
    };
  }
  const endpointsMatch =
    capture.baselineOid === saved.baselineOid
    && capture.baseOid === saved.baseOid
    && capture.headOid === saved.headOid
    && (capture.commitOid ?? null) === (saved.commitOid ?? null);

  if (!saved.selectedFile) {
    return {
      action: "load-patch",
      selectedPath: capture.files[0]?.path ?? null,
      endpointsMatch,
      reason: null,
    };
  }

  const exactMatch = capture.files.find(
    (file) => file.path === saved.selectedFile?.path && file.oldPath === saved.selectedFile?.oldPath,
  );
  if (exactMatch) {
    return {
      action: "load-patch",
      selectedPath: exactMatch.path,
      endpointsMatch,
      reason: null,
    };
  }

  const samePath = capture.files.find((file) => file.path === saved.selectedFile?.path);
  if (samePath) {
    return {
      action: "reset-file-changed",
      selectedPath: samePath.path,
      endpointsMatch: false,
      reason: "File identity changed since your last visit. Showing the diff from its first hunk.",
    };
  }

  return {
    action: "reset-missing-file",
    selectedPath: null,
    endpointsMatch,
    reason: `Previously selected file (${saved.selectedFile.path}) is no longer in this comparison. Returned to the file list.`,
  };
}

export function requiredRevealedRows(rowIndex: number, currentRevealed = DIFF_ROW_BATCH_SIZE): number {
  const needed = Math.max(1, Math.ceil((Math.max(0, rowIndex) + 1) / DIFF_ROW_BATCH_SIZE)) * DIFF_ROW_BATCH_SIZE;
  return Math.max(DIFF_ROW_BATCH_SIZE, currentRevealed, needed);
}

export function evaluateChangesPatchReturn(
  saved: ChangesReadingPosition,
  endpointsMatch: boolean,
  patch: string,
): { action: "restore" | "reset-patch-changed"; revealedRows: number; reason: string | null } {
  if (endpointsMatch && saved.patch !== null && patch === saved.patch) {
    return {
      action: "restore",
      revealedRows: requiredRevealedRows(saved.anchor?.rowIndex ?? 0, saved.revealedRows),
      reason: null,
    };
  }
  return {
    action: "reset-patch-changed",
    revealedRows: DIFF_ROW_BATCH_SIZE,
    reason: endpointsMatch
      ? "Patch changed since your last visit. Showing the file from its first hunk."
      : "Comparison changed since your last visit. Showing the file from its first hunk.",
  };
}

function clampFraction(value: number): number {
  if (!Number.isFinite(value) || value <= 0) return 0;
  return Math.min(0.99, value);
}

function normalizeAnchorText(text: string | null | undefined): string {
  return (text ?? "").replace(/\s+/g, " ").trim().slice(0, 120);
}

const MARKDOWN_BLOCK_SELECTOR = "h1, h2, h3, h4, h5, h6, p, li, pre, blockquote, tr, hr";

function markdownAnchorBlocks(scroller: HTMLElement): HTMLElement[] {
  const matched = Array.from(scroller.querySelectorAll<HTMLElement>(MARKDOWN_BLOCK_SELECTOR));
  if (matched.length > 0) return matched;
  return Array.from(scroller.children).filter((node): node is HTMLElement => node instanceof HTMLElement);
}

export function captureMarkdownAnchor(scroller: HTMLElement): ReviewReadingAnchor | null {
  const blocks = markdownAnchorBlocks(scroller);
  if (blocks.length === 0) return null;
  if (scroller.scrollTop <= 1) {
    const first = blocks[0];
    return {
      blockIndex: 0,
      blockTag: first.tagName,
      blockText: normalizeAnchorText(first.textContent),
      offsetFraction: 0,
    };
  }
  const scrollerRect = scroller.getBoundingClientRect();
  let chosenIndex = blocks.length - 1;
  for (let i = 0; i < blocks.length; i += 1) {
    const rect = blocks[i].getBoundingClientRect();
    if (rect.bottom > scrollerRect.top + 1) {
      chosenIndex = i;
      break;
    }
  }
  const block = blocks[chosenIndex];
  const rect = block.getBoundingClientRect();
  const offsetFraction = clampFraction((scrollerRect.top - rect.top) / Math.max(rect.height, 1));
  return {
    blockIndex: chosenIndex,
    blockTag: block.tagName,
    blockText: normalizeAnchorText(block.textContent),
    offsetFraction,
  };
}

export function restoreMarkdownAnchor(scroller: HTMLElement, anchor: ReviewReadingAnchor | null): boolean {
  if (!anchor || (anchor.blockIndex === 0 && anchor.offsetFraction === 0)) {
    scroller.scrollTop = 0;
    return true;
  }
  const blocks = markdownAnchorBlocks(scroller);
  let target = blocks[anchor.blockIndex];
  if (
    !target
    || (anchor.blockText && normalizeAnchorText(target.textContent) !== anchor.blockText)
  ) {
    target = blocks.find(
      (candidate) =>
        candidate.tagName === anchor.blockTag
        && normalizeAnchorText(candidate.textContent) === anchor.blockText,
    ) ?? target;
  }
  if (!target) {
    scroller.scrollTop = 0;
    return false;
  }
  const scrollerRect = scroller.getBoundingClientRect();
  const targetRect = target.getBoundingClientRect();
  const relativeTop = targetRect.top - scrollerRect.top + scroller.scrollTop;
  scroller.scrollTop = Math.max(0, Math.round(relativeTop + anchor.offsetFraction * targetRect.height));
  return true;
}

export function captureDiffAnchor(
  scroller: HTMLElement,
  mode: "unified" | "split",
): DiffReadingAnchor | null {
  const rows = Array.from(scroller.querySelectorAll<HTMLElement>("[data-diff-row]"));
  if (rows.length === 0) return null;
  if (scroller.scrollTop <= 1) {
    const first = rows[0];
    return {
      rowIndex: Number(first.dataset.diffRow ?? 0),
      mode,
      rowText: normalizeAnchorText(first.textContent),
      offsetFraction: 0,
      scrollLeft: scroller.scrollLeft,
    };
  }
  const scrollerRect = scroller.getBoundingClientRect();
  let chosen = rows[rows.length - 1];
  for (const row of rows) {
    const rect = row.getBoundingClientRect();
    if (rect.bottom > scrollerRect.top + 1) {
      chosen = row;
      break;
    }
  }
  const rect = chosen.getBoundingClientRect();
  const offsetFraction = clampFraction((scrollerRect.top - rect.top) / Math.max(rect.height, 1));
  return {
    rowIndex: Number(chosen.dataset.diffRow ?? 0),
    mode,
    rowText: normalizeAnchorText(chosen.textContent),
    offsetFraction,
    scrollLeft: scroller.scrollLeft,
  };
}

export function restoreDiffAnchor(scroller: HTMLElement, anchor: DiffReadingAnchor | null): boolean {
  if (!anchor) {
    scroller.scrollTop = 0;
    scroller.scrollLeft = 0;
    return true;
  }
  const target = scroller.querySelector<HTMLElement>(`[data-diff-row="${anchor.rowIndex}"]`);
  if (!target) {
    scroller.scrollTop = 0;
    scroller.scrollLeft = 0;
    return false;
  }
  const scrollerRect = scroller.getBoundingClientRect();
  const targetRect = target.getBoundingClientRect();
  const relativeTop = targetRect.top - scrollerRect.top + scroller.scrollTop;
  scroller.scrollTop = Math.max(0, Math.round(relativeTop + anchor.offsetFraction * targetRect.height));
  scroller.scrollLeft = Math.max(0, anchor.scrollLeft);
  return true;
}
