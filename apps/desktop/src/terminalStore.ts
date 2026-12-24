import { PromptReadiness } from "./nextPrompt";
import { openBackendSocket } from "./backendAccess.ts";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { WebglAddon } from "@xterm/addon-webgl";
import { attachWebglAddon, deferWebglPromotion } from "./terminalWebgl";
import { terminalPtySize } from "./terminalSize";
import { installTerminalWheelHandler } from "./terminalWheel";
import { getTerminalAppearanceOptions, orkworksTerminalOptions } from "./terminalTheme";
import { getCurrentResolvedAppearance, getCurrentTerminalAppearanceOptions, subscribeAppearance } from "./theme";
import type { ResolvedTheme } from "./appSettingsTypes.ts";
import { markTerminalScrollback } from "./terminalScrollbar";
import { getTerminalOutput } from "./api";
import { writeTerminalReplay, recordedReplaySize } from "./terminalReplay";
import { terminalLinkHandler } from "./terminalLinks";
import { installTerminalKeyHandler, installTerminalMouseGuards } from "./terminalClipboard";
import {
  parseTerminalControlMessage,
  shouldReplayTerminalOutputOnClose,
  appendPendingInput,
  canSendTerminalInput,
  MOUSE_TRACKING_RESET_SEQUENCE,
  TERMINAL_COLOR_REPLY_VERSION,
} from "./terminalProtocol";
import { createTerminalRegistry, type TerminalRegistry } from "./terminalRegistry";

const MAX_PENDING_INPUT_LENGTH = 64 * 1024;

export interface TerminalHandle {
  id: string;
  terminal: Terminal;
  promptReadiness: PromptReadiness;
  ws: WebSocket;
  fitAddon: FitAddon;
  wrapper: HTMLDivElement;
  terminalHost: HTMLDivElement;
  releaseWebgl?: () => void;
  terminalColorMode?: ResolvedTheme;
  ended: boolean;
  /** Set once the server reports the terminal transport itself can't be attached (distinct from `ended`, which means the session's process is gone). Keeps later effects from re-enabling stdin on a handle whose socket is already dead. */
  unavailable: boolean;
  disposed: boolean;
  recordedReplayGrid: boolean;
  pendingInput: string;
  pendingInputOverflowed: boolean;
  resizeObserver: ResizeObserver;
  disposeMouseGuards: () => void;
}

const terminals: TerminalRegistry<TerminalHandle> = createTerminalRegistry<TerminalHandle>();

const promptListeners = new Set<() => void>();

export function subscribePromptReadiness(listener: () => void) {
  promptListeners.add(listener);
  return () => { promptListeners.delete(listener); };
}

function notifyPromptListeners() {
  for (const listener of promptListeners) listener();
}

function pausePrompts(handle: TerminalHandle) {
  handle.promptReadiness.pause();
  notifyPromptListeners();
}

export function invalidatePrompt(id: string | null) {
  if (!id) return;
  terminals.get(id)?.promptReadiness.invalidate();
  notifyPromptListeners();
}

export function promptTerminal(id: string | null, observedAt: string | undefined, cursor: number | undefined) {
  const handle = id ? terminals.get(id) : undefined;
  return handle && observedAt && !handle.disposed && !handle.ended && !handle.unavailable
    && !handle.recordedReplayGrid && handle.ws.readyState === WebSocket.OPEN
    && cursor !== undefined && handle.promptReadiness.allows(observedAt, cursor) ? handle : null;
}

subscribeAppearance((appearance) => {
  for (const handle of terminals.values()) {
    if (!handle.disposed && !handle.terminal.options.suppressForegroundBackgroundReports) {
      handle.terminal.options = getTerminalAppearanceOptions(
        appearance.palette,
        handle.terminalColorMode ?? appearance.resolvedTheme,
        handle.terminalColorMode !== undefined || appearance.terminalFollowsLightMode,
      );
      if (handle.terminalColorMode) syncTerminalSurface(handle);
    }
  }
});

