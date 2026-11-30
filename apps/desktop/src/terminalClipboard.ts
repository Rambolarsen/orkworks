export interface TerminalKeyEventLike {
  type: string;
  key: string;
  ctrlKey: boolean;
  metaKey: boolean;
  shiftKey: boolean;
  altKey: boolean;
  preventDefault(): void;
}

export type TerminalKeyAction =
  | { kind: "copy"; clearSelection: boolean }
  | { kind: "paste" }
  | { kind: "suppress"; preventDefault: boolean }
  | { kind: "passthrough" };

export interface TerminalKeyContext {
  isMac: boolean;
  hasSelection: boolean;
  canPaste: boolean;
}

export interface TerminalClipboardTarget {
  hasSelection(): boolean;
  getSelection(): string;
}

export interface TerminalPasteTarget {
  focus(): void;
  paste(text: string): void;
}

export interface TerminalKeyTarget extends TerminalClipboardTarget, TerminalPasteTarget {
  attachCustomKeyEventHandler(handler: (event: KeyboardEvent) => boolean): void;
  clearSelection(): void;
}

export interface TerminalMouseTarget {
  readonly modes: { readonly mouseTrackingMode: string };
  hasSelection(): boolean;
}

export interface TerminalMouseGuardTarget {
  addEventListener(type: "mousedown" | "mousemove", listener: (event: MouseEvent) => void, capture: boolean): void;
  removeEventListener(type: "mousedown" | "mousemove", listener: (event: MouseEvent) => void, capture: boolean): void;
}

export function isMacPlatform(platform?: string): boolean {
  const resolved =
    platform ??
    (typeof window !== "undefined" ? window.orkworks?.platform : undefined) ??
    (typeof navigator !== "undefined" ? navigator.platform : "");
  return resolved === "darwin" || /mac/i.test(resolved);
}

export function classifyTerminalKeyEvent(
  event: TerminalKeyEventLike,
  context: TerminalKeyContext,
): TerminalKeyAction {
  if (event.type !== "keydown") return { kind: "passthrough" };
  const key = event.key.toLowerCase();

  if (!context.isMac && event.ctrlKey && !event.altKey && !event.metaKey) {
    if (event.shiftKey && key === "c") {
      return context.hasSelection
        ? { kind: "copy", clearSelection: false }
        : { kind: "suppress", preventDefault: true };
    }
    if (event.shiftKey && key === "v") {
      return context.canPaste ? { kind: "paste" } : { kind: "suppress", preventDefault: true };
    }
    if (!event.shiftKey && key === "c") {
      return context.hasSelection
        ? { kind: "copy", clearSelection: true }
        : { kind: "passthrough" };
    }
  }

  const mod = event.metaKey || event.ctrlKey;
  if (mod && event.shiftKey && event.key.length === 1) return { kind: "suppress", preventDefault: false };
  if (mod && key === "n" && !event.shiftKey && !event.altKey) return { kind: "suppress", preventDefault: false };
  return { kind: "passthrough" };
}

function defaultWriteClipboard(text: string): Promise<void> {
  if (typeof navigator !== "undefined" && typeof navigator.clipboard?.writeText === "function") {
    return navigator.clipboard.writeText(text);
  }
  return Promise.reject(new Error("Clipboard write API unavailable"));
}

function defaultFallbackWriteClipboard(text: string): Promise<void> {
  if (typeof window !== "undefined" && typeof window.orkworks?.copyToClipboard === "function") {
    return window.orkworks.copyToClipboard(text);
  }
  return Promise.resolve();
}

function defaultReadClipboard(): Promise<string> {
  if (typeof navigator !== "undefined" && typeof navigator.clipboard?.readText === "function") {
    return navigator.clipboard.readText();
  }
  return Promise.resolve("");
}

export function copyTerminalSelection(
  term: TerminalClipboardTarget,
  writeClipboard: (text: string) => Promise<void> = defaultWriteClipboard,
  fallbackWriteClipboard: (text: string) => Promise<void> = defaultFallbackWriteClipboard,
): boolean {
  if (!term.hasSelection()) return false;
  const text = term.getSelection();
  if (!text) return false;
  let primary: Promise<void>;
  try {
    primary = Promise.resolve(writeClipboard(text));
  } catch (err) {
    primary = Promise.reject(err);
  }
  void primary
    .catch(() => fallbackWriteClipboard(text))
    .catch(() => {
      /* ignore unavailable clipboard */
    });
  return true;
}

export async function pasteIntoTerminal(
  term: TerminalPasteTarget,
  options: {
    canPaste: () => boolean;
    triggerNativePaste?: () => Promise<void>;
    readClipboard?: () => Promise<string>;
  },
): Promise<boolean> {
  if (!options.canPaste()) return false;
  term.focus();
  if (options.triggerNativePaste) {
    try {
      await options.triggerNativePaste();
      return true;
    } catch {
      return false;
    }
  }
  const reader = options.readClipboard ?? defaultReadClipboard;
  try {
    const text = await reader();
    if (!text || !options.canPaste()) return false;
    term.paste(text);
    return true;
  } catch {
    return false;
  }
}

