import { WEBGL_BROWSE_DELAY_MS } from "../terminalWebgl";
import { invalidatePrompt, promptTerminal, subscribePromptReadiness } from "../terminalStore";
import NextPrompt from "./NextPrompt";
import type { PromptSuggestion } from "../nextPrompt";
import { useSyncExternalStore, useEffect, useRef, useCallback, useState } from "react";
import "@xterm/xterm/css/xterm.css";
import { disposeTerminal, ensureTerminal, getReusableTerminal, getTerminal, hideTerminal, showTerminal, syncTerminalSurface } from "../terminalStore";
import { computeTerminalInteractivity } from "../terminalPresentation";
import { attachTerminalAfterBackendReady } from "../terminalAttach";
import { createTerminalPlanLinkProvider } from "../terminalLinks";
import { copyTerminalSelection, pasteIntoTerminal } from "../terminalClipboard";
import {
  canDeliverLivePaste,
  classifyTerminalDrop,
  classifyTerminalPaste,
  encodeLiveImages,
  endLiveImageAttach,
  formatTerminalPaths,
  tryBeginLiveImageAttach,
} from "../terminalDropAndPaste";
import EmptyState from "./EmptyState";
import TerminalContextMenu, { type TerminalMenuAnchor } from "./TerminalContextMenu";

interface CenterPanelProps {
  backendStatus: string;
  sessionId: string | null;
  workspaceIdentity?: string | null;
  recordWarmSwitch?: (id: string | null) => boolean;
  starting: boolean;
  codingTool?: string;
  promptEnabled?: boolean;
  promptIdleStamp?: string;
  suggestion?: PromptSuggestion | null;
  onBackendUnavailable: () => void;
  onRetryBackend: () => void;
  onSelectPlan?: (sessionId: string, path: string) => Promise<void>;
}

