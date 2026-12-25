import { backendFetch } from "./backendAccess.ts";

/** What opening a switched workspace left for the user to see. */
export interface StorageOpening {
  legacyFiles:
    | { status: "pending" | "unavailable" }
    | { status: "checked"; changed: number; missing: number; examples: string[] };
  cleanup: { status: "pending" | "unavailable" } | { status: "finished"; pendingDeletions: number };
  keptWorktrees: { preservedWorktreePath: string; reason: string }[];
}

export interface StorageNotice {
  key: "legacy-files" | "deletions" | "worktrees";
  message: string;
  /** Paths the user can look at. */
  items: string[];
}

/** `null` for a workspace that keeps its sessions in JSON files. */
export async function getStorageOpening(baseUrl: string, signal?: AbortSignal): Promise<StorageOpening | null> {
  const response = await backendFetch(`${baseUrl}/workspace/storage`, { signal });
  if (!response.ok) throw new Error(`storage notices failed: ${response.status}`);
  const body = await response.json() as { opening?: StorageOpening };
  return body.opening ?? null;
}

export function isOpeningSettled(opening: StorageOpening | null): boolean {
  return !opening || (opening.legacyFiles.status !== "pending" && opening.cleanup.status !== "pending");
}

function counted(count: number, one: string, many: string): string {
  return `${count} ${count === 1 ? one : many}`;
}

function legacyFilesNotice(files: StorageOpening["legacyFiles"]): StorageNotice | null {
  if (files.status === "unavailable") {
    return {
      key: "legacy-files",
      message: "OrkWorks couldn't check the old session files for changes made after the switch to the database.",
      items: [],
    };
  }
  if (files.status !== "checked" || files.changed + files.missing === 0) return null;
  const parts = [
    ...(files.changed > 0 ? [`${counted(files.changed, "file", "files")} changed`] : []),
    ...(files.missing > 0 ? [`${counted(files.missing, "file is", "files are")} missing`] : []),
  ];
  return {
    key: "legacy-files",
    message: `Old session files differ from when this workspace switched to the database: ${parts.join(", ")}. OrkWorks doesn't use them, so those changes aren't shown.`,
    items: files.examples,
  };
}

function deletionsNotice(cleanup: StorageOpening["cleanup"]): StorageNotice | null {
  if (cleanup.status === "unavailable") {
    return { key: "deletions", message: "OrkWorks couldn't check for unfinished session deletions.", items: [] };
  }
  if (cleanup.status !== "finished" || cleanup.pendingDeletions === 0) return null;
  const deletions = counted(cleanup.pendingDeletions, "session deletion isn't", "session deletions aren't");
  return {
    key: "deletions",
    message: `${deletions} finished; some of their files are still on disk. OrkWorks tries again when this workspace is next opened.`,
    items: [],
  };
}

export function storageNotices(opening: StorageOpening | null): StorageNotice[] {
  if (!opening) return [];
  const kept = opening.keptWorktrees;
  const worktrees: StorageNotice | null = kept.length === 0 ? null : {
    key: "worktrees",
    message: `${counted(kept.length, "worktree of a deleted session was", "worktrees of deleted sessions were")} kept. OrkWorks won't remove ${kept.length === 1 ? "it" : "them"}.`,
    items: kept.map(worktree => `${worktree.preservedWorktreePath}: ${worktree.reason}`),
  };
  return [legacyFilesNotice(opening.legacyFiles), deletionsNotice(opening.cleanup), worktrees]
    .filter(notice => notice !== null);
}