export function installTerminalKeyHandler(
  term: TerminalKeyTarget,
  options: {
    getPlatform?: () => string | undefined;
    canPaste: () => boolean;
    writeClipboard?: (text: string) => Promise<void>;
    fallbackWriteClipboard?: (text: string) => Promise<void>;
    triggerNativePaste?: () => Promise<void>;
    readClipboard?: () => Promise<string>;
  },
): void {
  const getPlatform = options.getPlatform ?? (() => (typeof window !== "undefined" ? window.orkworks?.platform : undefined));
  const resolveNativePaste = (): (() => Promise<void>) | undefined => {
    if (options.triggerNativePaste) return options.triggerNativePaste;
    if (options.readClipboard) return undefined;
    if (typeof window !== "undefined" && typeof window.orkworks?.pasteIntoTerminal === "function") {
      return () => window.orkworks.pasteIntoTerminal!();
    }
    return undefined;
  };

  term.attachCustomKeyEventHandler((event) => {
    const action = classifyTerminalKeyEvent(event, {
      isMac: isMacPlatform(getPlatform()),
      hasSelection: term.hasSelection(),
      canPaste: options.canPaste(),
    });
    switch (action.kind) {
      case "copy":
        event.preventDefault();
        copyTerminalSelection(term, options.writeClipboard, options.fallbackWriteClipboard);
        if (action.clearSelection) term.clearSelection();
        return false;
      case "paste":
        event.preventDefault();
        void pasteIntoTerminal(term, {
          canPaste: options.canPaste,
          triggerNativePaste: resolveNativePaste(),
          readClipboard: options.readClipboard,
        });
        return false;
      case "suppress":
        if (action.preventDefault) event.preventDefault();
        return false;
      case "passthrough":
        return true;
    }
  });
}

export function installTerminalMouseGuards(
  host: TerminalMouseGuardTarget,
  term: TerminalMouseTarget,
  options?: {
    getPlatform?: () => string | undefined;
    createSyntheticMouseDown?: (init: MouseEventInit) => unknown;
  },
): () => void {
  const getPlatform = options?.getPlatform ?? (() => (typeof window !== "undefined" ? window.orkworks?.platform : undefined));
  const createSyntheticMouseDown =
    options?.createSyntheticMouseDown ?? ((init: MouseEventInit) => new MouseEvent("mousedown", init));
  const redispatched = new WeakSet<object>();

  const onMouseDownCapture = (event: MouseEvent): void => {
    if (redispatched.has(event)) return;

    // Right-click opens OrkWorks' terminal context menu; stop xterm's mouse
    // tracker from forwarding spurious button-2 escape sequences to the PTY.
    if (event.button === 2) {
      event.stopPropagation();
      return;
    }

    // In xterm.js, Shift+mousedown while mouse tracking is OFF enters
    // incremental-selection mode, which is a no-op when there is no prior
    // selection. Redispatch without Shift so Windows/Linux users who always
    // Shift-drag in live TUIs can start a fresh selection either way.
    if (
      !isMacPlatform(getPlatform()) &&
      event.button === 0 &&
      event.shiftKey &&
      !event.altKey &&
      !event.ctrlKey &&
      !event.metaKey &&
      term.modes.mouseTrackingMode === "none" &&
      !term.hasSelection() &&
      event.target &&
      typeof (event.target as EventTarget).dispatchEvent === "function"
    ) {
      event.stopImmediatePropagation();
      event.preventDefault();
      const synthetic = createSyntheticMouseDown({
        bubbles: true,
        cancelable: true,
        clientX: event.clientX,
        clientY: event.clientY,
        screenX: event.screenX,
        screenY: event.screenY,
        button: event.button,
        buttons: event.buttons,
        detail: event.detail,
        shiftKey: false,
        altKey: false,
        ctrlKey: false,
        metaKey: false,
      });
      if (synthetic && typeof synthetic === "object") {
        redispatched.add(synthetic);
      }
      (event.target as EventTarget).dispatchEvent(synthetic as Event);
    }
  };

  // Under ?1003h (ANY-event mouse tracking), xterm forwards hover-only
  // mousemove (buttons === 0) through triggerMouseEvent -> onUserInput, which
  // immediately calls SelectionService.clearSelection(). Stopping hover-only
  // mousemove in capture phase while a selection is active lets forced
  // Shift/Option-drag selections survive mouse release and cursor movement.
  const onMouseMoveCapture = (event: MouseEvent): void => {
    if (
      event.buttons === 0 &&
      term.modes.mouseTrackingMode === "any" &&
      term.hasSelection()
    ) {
      event.stopPropagation();
    }
  };

  host.addEventListener("mousedown", onMouseDownCapture, true);
  host.addEventListener("mousemove", onMouseMoveCapture, true);
  return () => {
    host.removeEventListener("mousedown", onMouseDownCapture, true);
    host.removeEventListener("mousemove", onMouseMoveCapture, true);
  };
}
