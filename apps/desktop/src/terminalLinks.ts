import type { IBufferLine, ILinkHandler, ILinkProvider, Terminal } from "@xterm/xterm";
import { pushToast } from "./feedback.ts";

export function terminalLinkHandler(openExternal: (url: string) => Promise<void>): ILinkHandler {
  return {
    activate(_event, url) {
      void openExternal(url).catch((error) => console.error("[terminal] couldn't open external link", error));
    },
  };
}

const PLAN_PATH = /(?:(?<![A-Za-z0-9_.~\/\\-])~\/(?:[^\r\n/]+\/)*(?:docs\/[ \t]*superpowers\/[ \t]*(?:plans|specs)|specs)\/[^\r\n]*?\.md|(?<![A-Za-z0-9_.~\/\\-])~\\(?:[^\r\n\\]+\\)*(?:docs\\[ \t]*superpowers\\[ \t]*(?:plans|specs)|specs)\\[^\r\n]*?\.md|(?<![A-Za-z0-9_.~-])\/(?:[^\r\n/]+\/)*(?:docs\/[ \t]*superpowers\/[ \t]*(?:plans|specs)|specs)\/[^\r\n]*?\.md|[A-Za-z]:\\(?:[^\r\n\\]+\\)*(?:docs\\[ \t]*superpowers\\[ \t]*(?:plans|specs)|specs)\\[^\r\n]*?\.md|(?<![\\/])(?:docs\/[ \t]*superpowers\/[ \t]*(?:plans|specs)|specs)\/[^\r\n]*?\.md|(?<![\\/])(?:docs\\[ \t]*superpowers\\[ \t]*(?:plans|specs)|specs)\\[^\r\n]*?\.md)\b/g;

function normalizePlanPath(path: string): string {
  return path.replace(/\/[ \t]+/g, "/").replace(/\\[ \t]+/g, "\\");
}

export function terminalPlanPaths(line: string): string[] {
  return [...line.matchAll(PLAN_PATH)].map((match) => normalizePlanPath(match[0]));
}

function columnForTextOffset(line: IBufferLine, offset: number): number {
  let textOffset = 0;
  for (let column = 0; column < line.length; column += 1) {
    const cell = line.getCell(column);
    if (!cell || cell.getWidth() === 0) continue;
    const text = cell.getChars() || " ";
    if (offset === textOffset) return column + 1;
    if (offset <= textOffset + text.length) return column + 1 + cell.getWidth();
    textOffset += text.length;
  }
  return line.length + 1;
}

function endColumnForTextOffset(line: IBufferLine, offset: number): number {
  const targetOffset = offset - 1;
  let textOffset = 0;
  let lastEndColumn = 1;
  for (let column = 0; column < line.length; column += 1) {
    const cell = line.getCell(column);
    if (!cell || cell.getWidth() === 0) continue;
    const text = cell.getChars() || " ";
    if (targetOffset < textOffset + text.length) return column + cell.getWidth();
    textOffset += text.length;
    lastEndColumn = column + cell.getWidth();
  }
  return lastEndColumn;
}

// Bounds how many wrapped continuation rows a single logical line can span.
// Legacy `.terminal` replay files predate the 1,000-line/1 MiB retention cap
// (see AGENTS.md) and can still hold tens of megabytes of unbroken output;
// without a cap, an un-newlined blob turns this scan into an unbounded walk
// of the whole buffer on every call. No real plan-path match needs anywhere
// near this many wrapped rows.
const MAX_LOGICAL_LINE_ROWS = 200;

function isHardAbsolutePlanContinuation(prefix: string, nextText: string): boolean {
  const absolutePlanPrefix = /(?:^|\s)\/(?:[^\r\n/]+\/)*docs\/(?:superpowers\/)?$/.test(prefix);
  const planRootContinuation = /^(?:superpowers\/)?(?:plans|specs)\//.test(nextText.trimStart());
  return absolutePlanPrefix && planRootContinuation;
}

// Harnesses rewrap their own output with hard newlines plus an indentation
// (Claude Code positions continuation rows a couple of columns in), so a
// long plan path can be split across rows that are not marked `isWrapped`.
// A row is an indent-continuation candidate when it begins with that indent.
function isIndentedRow(text: string): boolean {
  return /^[ \t]{2,}\S/.test(text);
}

// Characters that can appear inside a path token. A run of these at the end
// of the accumulated text is a path fragment that may continue on the next
// indented row.
const PATH_TAIL_RUN = /[A-Za-z0-9_.~/\\:-]+$/;

