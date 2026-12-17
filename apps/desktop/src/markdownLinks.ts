interface Fence {
  marker: "`" | "~";
  length: number;
}

interface LinkTitleState {
  delimiter: "\"" | "'" | "(";
  depth: number;
}

interface DestinationScanState {
  index: number;
  parentheses: number;
  angleDestination: boolean;
  changed: boolean;
  value: string;
  title: LinkTitleState | null;
}

interface NormalizeScanState {
  result: string;
  index: number;
  fence: Fence | null;
  inlineCodeLength: number | null;
  openLabels: number;
}

function lineEnd(source: string, start: number): number {
  const end = source.indexOf("\n", start);
  return end === -1 ? source.length : end + 1;
}

function fenceAt(source: string, start: number): Fence | null {
  const match = /^ {0,3}(`{3,}|~{3,})/.exec(source.slice(start));
  return match ? { marker: match[1][0] as Fence["marker"], length: match[1].length } : null;
}

function closesFenceAt(source: string, start: number, fence: Fence): boolean {
  const end = lineEnd(source, start);
  const line = source.slice(start, end).replace(/\r?\n$/, "");
  const token = /^ {0,3}(`{3,}|~{3,})[ \t]*$/.exec(line)?.[1];
  return Boolean(token?.startsWith(fence.marker) && token.length >= fence.length);
}

function skipHorizontalWhitespace(source: string, index: number, limit = source.length): number {
  let cursor = index;
  while (cursor < limit && (source[cursor] === " " || source[cursor] === "\t")) cursor += 1;
  return cursor;
}

function skipContinuationBlockquotes(source: string, index: number, next: number): number {
  const currentLineStart = skipHorizontalWhitespace(source, source.lastIndexOf("\n", index - 1) + 1, index);
  if (source[currentLineStart] !== ">") return next;
  let cursor = next;
  while (source[cursor] === ">") {
    cursor = skipHorizontalWhitespace(source, cursor + 1);
  }
  return cursor;
}