export function showTerminal(handle: TerminalHandle, webglDelayMs?: number): void {
  handle.wrapper.style.display = "";
  handle.wrapper.style.visibility = "visible";
  if (!handle.terminal.element) {
    handle.terminal.open(handle.terminalHost);
  }
  handle.releaseWebgl ??= deferWebglPromotion(() => {
    const release = attachWebglAddon(handle.terminal, () => new WebglAddon());
    // WebGL can have different cell metrics from the default renderer.
    // Fit again only after the selected renderer has settled.
    if (!handle.disposed && !handle.recordedReplayGrid && handle.terminalHost.isConnected
      && handle.terminalHost.clientWidth > 0 && handle.terminalHost.clientHeight > 0) {
      try {
        handle.fitAddon.fit();
      } catch (err) {
        console.warn("[terminalStore] fit() failed for session", handle.id, err);
      }
    }
    return release;
  }, webglDelayMs);
}

export function hideTerminal(handle: TerminalHandle): void {
  if (handle.terminalColorMode && handle.wrapper.style.visibility === "visible") {
    handle.wrapper.parentElement?.style.removeProperty("--live-term-bg");
    handle.wrapper.parentElement?.style.removeProperty("--live-term-blue");
  }
  handle.wrapper.style.visibility = "hidden";
  handle.wrapper.style.display = "none";
  handle.resizeObserver.disconnect();
  const release = handle.releaseWebgl;
  handle.releaseWebgl = undefined;
  release?.();
}