function CenterPanel({ codingTool, promptEnabled, promptIdleStamp, suggestion, backendStatus, sessionId, workspaceIdentity = null, recordWarmSwitch, starting, onBackendUnavailable, onRetryBackend, onSelectPlan }: CenterPanelProps) {
  const readyTerminal = useSyncExternalStore(
    subscribePromptReadiness,
    () => promptTerminal(sessionId, suggestion?.observedAt, suggestion?.outputCursor),
  );
  const containerRef = useRef<HTMLDivElement>(null);
  const activeIdRef = useRef<string | null>(null);
  const fitOnFocus = useRef<ReturnType<typeof getTerminal>>(undefined);
  const recordWarmSwitchRef = useRef(recordWarmSwitch);
  recordWarmSwitchRef.current = recordWarmSwitch;
  const startingRef = useRef(starting);
  startingRef.current = starting;
  const workspaceIdentityRef = useRef<string | null>(workspaceIdentity);
  workspaceIdentityRef.current = workspaceIdentity;
  const onSelectPlanRef = useRef(onSelectPlan);
  onSelectPlanRef.current = onSelectPlan;
  const mountedRef = useRef(true);
  const noticeTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const [contextMenu, setContextMenu] = useState<TerminalMenuAnchor | null>(null);
  const [fileDragDepth, setFileDragDepth] = useState(0);
  const [attachmentNotice, setAttachmentNotice] = useState<string | null>(null);

  const clearAttachmentNotice = useCallback(() => {
    if (noticeTimerRef.current !== null) {
      clearTimeout(noticeTimerRef.current);
      noticeTimerRef.current = null;
    }
    if (mountedRef.current) setAttachmentNotice(null);
  }, []);

  const showAttachmentNotice = useCallback((message: string) => {
    if (!mountedRef.current) return;
    if (noticeTimerRef.current !== null) {
      clearTimeout(noticeTimerRef.current);
    }
    setAttachmentNotice(message);
    noticeTimerRef.current = setTimeout(() => {
      noticeTimerRef.current = null;
      if (mountedRef.current) setAttachmentNotice(null);
    }, 6000);
  }, []);

  useEffect(() => {
    setContextMenu(null);
    setFileDragDepth(0);
    clearAttachmentNotice();
  }, [sessionId, backendStatus, workspaceIdentity, clearAttachmentNotice]);

  useEffect(() => {
    mountedRef.current = true;
    const resetDrag = () => setFileDragDepth(0);
    window.addEventListener("blur", resetDrag);
    return () => {
      mountedRef.current = false;
      window.removeEventListener("blur", resetDrag);
      if (noticeTimerRef.current !== null) {
        clearTimeout(noticeTimerRef.current);
        noticeTimerRef.current = null;
      }
    };
  }, []);

  const getInteractiveHandle = useCallback(() => {
    const active = activeIdRef.current;
    if (!active || startingRef.current) return undefined;
    const handle = getTerminal(active);
    if (!handle || handle.disposed || handle.ended || handle.unavailable || handle.terminal.options.disableStdin) {
      return undefined;
    }
    return handle;
  }, []);

  const pasteFormattedPaths = useCallback((paths: readonly string[]) => {
    const handle = getInteractiveHandle();
    if (!handle) return;
    try {
      const formatted = formatTerminalPaths(paths, window.orkworks?.platform ?? "linux");
      clearAttachmentNotice();
      handle.terminal.focus();
      handle.terminal.paste(formatted);
    } catch (error) {
      showAttachmentNotice(error instanceof Error ? error.message : "Could not insert file path.");
    }
  }, [clearAttachmentNotice, getInteractiveHandle, showAttachmentNotice]);

  const attachLiveImageFiles = useCallback(async (files: readonly File[]) => {
    const initialHandle = getInteractiveHandle();
    const capturedSessionId = activeIdRef.current;
    const capturedWorkspaceIdentity = workspaceIdentityRef.current;
    if (!initialHandle || !capturedSessionId) return;
    if (!capturedWorkspaceIdentity) {
      showAttachmentNotice("Open a workspace before pasting images.");
      return;
    }
    if (typeof window.orkworks?.attachLiveSessionImages !== "function") {
      showAttachmentNotice("Live terminal image attachments are unavailable.");
      return;
    }
    if (!tryBeginLiveImageAttach(capturedSessionId)) {
      showAttachmentNotice("Still saving the previous image. Paste again when it finishes.");
      return;
    }
    try {
      clearAttachmentNotice();
      const encoded = await encodeLiveImages(files);
      const backendUrl = await window.orkworks.getBackendUrl();
      const result = await window.orkworks.attachLiveSessionImages(backendUrl, {
        workspacePath: capturedWorkspaceIdentity,
        sessionId: capturedSessionId,
        images: encoded,
      });
      // Post-await fence: never paste into an unmounted, hidden, switched, or ended terminal.
      const current = getTerminal(capturedSessionId);
      const allowed = current !== undefined && canDeliverLivePaste({
        mounted: mountedRef.current,
        activeSessionId: activeIdRef.current,
        capturedSessionId,
        activeWorkspaceIdentity: workspaceIdentityRef.current,
        capturedWorkspaceIdentity,
        starting: startingRef.current,
        sameHandle: current === initialHandle,
        disposed: current.disposed,
        ended: current.ended,
        unavailable: current.unavailable,
        disableStdin: Boolean(current.terminal.options.disableStdin),
        wrapperConnected: current.wrapper.isConnected,
        wrapperVisible: current.wrapper.style.display !== "none" && current.wrapper.style.visibility !== "hidden",
      });
      if (!allowed) {
        return;
      }
      const formatted = formatTerminalPaths(result.paths, window.orkworks?.platform ?? "linux");
      current.terminal.focus();
      current.terminal.paste(formatted);
    } catch (error) {
      if (
        mountedRef.current
        && activeIdRef.current === capturedSessionId
        && workspaceIdentityRef.current === capturedWorkspaceIdentity
      ) {
        showAttachmentNotice(error instanceof Error ? error.message : "Could not attach image.");
      }
    } finally {
      endLiveImageAttach(capturedSessionId);
    }
  }, [clearAttachmentNotice, getInteractiveHandle, showAttachmentNotice]);

  const dismissContextMenu = useCallback(() => {
    setContextMenu(null);
    const active = activeIdRef.current;
    if (active) getTerminal(active)?.terminal.focus();
  }, []);

  // Deliberately has no `starting` dependency: the attach effect below re-runs
  // whenever this callback's identity changes, and it unconditionally refocuses
  // the terminal — depending on `starting` here would steal focus from wherever
  // the user is typing every time a background session finishes starting.
  const attachTerminal = useCallback((id: string) => {
    const container = containerRef.current;
    const handle = getTerminal(id);
    if (!container || !handle) return;

    const previousId = activeIdRef.current;
    if (previousId && previousId !== id) {
      const previous = getTerminal(previousId);
      if (previous) hideTerminal(previous);
    }
    if (handle.wrapper.parentElement !== container) {
      container.appendChild(handle.wrapper);
    }
    // Warm live terminals retain their grid while hidden. During list browsing,
    // let the existing host ResizeObserver refit after layout instead of
    // forcing a synchronous measurement for every intermediate selection.
    const warm = !!handle.terminal.element && !handle.ended && !handle.unavailable;
    const deferFit = warm && document.activeElement?.id === "sessions-list";
    fitOnFocus.current = deferFit ? handle : undefined;
    // Rapid switches outside the list still need an immediate fit for typing.
    const rapidSwitch = recordWarmSwitchRef.current?.(warm ? id : null);
    showTerminal(handle, deferFit || rapidSwitch ? WEBGL_BROWSE_DELAY_MS : undefined);
    syncTerminalSurface(handle);

    handle.resizeObserver.observe(handle.terminalHost);
    activeIdRef.current = id;

    const { disableStdin, cursorBlink } = computeTerminalInteractivity({
      starting: startingRef.current,
      ended: handle.ended || handle.unavailable,
    });
    handle.terminal.options.disableStdin = disableStdin;
    handle.terminal.options.cursorBlink = cursorBlink;

    if (!deferFit) {
      try {
        handle.fitAddon.fit();
      } catch {
        /* xterm not yet measured */
      }
    }
    const focused = document.activeElement;
    // Shell navigation focuses this safe heading before the passive DOM attachment.
    const requestedTerminalFocus = focused instanceof HTMLElement && focused.matches("[data-shell-terminal-focus]");
    const mayFocus = !focused || focused === document.body || container.contains(focused) || requestedTerminalFocus;
    if (!handle.ended && !handle.unavailable && mayFocus) {
      handle.terminal.focus();
    }
  }, []);

  useEffect(() => {
    if (backendStatus !== "connected" || !sessionId) return;
    const handle = getTerminal(sessionId);
    if (!handle || handle.ended || handle.unavailable) return;
    const { disableStdin, cursorBlink } = computeTerminalInteractivity({ starting, ended: false });
    handle.terminal.options.disableStdin = disableStdin;
    handle.terminal.options.cursorBlink = cursorBlink;
  }, [starting, sessionId, backendStatus]);

  useEffect(() => {
    const previousId = activeIdRef.current;
    if (previousId && backendStatus !== "connected") {
      disposeTerminal(previousId);
      activeIdRef.current = null;
    }
    if (backendStatus !== "connected" || !sessionId) return;
    let cancelled = false;
    let attachedHandle: ReturnType<typeof getTerminal>;
    let planLinks: { dispose(): void } | undefined;
    const attach = () => {
      const handle = getTerminal(sessionId);
      if (!handle) return;
      attachedHandle = handle;
      planLinks = handle.terminal.registerLinkProvider(createTerminalPlanLinkProvider(handle.terminal,
        path => onSelectPlanRef.current?.(sessionId, path) ?? Promise.resolve()));
      attachTerminal(sessionId);
    };

    if (getReusableTerminal(sessionId)) {
      attach();
    } else {
      void attachTerminalAfterBackendReady(
        () => window.orkworks.getBackendUrl(),
        () => cancelled,
        (baseUrl) => {
          ensureTerminal(sessionId, baseUrl);
          attach();
        },
        onBackendUnavailable,
      );
    }

    return () => {
      cancelled = true;
      planLinks?.dispose();
      if (attachedHandle) {
        if (fitOnFocus.current === attachedHandle) fitOnFocus.current = undefined;
        hideTerminal(attachedHandle);
        if (activeIdRef.current === attachedHandle.id) {
          activeIdRef.current = null;
        }
      }
    };
  }, [backendStatus, sessionId, attachTerminal, onBackendUnavailable]);

  useEffect(() => {
    let fitRaf: number | null = null;

    const handleWindowResize = () => {
      const active = activeIdRef.current;
      if (!active) return;
      const handle = getTerminal(active);
      if (!handle) return;
      if (fitRaf !== null) cancelAnimationFrame(fitRaf);
      fitRaf = requestAnimationFrame(() => {
        fitRaf = null;
        // A recorded replay can arrive while this fit is queued.
        if (handle.recordedReplayGrid || handle.disposed || !handle.terminalHost.isConnected || handle.terminalHost.clientWidth === 0 || handle.terminalHost.clientHeight === 0) return;
        try {
          handle.fitAddon.fit();
        } catch {
          console.warn("[CenterPanel] fit() failed");
        }
      });
    };

    window.addEventListener("resize", handleWindowResize);
    const observer = new ResizeObserver(handleWindowResize);
    if (containerRef.current) observer.observe(containerRef.current);

    return () => {
      if (fitRaf !== null) cancelAnimationFrame(fitRaf);
      window.removeEventListener("resize", handleWindowResize);
      observer.disconnect();
    };
  }, []);

  useEffect(() => {
    if (!sessionId || !promptIdleStamp || backendStatus !== "connected") return;
    const gate = getTerminal(sessionId)?.promptReadiness;
    gate?.countPrompt(promptIdleStamp, "idle");
    if (suggestion) gate?.countPrompt(promptIdleStamp, "received");
  }, [sessionId, promptIdleStamp, backendStatus, suggestion]);

  if (backendStatus === "picker") {
    return <EmptyState message="Open a workspace to get started." />;
  }

  if (backendStatus !== "connected") {
    const unavailable = backendStatus === "unreachable" || backendStatus === "exhausted";
    return <EmptyState
      message={unavailable ? "OrkWorks is unavailable." : "Connecting to OrkWorks…"}
      action={unavailable ? { label: "Retry", onClick: onRetryBackend } : undefined}
    />;
  }

  const terminalHandle = sessionId ? getTerminal(sessionId) : undefined;
  const ended = terminalHandle ? terminalHandle.ended || terminalHandle.unavailable : false;
  const interactive = Boolean(terminalHandle && !terminalHandle.disposed && !ended && !starting && !terminalHandle.terminal.options.disableStdin);
  const resolveFilePath = (file: File) => (
    typeof window.orkworks?.getPathForFile === "function" ? window.orkworks.getPathForFile(file) : ""
  );

  return (
    <div
      className="terminal-shell"
      data-prompt-row={promptEnabled && workspaceIdentity ? "true" : undefined}
      data-terminal-drop-active={fileDragDepth > 0 && interactive ? "true" : undefined}
      onDragEnter={(event) => {
        if (event.dataTransfer.types.includes("Files")) {
          setFileDragDepth((depth) => depth + 1);
        }
      }}
      onDragLeave={(event) => {
        if (!event.dataTransfer.types.includes("Files")) return;
        const related = event.relatedTarget as Node | null;
        if (!related || !event.currentTarget.contains(related)) {
          setFileDragDepth(0);
        } else {
          setFileDragDepth((depth) => Math.max(0, depth - 1));
        }
      }}
      onDragEnd={() => setFileDragDepth(0)}
      onDragOver={(event) => {
        if (event.dataTransfer.types.includes("Files")) {
          event.preventDefault();
          event.dataTransfer.dropEffect = getInteractiveHandle() ? "copy" : "none";
        }
      }}
      onDrop={(event) => {
        invalidatePrompt(sessionId);
        if (!event.dataTransfer.types.includes("Files")) return;
        event.preventDefault();
        setFileDragDepth(0);
        if (!getInteractiveHandle()) return;
        const dropped = classifyTerminalDrop(Array.from(event.dataTransfer.files), resolveFilePath);
        if (dropped.kind === "local-paths") {
          pasteFormattedPaths(dropped.paths);
        } else if (dropped.kind === "image-files") {
          void attachLiveImageFiles(dropped.files);
        } else {
          showAttachmentNotice(dropped.message);
        }
      }}
      onClick={() => {
        if (contextMenu) return;
        const active = activeIdRef.current;
        if (active) getTerminal(active)?.terminal.focus();
      }}
    >
      {/* Place controls before xterm in tab order. The terminal owns Tab once focused. */}
      {suggestion && sessionId && workspaceIdentity && backendStatus === "connected"
        && readyTerminal && !starting && !attachmentNotice && !contextMenu && (
          <NextPrompt
            key={JSON.stringify([workspaceIdentity, sessionId, suggestion.turn, suggestion.revision])}
            workspace={workspaceIdentity}
            handle={readyTerminal}
            codingTool={codingTool}
            suggestion={suggestion}
          />
        )}
      <div
        ref={containerRef}
        className={`terminal-container${ended ? " terminal-container--ended" : ""}`}
        onFocusCapture={(event) => {
          const handle = fitOnFocus.current;
          if (!handle || !handle.terminalHost.contains(event.target)) return;
          fitOnFocus.current = undefined;
          // A fast Enter or click may precede the queued observer fit. Settle
          // the grid once on terminal entry before the first keystroke.
          if (handle.disposed || handle.ended || handle.unavailable || handle.recordedReplayGrid
            || !handle.terminalHost.isConnected) return;
          try {
            handle.fitAddon.fit();
          } catch {
            /* xterm not yet measured; observer still refits after layout */
          }
        }}
        onBeforeInput={() => invalidatePrompt(sessionId)}
        onCompositionStartCapture={() => invalidatePrompt(sessionId)}
        onPasteCapture={(event) => {
          invalidatePrompt(sessionId);
          const classified = classifyTerminalPaste(event.clipboardData, resolveFilePath);
          if (classified.kind === "passthrough") return;
          event.preventDefault();
          event.stopPropagation();
          event.nativeEvent.stopPropagation();
          if (!getInteractiveHandle()) return;
          if (classified.kind === "local-paths") {
            pasteFormattedPaths(classified.paths);
          } else {
            void attachLiveImageFiles(classified.files);
          }
        }}
        onContextMenuCapture={(event) => {
          const active = activeIdRef.current;
          const handle = active ? getTerminal(active) : undefined;
          if (!handle || handle.disposed) return;
          event.preventDefault();
          event.stopPropagation();
          event.nativeEvent.stopPropagation();
          setContextMenu({
            x: event.clientX,
            y: event.clientY,
            hasSelection: handle.terminal.hasSelection(),
            canPaste: !handle.ended && !handle.unavailable && !handle.terminal.options.disableStdin,
          });
        }}
      />
      {contextMenu && (
        <TerminalContextMenu
          anchor={contextMenu}
          onDismiss={dismissContextMenu}
          onCopy={() => {
            const active = activeIdRef.current;
            const handle = active ? getTerminal(active) : undefined;
            if (handle && !handle.disposed) copyTerminalSelection(handle.terminal);
            dismissContextMenu();
          }}
          onPaste={() => {
            const active = activeIdRef.current;
            const handle = active ? getTerminal(active) : undefined;
            dismissContextMenu();
            if (!handle || handle.disposed) return;
            const nativePaste =
              typeof window.orkworks?.pasteIntoTerminal === "function"
                ? () => window.orkworks.pasteIntoTerminal!()
                : undefined;
            void pasteIntoTerminal(handle.terminal, {
              canPaste: () =>
                !handle.disposed &&
                !handle.ended &&
                !handle.unavailable &&
                !handle.terminal.options.disableStdin,
              triggerNativePaste: nativePaste,
            });
          }}
          onSelectAll={() => {
            const active = activeIdRef.current;
            const handle = active ? getTerminal(active) : undefined;
            if (handle && !handle.disposed) handle.terminal.selectAll();
            dismissContextMenu();
          }}
        />
      )}
      {attachmentNotice && (
        <div
          className="terminal-attachment-notice"
          role="status"
          aria-live="polite"
          onClick={(event) => event.stopPropagation()}
        >
          <span>{attachmentNotice}</span>
          <button
            type="button"
            className="terminal-attachment-notice-dismiss"
            aria-label="Dismiss notice"
            onClick={() => {
              clearAttachmentNotice();
              const active = activeIdRef.current;
              if (active) getTerminal(active)?.terminal.focus();
            }}
          >
            ×
          </button>
        </div>
      )}
      {starting && !ended && (
        <div className="terminal-starting-overlay" role="status" aria-live="polite">
          <div className="terminal-starting-card">
            <span className="terminal-starting-spinner" aria-hidden="true" />
            <div className="terminal-starting-copy">
              <strong>Starting session…</strong>
              <span>Waiting for your coding tool to be ready.</span>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}

export default CenterPanel;
