import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { FolderOpen, Pin, PinOff } from "lucide-react";
import { hasOpenedWorkspace, rememberWorkspaceOpened } from "../gettingStarted";
import { VOCAB } from "../labels";
import type { WorkspaceHistorySnapshot } from "../orkworksWindow";

export interface WorkspaceHistoryListProps {
  allowGettingStarted?: boolean;
  currentWorkspacePath: string | null;
  isSwitching: boolean;
  onOpenPath: (path: string) => void;
  onOpenOtherFolder: () => void;
  onError: (message: string) => void;
}

function workspaceLabel(path: string): string {
  return path.split(/[\\/]/).pop() || path;
}

export function WorkspaceHistoryList({
  allowGettingStarted = false,
  currentWorkspacePath,
  isSwitching,
  onOpenPath,
  onOpenOtherFolder,
  onError,
}: WorkspaceHistoryListProps) {
  const [firstUse, setFirstUse] = useState(false);
  const [snapshot, setSnapshot] = useState<WorkspaceHistorySnapshot | null>(null);
  const [readPhase, setReadPhase] = useState<"loading" | "retrying" | "failed" | "ready">("loading");
  const retryHistory = useRef<HTMLButtonElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const openOtherFolder = useRef<HTMLButtonElement>(null);
  const focusAfterChange = useRef<{ invoker: HTMLButtonElement; pinPath?: string } | null>(null);

  useEffect(() => {
    if (readPhase !== "loading" && readPhase !== "retrying") return;
    let cancelled = false;
    window.orkworks.getWorkspaceHistory()
      .then((next) => {
        if (cancelled) return;
        const invoker = retryHistory.current;
        if (invoker && document.activeElement === invoker) {
          focusAfterChange.current = { invoker };
        }
        // Existing profiles may predate the completion flag.
        if (currentWorkspacePath === null && !hasOpenedWorkspace()) {
          if (next.pinned.length || next.recent.length) rememberWorkspaceOpened();
          else setFirstUse(true);
        }
        setSnapshot(next);
        setReadPhase("ready");
      })
      .catch(() => {
        if (cancelled) return;
        setReadPhase("failed");
        onError("Couldn't load workspace history.");
      });
    return () => { cancelled = true; };
  }, [currentWorkspacePath, onError, readPhase]);

  const updateHistory = (
    operation: Promise<WorkspaceHistorySnapshot>,
    invoker: HTMLButtonElement,
    error: string,
    pinPath?: string,
  ) => {
    void operation.then(next => {
      focusAfterChange.current = document.activeElement === invoker ? { invoker, pinPath } : null;
      setSnapshot(next);
    }).catch(() => onError(error));
  };

  useLayoutEffect(() => {
    const pending = focusAfterChange.current;
    focusAfterChange.current = null;
    if (!pending || pending.invoker.isConnected || document.activeElement !== document.body) return;
    const pin = pending.pinPath === undefined
      ? null
      : list.current?.querySelector<HTMLButtonElement>(`[data-workspace-pin-path="${CSS.escape(pending.pinPath)}"]`);
    (pin ?? openOtherFolder.current)?.focus();
  }, [snapshot]);

  const pinned = snapshot?.pinned ?? [];
  const recent = snapshot?.recent ?? [];
  const diagnostic = snapshot?.diagnostic;
  const labelCounts = new Map<string, number>();
  for (const path of [...pinned, ...recent]) {
    const label = workspaceLabel(path);
    labelCounts.set(label, (labelCounts.get(label) ?? 0) + 1);
  }

  const renderRow = (path: string, pinned: boolean) => {
    const label = workspaceLabel(path);
    const isDuplicate = (labelCounts.get(label) ?? 0) > 1;
    const isCurrent = path === currentWorkspacePath;
    return (
      <li key={path} className="workspace-history-row">
        <button
          type="button"
          className="workspace-history-row-open"
          title={path}
          disabled={isCurrent || isSwitching}
          onClick={() => onOpenPath(path)}
        >
          {label}
          {isCurrent && (
            <span className="workspace-history-current-badge">{VOCAB.workspaceHistoryCurrent}</span>
          )}
          {isDuplicate && <span className="workspace-history-row-path">{path}</span>}
        </button>
        <button
          type="button"
          className="workspace-history-row-action"
          aria-label={pinned ? VOCAB.unpinWorkspace : VOCAB.pinWorkspace}
          title={pinned ? VOCAB.unpinWorkspace : VOCAB.pinWorkspace}
          data-workspace-pin-path={path}
          onClick={event => updateHistory(
            pinned ? window.orkworks.unpinWorkspacePath(path) : window.orkworks.pinWorkspacePath(path),
            event.currentTarget,
            pinned ? "Couldn't unpin workspace." : "Couldn't pin workspace.",
            path,
          )}
        >
          {pinned ? <PinOff size={14} aria-hidden="true" /> : <Pin size={14} aria-hidden="true" />}
        </button>
        <button
          type="button"
          className="workspace-history-row-action"
          aria-label={VOCAB.removeWorkspace}
          title={VOCAB.removeWorkspace}
          onClick={event => updateHistory(window.orkworks.forgetWorkspacePath(path), event.currentTarget, "Couldn't remove workspace from history.")}
        >
          ✕
        </button>
      </li>
    );
  };

  const isEmpty = snapshot !== null && pinned.length === 0 && recent.length === 0;
  const gettingStarted = allowGettingStarted && firstUse && isEmpty && !diagnostic;

  return (
    <div ref={list} className="workspace-history-list">
      {diagnostic && (
        <p role="alert" className="workspace-history-diagnostic">{diagnostic.message}</p>
      )}
      {pinned.length > 0 && (
        <>
          <p className="workspace-history-section-label">{VOCAB.workspaceHistoryPinnedSection}</p>
          <ul className="workspace-history-rows">{pinned.map((path) => renderRow(path, true))}</ul>
        </>
      )}
      {recent.length > 0 && (
        <>
          <p className="workspace-history-section-label">{VOCAB.workspaceHistoryRecentSection}</p>
          <ul className="workspace-history-rows">{recent.map((path) => renderRow(path, false))}</ul>
        </>
      )}
      {gettingStarted ? (
        <section className="getting-started" aria-labelledby="getting-started-title">
          <h1 id="getting-started-title">Getting Started</h1>
          <p>OrkWorks keeps your coding sessions together by project.</p>
          <ol>
            <li>Open your project folder as a <strong>workspace</strong>.</li>
            <li>In <strong>{VOCAB.newSession}</strong>, choose an installed coding tool.</li>
            <li>Describe your task and select <strong>Start session</strong>.</li>
          </ol>
        </section>
      ) : isEmpty && !diagnostic && (
        <p className="workspace-history-empty">{VOCAB.workspaceHistoryEmpty}</p>
      )}
      {(readPhase === "failed" || readPhase === "retrying") && (
        <button
          type="button"
          ref={retryHistory}
          className="workspace-history-retry ui-button ui-button--sm ui-button--secondary"
          aria-disabled={isSwitching || readPhase === "retrying"}
          onClick={() => {
            if (!isSwitching && readPhase === "failed") setReadPhase("retrying");
          }}
        >
          {readPhase === "retrying" ? VOCAB.workspaceHistoryRetrying : VOCAB.workspaceHistoryRetry}
        </button>
      )}
      <button
        type="button"
        ref={openOtherFolder}
        className="workspace-history-other-folder"
        disabled={isSwitching}
        onClick={onOpenOtherFolder}
      >
        {gettingStarted && <FolderOpen size={16} aria-hidden="true" />}
        {gettingStarted ? VOCAB.openWorkspace : VOCAB.workspaceHistoryOpenOtherFolder}
      </button>
    </div>
  );
}