export function syncTerminalSurface(handle: TerminalHandle): void {
  const surface = handle.wrapper.parentElement?.style;
  if (!surface || handle.wrapper.style.visibility !== "visible") return;
  const theme = handle.terminalColorMode ? handle.terminal.options.theme : undefined;
  if (theme?.background) {
    surface.setProperty("--live-term-bg", theme.background.replace(/^(#[0-9a-f]{6})[0-9a-f]{2}$/i, "$1"));
  } else {
    surface.removeProperty("--live-term-bg");
  }
  if (theme?.blue) {
    surface.setProperty("--live-term-blue", theme.blue);
  } else {
    surface.removeProperty("--live-term-blue");
  }
}

function sendResize(ws: WebSocket, term: Terminal): void {
  if (ws.readyState !== WebSocket.OPEN) return;
  ws.send(
    JSON.stringify({
      type: "resize",
      ...terminalPtySize({ rows: term.rows, cols: term.cols }),
    }),
  );
}

export function getTerminal(id: string): TerminalHandle | undefined {
  return terminals.get(id);
}

export function getReusableTerminal(id: string): TerminalHandle | undefined {
  const handle = getTerminal(id);
  if (handle && !handle.ended && handle.ws.readyState >= WebSocket.CLOSING) return undefined;
  return handle;
}

export function ensureTerminal(id: string, baseUrl: string): TerminalHandle {
  const existing = getReusableTerminal(id);
  if (existing) return existing;
  disposeTerminal(id);

  const term = new Terminal({
    ...orkworksTerminalOptions,
    ...getCurrentTerminalAppearanceOptions(),
    cursorBlink: true,
    allowProposedApi: true,
    scrollback: 2000,
    scrollSensitivity: 0.1,
    // Preserve xterm's effective 10x Alt-scroll multiplier: 0.1 × 100.
    fastScrollSensitivity: 100,
    overviewRuler: { width: 8 },
    linkHandler: terminalLinkHandler(window.orkworks.openExternalLink),
  });

  installTerminalWheelHandler(term);
  markTerminalScrollback(term);

  const fitAddon = new FitAddon();
  term.loadAddon(fitAddon);

  const wrapper = document.createElement("div");
  wrapper.dataset.sessionId = id;
  wrapper.className = "live-terminal";
  wrapper.style.visibility = "hidden";
  wrapper.style.display = "none";
  const outputStatus = document.createElement("div");
  outputStatus.className = "terminal-output-gap";
  outputStatus.setAttribute("role", "status");
  const terminalHost = document.createElement("div");
  terminalHost.className = "live-terminal-host";
  wrapper.append(outputStatus, terminalHost);
  const disposeMouseGuards = installTerminalMouseGuards(terminalHost, term);

  const wsUrl = baseUrl.replace("http", "ws") +
    `/sessions/${id}/terminal?terminalColorReplyVersion=${TERMINAL_COLOR_REPLY_VERSION}`;
  const ws = openBackendSocket(wsUrl);
  ws.binaryType = "arraybuffer";

  let fitRaf: number | null = null;
  const resizeObserver = new ResizeObserver(() => {
    if (fitRaf !== null) cancelAnimationFrame(fitRaf);
    fitRaf = requestAnimationFrame(() => {
      fitRaf = null;
      // Disconnecting the observer does not cancel an already queued frame.
      if (handle.recordedReplayGrid || handle.disposed || !terminalHost.isConnected || terminalHost.clientWidth === 0 || terminalHost.clientHeight === 0) return;
      try {
        fitAddon.fit();
      } catch (err) {
        console.warn("[terminalStore] fit() failed for session", id, err);
      }
    });
  });

  const handle: TerminalHandle = {
    id,
    terminal: term,
    promptReadiness: new PromptReadiness(),
    ws,
    fitAddon,
    wrapper,
    terminalHost,
    ended: false,
    unavailable: false,
    disposed: false,
    recordedReplayGrid: false,
    pendingInput: "",
    pendingInputOverflowed: false,
    resizeObserver,
    disposeMouseGuards,
  };
  terminals.set(id, handle);
  handle.promptReadiness.watchStatus(term, notifyPromptListeners);

  installTerminalKeyHandler(term, {
    canPaste: () => !handle.disposed && !handle.ended && !handle.unavailable && !term.options.disableStdin,
  });

  let receivedData = false;
  let receivedReplayStart = false;
  let incompatibleColorReply = false;

  function refuseColorReplyStream(reason = "incompatible color reply protocol") {
    incompatibleColorReply = true;
    handle.unavailable = true;
    pausePrompts(handle);
    term.options.disableStdin = true;
    term.options.cursorBlink = false;
    term.writeln(`\r\n[terminal unavailable: ${reason}]`);
    ws.close();
  }

  ws.onopen = () => {
    if (terminalHost.isConnected && terminalHost.clientWidth > 0 && terminalHost.clientHeight > 0) {
      try {
        fitAddon.fit();
      } catch {
        /* ignore */
      }
    }
    sendResize(ws, term);
    if (handle.pendingInput) {
      ws.send(JSON.stringify({ type: "input", data: handle.pendingInput }));
      handle.pendingInput = "";
    }
    handle.pendingInputOverflowed = false;
  };

  ws.onmessage = (e) => {
    if (handle.disposed || incompatibleColorReply) return;
    if (e.data instanceof ArrayBuffer) {
      if (!receivedReplayStart) {
        refuseColorReplyStream("output arrived before replay start");
        return;
      }
      receivedData = true;
      handle.promptReadiness.writeFrame(term, new Uint8Array(e.data), notifyPromptListeners);
      return;
    }

    if (typeof e.data !== "string") {
      return;
    }

    const message = parseTerminalControlMessage(e.data);
    if (!receivedReplayStart && (message?.type === "replay-end" || message?.type === "terminal-output-gap")) {
      refuseColorReplyStream("output arrived before replay start");
      return;
    }
    switch (message?.type) {
      case "replay-start":
        pausePrompts(handle);
        if (message.terminalColorReplyPalette && (receivedReplayStart || handle.ended || handle.unavailable)) {
          refuseColorReplyStream();
          break;
        }
        if (!receivedReplayStart && !handle.ended && !handle.unavailable && message.terminalColorMode) {
          if (message.terminalColorReplyPalette) term.options.suppressForegroundBackgroundReports = true;
          handle.terminalColorMode = message.terminalColorMode;
          const palette = message.terminalColorReplyPalette ? "phosphor" : getCurrentResolvedAppearance().palette;
          term.options = getTerminalAppearanceOptions(palette, message.terminalColorMode, true);
          syncTerminalSurface(handle);
        }
        receivedReplayStart = true;
        break;
      case "terminal-incompatible-color-reply":
        refuseColorReplyStream();
        break;
      case "replay-end":
        handle.promptReadiness.finishReplay(term, notifyPromptListeners, message.cursor);
        break;
      case "terminal-output-gap":
        receivedData = true;
        if (!outputStatus.textContent) {
          outputStatus.textContent = "Some terminal output could not be recovered.";
        }
        // Cancel any unfinished control sequence and reset in xterm's write
        // queue before the checkpoint and the subsequent raw output.
        handle.promptReadiness.gap(term, message.toCursor,
          Uint8Array.of(0x18, 0x1b, 0x63, ...message.checkpoint), notifyPromptListeners);
        break;
      case "ended":
        term.write(MOUSE_TRACKING_RESET_SEQUENCE);
        term.options.disableStdin = true;
        term.options.cursorBlink = false;
        handle.ended = true;
        pausePrompts(handle);
        break;
      case "error":
        term.write(MOUSE_TRACKING_RESET_SEQUENCE);
        term.options.disableStdin = true;
        term.options.cursorBlink = false;
        handle.ended = true;
        pausePrompts(handle);
        term.writeln(`\r\n[terminal error: ${message.code}] ${message.message}`);
        break;
      case "terminal-unavailable":
        if (message.reason === "terminal-color-reply-version") {
          refuseColorReplyStream();
        } else {
          term.options.disableStdin = true;
          term.options.cursorBlink = false;
          handle.unavailable = true;
          pausePrompts(handle);
          term.writeln(`\r\n[terminal unavailable: ${message.reason}]`);
        }
        break;
      case "input-dropped":
        term.writeln(
          "\r\n[input buffer full on the server — further keystrokes are being dropped until it drains]",
        );
        break;
      default:
        break;
    }
  };

  ws.onclose = () => {
    if (handle.disposed) {
      return;
    }
    term.options.disableStdin = true;
    term.options.cursorBlink = false;
    handle.unavailable = true;
    pausePrompts(handle);
    if (
      !incompatibleColorReply && shouldReplayTerminalOutputOnClose({
        disposed: handle.disposed,
        receivedData,
      })
    ) {
      getTerminalOutput(baseUrl, id).then((payload) => {
        if (handle.disposed) return;
        const size = recordedReplaySize(payload);
        if (size) {
          // Replay at the recorded grid (ADR 0046): stop fit-to-container
          // resizing, then reshape the terminal before writing, matching
          // HistoricalTerminal's recorded-size behavior.
          handle.recordedReplayGrid = true;
          handle.resizeObserver.disconnect();
          term.resize(size.cols, size.rows);
        }
        writeTerminalReplay(term, payload.lines);
      }).catch(() => {
        /* silently ignore fetch failures */
      });
    }
  };

  term.onData((data) => {
    handle.promptReadiness.input(data);
    notifyPromptListeners();
    if (incompatibleColorReply) return;
    if (ws.readyState === WebSocket.OPEN) {
      const payload = JSON.stringify({ type: "input", data });
      if (canSendTerminalInput(
        ws.bufferedAmount,
        new TextEncoder().encode(payload).byteLength,
        MAX_PENDING_INPUT_LENGTH,
      )) {
        ws.send(payload);
        return;
      }
      if (!handle.pendingInputOverflowed) {
        handle.pendingInputOverflowed = true;
        term.writeln(
          "\r\n[input buffer full — further keystrokes are being dropped until it drains]",
        );
      }
      return;
    }
    const { next, dropped } = appendPendingInput(
      handle.pendingInput,
      data,
      MAX_PENDING_INPUT_LENGTH,
    );
    handle.pendingInput = next;
    if (dropped && !handle.pendingInputOverflowed) {
      handle.pendingInputOverflowed = true;
      term.writeln(
        "\r\n[input buffer full while disconnected — further keystrokes are being dropped until reconnect]",
      );
    }
  });

  term.onResize(() => sendResize(ws, term));

  return handle;
}

export function disposeTerminal(id: string): void {
  const handle = terminals.remove(id);
  if (!handle) return;
  handle.disposed = true;
  teardownHandle(handle);
}

function teardownHandle(handle: TerminalHandle): void {
  pausePrompts(handle);
  hideTerminal(handle);
  handle.disposeMouseGuards();
  try {
    handle.ws.close();
  } catch {
    /* ignore */
  }
  try {
    handle.terminal.dispose();
  } catch {
    /* ignore */
  }
  handle.wrapper.remove();
}

export function pruneTerminals(keepLiveSessionIds: ReadonlySet<string>): void {
  for (const handle of terminals.prune(keepLiveSessionIds)) {
    handle.disposed = true;
    teardownHandle(handle);
  }
}

export function disposeAllTerminals(): void {
  pruneTerminals(new Set());
}

export function getLiveTerminalCount(): number {
  return terminals.size;
}

export function getLiveTerminalIds(): readonly string[] {
  return terminals.liveIds();
}

if (typeof window !== "undefined") {
  window.addEventListener("beforeunload", disposeAllTerminals);
}