function consumeLineBreakInDestination(source: string, state: DestinationScanState): boolean {
  const isCrlf = source[state.index] === "\r" && source[state.index + 1] === "\n";
  const nextLine = isCrlf ? state.index + 2 : state.index + 1;
  const next = skipContinuationBlockquotes(source, state.index, skipHorizontalWhitespace(source, nextLine));
  if (next < source.length && (source[next] === "\r" || source[next] === "\n")) return false;
  // A line break before or inside a link title is whitespace; a break
  // inside a URL is a wrapped destination and should disappear with its
  // indentation.
  const startsTitle = next < source.length && state.parentheses === 0 && /["'(]/.test(source[next]);
  state.value += state.title || startsTitle ? " " : "";
  state.changed = true;
  state.index = next;
  return true;
}

function advanceTitleState(title: LinkTitleState, character: string): LinkTitleState | null {
  if (title.delimiter !== "(") return character === title.delimiter ? null : title;
  if (character === "(") return { ...title, depth: title.depth + 1 };
  if (character === ")") {
    const depth = title.depth - 1;
    return depth === 0 ? null : { ...title, depth };
  }
  return title;
}

function canStartLinkTitle(state: DestinationScanState, character: string): boolean {
  return state.parentheses === 0
    && !state.angleDestination
    && /["'(]/.test(character)
    && /[ \t]$/.test(state.value);
}

function advanceDestinationDelimiter(
  state: DestinationScanState,
  character: string,
): { value: string; end: number } | null | "continue" {
  if (character === "<" && state.parentheses === 0) state.angleDestination = true;
  else if (character === ">" && state.angleDestination) state.angleDestination = false;
  else if (character === "(" && !state.angleDestination) state.parentheses += 1;
  else if (character === ")" && !state.angleDestination) {
    if (state.parentheses === 0) {
      return state.changed ? { value: `${state.value})`, end: state.index + 1 } : null;
    }
    state.parentheses -= 1;
  }
  return "continue";
}

function consumeEscapedChar(source: string, state: DestinationScanState): boolean {
  if (source[state.index] !== "\\" || state.index + 1 >= source.length) return false;
  state.value += source.slice(state.index, state.index + 2);
  state.index += 2;
  return true;
}

function consumeTitleCharacter(state: DestinationScanState, character: string): boolean {
  if (state.title) {
    state.title = advanceTitleState(state.title, character);
    state.value += character;
    state.index += 1;
    return true;
  }
  if (!canStartLinkTitle(state, character)) return false;
  state.title = { delimiter: character as LinkTitleState["delimiter"], depth: character === "(" ? 1 : 0 };
  state.value += character;
  state.index += 1;
  return true;
}

function multilineDestination(source: string, start: number): { value: string; end: number } | null {
  const state: DestinationScanState = {
    index: start,
    parentheses: 0,
    angleDestination: false,
    changed: false,
    value: "",
    title: null,
  };

  while (state.index < source.length) {
    if (consumeEscapedChar(source, state)) continue;

    const character = source[state.index];
    if (character === "\r" || character === "\n") {
      if (!consumeLineBreakInDestination(source, state)) return null;
      continue;
    }

    if (consumeTitleCharacter(state, character)) continue;

    const finished = advanceDestinationDelimiter(state, character);
    if (finished !== "continue") return finished;

    state.value += character;
    state.index += 1;
  }

  return null;
}

function countBackticks(source: string, index: number): number {
  let run = 0;
  while (source[index + run] === "`") run += 1;
  return run;
}

function consumeLineStartBlock(source: string, state: NormalizeScanState): boolean {
  if (state.index !== 0 && source[state.index - 1] !== "\n") return false;
  const marker = fenceAt(source, state.index);
  if (state.fence) {
    const end = lineEnd(source, state.index);
    const closing = marker !== null && closesFenceAt(source, state.index, state.fence);
    state.result += source.slice(state.index, end);
    state.index = end;
    if (closing) state.fence = null;
    return true;
  }
  if (marker) {
    state.fence = marker;
    const end = lineEnd(source, state.index);
    state.result += source.slice(state.index, end);
    state.index = end;
    return true;
  }
  if (source.startsWith("    ", state.index)) {
    const end = lineEnd(source, state.index);
    state.result += source.slice(state.index, end);
    state.index = end;
    return true;
  }
  return false;
}

function consumeInlineCode(source: string, state: NormalizeScanState): boolean {
  if (state.inlineCodeLength !== null) {
    if (source[state.index] === "`") {
      const run = countBackticks(source, state.index);
      if (run === state.inlineCodeLength) state.inlineCodeLength = null;
      state.result += source.slice(state.index, state.index + run);
      state.index += run;
    } else {
      state.result += source[state.index];
      state.index += 1;
    }
    return true;
  }

  if (source[state.index] !== "`") return false;
  const run = countBackticks(source, state.index);
  const closing = source.indexOf("`".repeat(run), state.index + run);
  state.result += source.slice(state.index, state.index + run);
  state.index += run;
  if (closing !== -1) state.inlineCodeLength = run;
  return true;
}

function consumeClosingBracket(source: string, state: NormalizeScanState): boolean {
  const hasLinkLabel = state.openLabels > 0;
  if (hasLinkLabel) state.openLabels -= 1;
  if (source[state.index + 1] !== "(" || !hasLinkLabel) return false;
  const link = multilineDestination(source, state.index + 2);
  if (!link) return false;
  state.result += `](${link.value}`;
  state.index = link.end;
  return true;
}

/** Join physical line breaks inside inline Markdown link destinations. */
export function normalizeMarkdownLinkDestinations(source: string): string {
  const state: NormalizeScanState = {
    result: "",
    index: 0,
    fence: null,
    inlineCodeLength: null,
    openLabels: 0,
  };

  while (state.index < source.length) {
    if (consumeLineStartBlock(source, state) || consumeInlineCode(source, state)) continue;

    if (source[state.index] === "\\" && state.index + 1 < source.length) {
      state.result += source.slice(state.index, state.index + 2);
      state.index += 2;
      continue;
    }

    if (source[state.index] === "[") {
      state.openLabels += 1;
    } else if (source[state.index] === "]" && consumeClosingBracket(source, state)) {
      continue;
    }

    state.result += source[state.index];
    state.index += 1;
  }

  return state.result;
}
