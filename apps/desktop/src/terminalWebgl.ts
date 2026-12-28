export interface DisposableWebglAddon {
  onContextLoss(handler: () => void): unknown;
  dispose(): void;
}

export function attachWebglAddon<T extends DisposableWebglAddon>(
  host: { element?: HTMLElement; loadAddon(addon: NoInfer<T>): void },
  createAddon: () => T,
): () => void {
  const existing = new Set(host.element?.querySelectorAll<HTMLCanvasElement>(".xterm-screen > canvas"));
  let addon: T | undefined;
  let contextLoss: WEBGL_lose_context | null | undefined;
  let disposed = false;

  const dispose = (releaseContext: boolean) => {
    if (disposed) return;
    disposed = true;
    try {
      addon?.dispose();
    } catch {
      // Ignore disposal errors when falling back to DOM/canvas rendering.
    }
    if (releaseContext) {
      try { contextLoss?.loseContext(); } catch { /* context release is best effort */ }
    }
    addon = undefined;
    contextLoss = undefined;
  };

  let loaded = false;
  try {
    addon = createAddon();
    addon.onContextLoss(() => dispose(false));
    host.loadAddon(addon);
    loaded = true;
  } catch {
    // WebGL unavailable, canvas/DOM renderer fallback.
  }

  // xterm installs a WebGL canvas and 2D overlays synchronously on an open
  // terminal. Skip pre-existing canvases; the overlays already own 2D contexts.
  // Losing the renderer context after disposal frees its backing allocation
  // without waiting for Chromium's garbage collector.
  try {
    for (const canvas of host.element?.querySelectorAll<HTMLCanvasElement>(".xterm-screen > canvas") ?? []) {
      if (existing.has(canvas)) continue;
      const gl = canvas.getContext("webgl2");
      if (gl) {
        contextLoss = gl.getExtension("WEBGL_lose_context");
        break;
      }
    }
  } catch {
    // Continue using the addon when explicit release is unavailable.
  }
  if (!loaded) dispose(true);
  return () => dispose(true);
}

export const WEBGL_BROWSE_DELAY_MS = 250;

// The terminal panel remounts on every selection. Keep timing in its workspace region.
export function createWarmSwitchTracker() {
  let previous: { id: string; at: number } | null = null;
  return (id: string | null, at = performance.now()) => {
    const rapid = id !== null && previous !== null && previous.id !== id && at - previous.at < WEBGL_BROWSE_DELAY_MS;
    previous = id === null ? null : { id, at };
    return rapid;
  };
}

/** Keep the default renderer visible while a brief session-selection burst settles. */
export function deferWebglPromotion(attach: () => () => void, delayMs = 80): () => void {
  let release: (() => void) | undefined;
  let cancelled = false;
  const timer = setTimeout(() => {
    if (cancelled) return;
    const attached = attach();
    if (cancelled) attached();
    else release = attached;
  }, delayMs);
  return () => {
    if (cancelled) return;
    cancelled = true;
    clearTimeout(timer);
    release?.();
    release = undefined;
  };
}
