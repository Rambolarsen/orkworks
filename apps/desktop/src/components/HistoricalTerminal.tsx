import { useCallback, useEffect, useRef, useState } from "react";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import "@xterm/xterm/css/xterm.css";
import { getTerminalOutput } from "../api";
import { loadTerminalReplay } from "../terminalReplay";
import { computeReplayScale, availableContentBox } from "../terminalReplayScale";
import { getTerminalAppearanceOptions, orkworksTerminalOptions } from "../terminalTheme";
import { getCurrentTerminalAppearanceOptions, subscribeAppearance } from "../theme";
import { markTerminalScrollback } from "../terminalScrollbar";
import { createTerminalPlanLinkProvider, terminalLinkHandler } from "../terminalLinks";
import {
  copyTerminalSelection,
  installTerminalKeyHandler,
  installTerminalMouseGuards,
} from "../terminalClipboard";
import EmptyState from "./EmptyState";
import TerminalContextMenu, { type TerminalMenuAnchor } from "./TerminalContextMenu";

type ReplayState = "loading" | "empty" | "error" | "loaded";

export default function HistoricalTerminal({ sessionId, onSelectPlan }: {
  sessionId: string;
  onSelectPlan?: (sessionId: string, path: string) => Promise<void>;
}) {
  const containerRef = useRef<HTMLDivElement>(null);
  const terminalRef = useRef<Terminal | null>(null);
  const onSelectPlanRef = useRef(onSelectPlan);
  onSelectPlanRef.current = onSelectPlan;
  const [contextMenu, setContextMenu] = useState<TerminalMenuAnchor | null>(null);
  const [replay, setReplay] = useState<{
    sessionId: string;
    state: ReplayState;
    size: { cols: number; rows: number } | null;
  }>({ sessionId, state: "loading", size: null });

  const dismissContextMenu = useCallback(() => {
    setContextMenu(null);
    terminalRef.current?.focus();
  }, []);

  useEffect(() => {
    let current = true;
    const controller = new AbortController();
    let terminal: Terminal | null = null;
    let observer: ResizeObserver | null = null;
    let planLinks: { dispose(): void } | undefined;
    let disposeMouseGuards: (() => void) | undefined;
    let loadedSize: { cols: number; rows: number } | null = null;
    const unsubscribeAppearance = subscribeAppearance((appearance) => {
      if (terminal && current) {
        terminal.options = getTerminalAppearanceOptions(
          appearance.palette, appearance.resolvedTheme, appearance.terminalFollowsLightMode,
        );
      }
    });

    setContextMenu(null);
    setReplay({ sessionId, state: "loading", size: null });

    void window.orkworks.getBackendUrl()
      .then((baseUrl) => loadTerminalReplay(
        () => getTerminalOutput(baseUrl, sessionId, { signal: controller.signal }),
        () => current,
        ({ cols, rows }) => {
          const container = containerRef.current;
          // Sidecar omits cols/rows when either is 0 or absent (ADR 0046); the
          // undefined check (not a truthy check) is safe because 0×0 never reaches here.
          const hasFixedSize = cols !== undefined && rows !== undefined;
          if (hasFixedSize) loadedSize = { cols, rows };
          terminal = new Terminal({
            ...orkworksTerminalOptions,
            ...getCurrentTerminalAppearanceOptions(),
            disableStdin: true,
            cursorBlink: false,
            scrollback: 2000,
            linkHandler: terminalLinkHandler(window.orkworks.openExternalLink),
            ...(hasFixedSize ? { cols, rows } : {}),
          });
          planLinks = terminal.registerLinkProvider(createTerminalPlanLinkProvider(terminal,
            path => onSelectPlanRef.current?.(sessionId, path) ?? Promise.resolve()));
          installTerminalKeyHandler(terminal, { canPaste: () => false });
          terminalRef.current = terminal;
          if (!container) return terminal;
          disposeMouseGuards = installTerminalMouseGuards(container, terminal);
          markTerminalScrollback(terminal);
          terminal.open(container);

          if (hasFixedSize) {
            // Recorded size known: render at the exact recorded grid (no reflow), then
            // shrink the whole grid with a CSS transform to fit the panel. Everything
            // inside xterm's `.xterm` root is absolutely positioned, so `.xterm` has no
            // natural size of its own — `.xterm-screen` is what xterm sizes in pixels to
            // match cols/rows, so that's what we measure and then stamp onto `.xterm`.
            const xtermEl = container.querySelector<HTMLElement>(".xterm");
            const screenEl = container.querySelector<HTMLElement>(".xterm-screen");
            if (xtermEl && screenEl) {
              let natural: { width: number; height: number } | null = null;

              // Scale against the container's content box, not padding-inclusive
              // clientWidth/clientHeight — xterm lives inside `.terminal-container`'s
              // padding, so the padding-inclusive dimensions would overshoot the scale
              // and `overflow: hidden` would clip the right and bottom edges. The
              // padding math lives in the pure `availableContentBox` helper so it can
              // be unit tested without mounting xterm.
              const readContentBox = () => {
                const cs = window.getComputedStyle(container);
                const padding = {
                  top: parseFloat(cs.paddingTop) || 0,
                  right: parseFloat(cs.paddingRight) || 0,
                  bottom: parseFloat(cs.paddingBottom) || 0,
                  left: parseFloat(cs.paddingLeft) || 0,
                };
                return availableContentBox(
                  { width: container.clientWidth, height: container.clientHeight },
                  padding,
                );
              };

              const applyScale = () => {
                if (!natural) return;
                const scale = computeReplayScale(natural, readContentBox());
                xtermEl.style.transform = `scale(${scale})`;
                xtermEl.style.transformOrigin = "top left";
              };

              const measure = () => {
                if (natural) return;
                const rect = screenEl.getBoundingClientRect();
                // Skip zero-sized measurements (panel hidden or not yet measured) and
                // retry on the next render / container resize. Caching zero would freeze
                // the replay with a 0-px xterm and dispose the render listener, so it
                // would never recover when the panel becomes visible.
                if (rect.width <= 0 || rect.height <= 0) return;
                natural = { width: rect.width, height: rect.height };
                xtermEl.style.width = `${rect.width}px`;
                xtermEl.style.height = `${rect.height}px`;
                renderDisposable.dispose();
                applyScale();
              };

              const renderDisposable = terminal.onRender(measure);
              observer = new ResizeObserver(() => {
                measure();
                applyScale();
              });
              observer.observe(container);
            }
          } else {
            // Legacy sessions with no recorded size: unchanged fit-to-container behavior.
            const fitAddon = new FitAddon();
            terminal.loadAddon(fitAddon);
            try { fitAddon.fit(); } catch { /* container not measured yet */ }
            observer = new ResizeObserver(() => {
              try { fitAddon.fit(); } catch { /* container not measured yet */ }
            });
            observer.observe(container);
          }

          return terminal;
        },
      ))
      .then((result) => {
        if (!current || result === "stale") return;
        setReplay({ sessionId, state: result, size: result === "loaded" ? loadedSize : null });
      })
      .catch(() => {
        if (current) setReplay({ sessionId, state: "error", size: null });
      });

    return () => {
      current = false;
      controller.abort();
      unsubscribeAppearance();
      observer?.disconnect();
      disposeMouseGuards?.();
      planLinks?.dispose();
      if (terminalRef.current === terminal) terminalRef.current = null;
      terminal?.dispose();
    };
  }, [sessionId]);

  const state = replay.sessionId === sessionId ? replay.state : "loading";
  if (state === "empty") return <EmptyState message="No saved terminal output for this session." />;
  if (state === "error") return <EmptyState message="Saved terminal output is unavailable." />;
  // Key the cue and the terminal container so React's positional reconciliation cannot
  // repurpose the imperatively-mounted xterm node when the cue div inserts on the
  // loading→loaded transition. Without `key="terminal"`, the terminal-container DOM
  // node would swap className to `historical-terminal-size` mid-replay, losing the
  // mounted xterm output, and the ref would migrate to a fresh empty container.
  return (
    <div className="terminal-shell">
      {replay.sessionId === sessionId && replay.state === "loaded" && replay.size && (
        <div key="cue" className="historical-terminal-size">Recorded at {replay.size.cols} × {replay.size.rows}</div>
      )}
      <div key="terminal" ref={containerRef} className="terminal-container" aria-label={state === "loading" ? "Loading saved terminal output" : "Saved terminal output"} onDragOver={(event) => {
          if (event.dataTransfer.types.includes("Files")) {
            event.preventDefault();
            event.dataTransfer.dropEffect = "none";
          }
        }} onDrop={(event) => {
          if (event.dataTransfer.types.includes("Files")) {
            event.preventDefault();
          }
        }} onContextMenuCapture={(event) => {
          const active = terminalRef.current;
          if (!active) return;
          event.preventDefault();
          event.stopPropagation();
          event.nativeEvent.stopPropagation();
          setContextMenu({
            x: event.clientX,
            y: event.clientY,
            hasSelection: active.hasSelection(),
            canPaste: false,
          });
        }} />
      {contextMenu && (
        <TerminalContextMenu
          anchor={contextMenu}
          onDismiss={dismissContextMenu}
          onCopy={() => {
            if (terminalRef.current) copyTerminalSelection(terminalRef.current);
            dismissContextMenu();
          }}
          onSelectAll={() => {
            terminalRef.current?.selectAll();
            dismissContextMenu();
          }}
        />
      )}
    </div>
  );
}
