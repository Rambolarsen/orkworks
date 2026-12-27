import type { Terminal } from "@xterm/xterm";

type Placement = "below" | null;

// WebGL has no DOM cursor. xterm's public buffer exposes position but not
// visibility. Isolate that version-sensitive lookup and fail closed on upgrades.
export function promptPlacement(terminal: Terminal, codingTool?: string): Placement {
  const cursor = (terminal as unknown as {
    _core?: { coreService?: { isCursorHidden?: boolean; isCursorInitialized?: boolean } };
  })._core?.coreService;
  const buffer = terminal.buffer.active;
  const { cursorY, baseY, viewportY } = buffer;
  if (cursor?.isCursorHidden !== false || !cursor.isCursorInitialized
    || baseY !== viewportY || terminal.hasSelection()
    || cursorY < 0 || cursorY >= terminal.rows) return null;

  // Never draw over native completions. Only Codex has a verified alternate-buffer prompt.
  if (!buffer.getLine(baseY + cursorY)) return null;
  return buffer.type === "normal" || codingTool === "codex" ? "below" : null;
}

// During blur the active element can briefly be the document body. Use the
// destination of the focus transfer so the button survives until click.
export function promptRowState(ready: boolean, host: HTMLElement, controls: HTMLElement, target: Node | null) {
  if (!ready) return "hidden";
  return host.contains(target) || controls.contains(target) ? "visible" : "tab-stop";
}
