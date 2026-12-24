import type { Terminal } from "@xterm/xterm";

type Placement = { column: number; row: number; columns: number } | "toolbar" | null;

// WebGL has no DOM cursor. xterm's public buffer exposes position but not
// visibility. Isolate that version-sensitive lookup and fail closed on upgrades.
export function promptPlacement(terminal: Terminal, codingTool?: string): Placement {
  const cursor = (terminal as unknown as {
    _core?: { coreService?: { isCursorHidden?: boolean; isCursorInitialized?: boolean } };
  })._core?.coreService;
  const buffer = terminal.buffer.active;
  const { cursorX, cursorY, baseY, viewportY } = buffer;
  if (cursor?.isCursorHidden !== false || !cursor.isCursorInitialized
    || baseY !== viewportY || terminal.hasSelection()
    || cursorY < 0 || cursorY >= terminal.rows) return null;

  const line = buffer.getLine(baseY + cursorY);
  if (!line) return null;
  // Codex uses the alternate buffer even at its idle prompt. Keep the entire
  // grid under its control and offer only the out-of-band toolbar action.
  if (buffer.type !== "normal") return codingTool === "codex" ? "toolbar" : null;
  const column = cursorX + 1;
  const columns = terminal.cols - column;
  if (columns < 18 || line.isWrapped || buffer.getLine(baseY + cursorY + 1)?.isWrapped) return "toolbar";
  // Include the cursor itself, wide glyph continuations and styled blanks.
  const cell = line.getCell(cursorX);
  if (!cell) return "toolbar";
  for (let i = cursorX; i < terminal.cols; i++) {
    const current = line.getCell(i, cell);
    if (!current || current.getWidth() !== 1 || current.getChars() || !current.isAttributeDefault()) return "toolbar";
  }
  return { column, row: cursorY, columns };
}
