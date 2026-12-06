import { useEffect, useRef, useCallback, useState } from "react";
import "@xterm/xterm/css/xterm.css";
import { disposeTerminal, ensureTerminal, getReusableTerminal, getTerminal, hideTerminal, showTerminal, syncTerminalSurface } from "../terminalStore";
import { computeTerminalInteractivity } from "../terminalPresentation";
import { attachTerminalAfterBackendReady } from "../terminalAttach";
import { createTerminalPlanLinkProvider } from "../terminalLinks";
import { copyTerminalSelection, pasteIntoTerminal } from "../terminalClipboard";
import EmptyState from "./EmptyState";
import TerminalContextMenu, { type TerminalMenuAnchor } from "./TerminalContextMenu";

interface CenterPanelProps {
  backendStatus: string;
  sessionId: string | null;
  starting: boolean;
  onBackendUnavailable: () => void;
  onRetryBackend: () => void;
  onSelectPlan?: (sessionId: string, path: string) => Promise<void>;
}

function CenterPanel({ backendStatus, sessionId, starting, onBackendUnavailable, onRetryBackend, onSelectPlan }: CenterPanelProps) {
  const containerRef = useRef<HTMLDivElement>(null);
  const activeIdRef = useRef<string | null>(null);
  const startingRef = useRef(starting);
  startingRef.current = starting;
  const onSelectPlanRef = useRef(onSelectPlan);
  onSelectPlanRef.current = onSelectPlan;
  const [contextMenu, setContextMenu] = useState<TerminalMenuAnchor | null>(null);

  useEffect(() => {
    setContextMenu(null);
  }, [sessionId, backendStatus]);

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
    showTerminal(handle);
    syncTerminalSurface(handle);

    handle.resizeObserver.observe(handle.terminalHost);
    activeIdRef.current = id;

    const { disableStdin, cursorBlink } = computeTerminalInteractivity({
      starting: startingRef.current,
      ended: handle.ended || handle.unavailable,
    });
    handle.terminal.options.disableStdin = disableStdin;
    handle.terminal.options.cursorBlink = cursorBlink;

    try {
      handle.fitAddon.fit();
    } catch {
      /* xterm not yet measured */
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
      if (attachedHandle) hideTerminal(attachedHandle);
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
        } catch (err) {
          console.warn("[CenterPanel] fit() failed for session", handle.id, err);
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

  return (
    <div
      className="terminal-shell"
      onClick={() => {
        if (contextMenu) return;
        const active = activeIdRef.current;
        if (active) getTerminal(active)?.terminal.focus();
      }}
    >
      <div
        ref={containerRef}
        className={`terminal-container${ended ? " terminal-container--ended" : ""}`}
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
