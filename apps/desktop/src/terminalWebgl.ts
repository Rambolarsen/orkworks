export interface DisposableWebglAddon {
  onContextLoss(handler: () => void): unknown;
  dispose(): void;
}

export function attachWebglAddon<T extends DisposableWebglAddon>(
  host: { loadAddon(addon: NoInfer<T>): void },
  createAddon: () => T,
): void {
  try {
    const webglAddon = createAddon();
    webglAddon.onContextLoss(() => {
      try {
        webglAddon.dispose();
      } catch {
        // Ignore disposal errors when falling back to DOM/canvas rendering.
      }
    });
    host.loadAddon(webglAddon);
  } catch {
    // WebGL unavailable, canvas/DOM renderer fallback.
  }
}