// The accumulated text's trailing path-chars run is an "open" path fragment:
// a path that may still continue on the next indented row. A trailing run
// ending in `.md` is a complete match ending exactly at the prefix end —
// joining further would only concatenate unrelated content into a bogus
// longer match, so that shape is closed.
function openPlanPathTail(prefix: string): boolean {
  const run = PATH_TAIL_RUN.exec(prefix)?.[0] ?? "";
  return run.length > 0 && !run.endsWith(".md");
}

function hardContinuation(prefix: string, rowLength: number, nextText: string, cols: number) {
  // Some harnesses put a real newline after the absolute /docs/ prefix.
  if (isHardAbsolutePlanContinuation(prefix, nextText)) return "preserve";

  // A true indented wrap fills the row it breaks. A short row may be a
  // separate bullet or wrapped prose and must keep its hard break.
  if (rowLength >= cols && isIndentedRow(nextText) && openPlanPathTail(prefix)) {
    return "strip-indent";
  }
  return null;
}

function firstLogicalLineRow(terminal: Terminal, y: number): number {
  let start = y;
  let backSteps = 0;
  while (start > 1 && backSteps < MAX_LOGICAL_LINE_ROWS) {
    const previous = terminal.buffer.active.getLine(start - 2);
    const current = terminal.buffer.active.getLine(start - 1);
    if (!previous || !current) break;
    if (!current.isWrapped) {
      const previousText = previous.translateToString(true);
      if (!hardContinuation(previousText, previousText.length, current.translateToString(true), terminal.cols)) break;
    }
    start -= 1;
    backSteps += 1;
  }
  return start;
}

function logicalLine(terminal: Terminal, y: number): Array<{ y: number; line: IBufferLine; text: string; skip: number }> {
  const start = firstLogicalLineRow(terminal, y);
  const lines = [];
  let stripIndent = false;
  for (let current = start; current - start < MAX_LOGICAL_LINE_ROWS; current += 1) {
    const line = terminal.buffer.active.getLine(current - 1);
    if (!line) break;
    const raw = line.translateToString(true);
    // Only an indented harness continuation adds whitespace to remove.
    const skip = stripIndent && isIndentedRow(raw) ? raw.length - raw.trimStart().length : 0;
    lines.push({ y: current, line, text: raw.slice(skip), skip });
    const next = terminal.buffer.active.getLine(current);
    if (!next) break;

    // On the forward scan, a split prefix or open path can span earlier rows.
    const continuation = next.isWrapped
      ? "preserve"
      : hardContinuation(lines.map((part) => part.text).join(""), raw.length, next.translateToString(true), terminal.cols);
    if (!continuation) break;
    stripIndent = continuation === "strip-indent";
  }
  return lines;
}

export function createTerminalPlanLinkProvider(
  terminal: Terminal,
  onPlanPath: (path: string) => Promise<void>,
): ILinkProvider {
  return {
    provideLinks(y, callback) {
      const lines = logicalLine(terminal, y);
      const text = lines.map((part) => part.text).join("");
      const linksForLine = [...text.matchAll(PLAN_PATH)].flatMap((match) => {
        const rawPath = match[0];
        const path = normalizePlanPath(rawPath);
        const startOffset = match.index ?? 0;
        const endOffset = startOffset + rawPath.length;
        let consumed = 0;
        let start: { x: number; y: number } | undefined;
        let end: { x: number; y: number } | undefined;
        for (const part of lines) {
          const partStart = consumed;
          const partEnd = consumed + part.text.length;
          consumed = partEnd;
          const segmentStart = Math.max(startOffset, partStart);
          const segmentEnd = Math.min(endOffset, partEnd);
          if (segmentStart >= segmentEnd) continue;
          // Offsets are relative to the row's stripped text; add back the
          // indent cells removed from a hard-continuation row so the column
          // math maps into the real buffer row.
          start ??= { x: columnForTextOffset(part.line, part.skip + segmentStart - partStart), y: part.y };
          end = { x: endColumnForTextOffset(part.line, part.skip + segmentEnd - partStart), y: part.y };
        }
        if (!start || !end || y < start.y || y > end.y) return [];
        return [{
          text: path,
          range: { start, end },
          activate: () => {
            void onPlanPath(path).catch((error) => {
              console.error("[terminal] couldn't select plan", error);
              pushToast("error", error instanceof Error ? error.message : "Couldn't open this plan.");
            });
          },
        }];
      });
      callback(linksForLine.length ? linksForLine : undefined);
    },
  };
}
