import { harnessIconKey } from "../harnessIcons";
import { Fragment, useCallback, useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent as ReactKeyboardEvent } from "react";
import type { SessionInfo } from "../api";
import type { HarnessConfig } from "../harnessTypes";
import type { formatHotkeyLabel } from "../hotkeyLabel";
import type { ActionsSourceStatus } from "../actionsOverview";
import {
  emptyJumpMessage,
  jumpCandidates,
  jumpMatchRanges,
  jumpSearchTerms,
  openAllSessionsActionLabel,
  sessionJumpLocation,
  sessionJumpScopeCopy,
  sessionJumpStatusMetadata,
} from "../sessionJump";
import { attentionTone, lastActivityTimestamp, minDelay, nextRelativeTimeRefreshMs, relativeTime } from "../labels";
import { useStableRelativeTimeNow } from "../useStableRelativeTimeNow";
import HarnessIcon from "./HarnessIcon";
import ModalBackdrop from "./ModalBackdrop";
import StatusIndicator from "./StatusIndicator";

interface Props {
  sessions: SessionInfo[];
  recentIds: string[];
  harnesses: HarnessConfig[];
  shortcut?: ReturnType<typeof formatHotkeyLabel> | null;
  sourceStatus?: ActionsSourceStatus;
  runningOnly?: boolean;
  onOpenAllSessions?: (query: string) => void;
  onPick: (id: string) => void;
  onClose: () => void;
}

function jumpSourceHint(
  sourceStatus: ActionsSourceStatus | undefined,
  candidateCount: number,
): string {
  if (sourceStatus === "partial") return "The session list is incomplete.";
  if (candidateCount === 0) return "";
  if (sourceStatus === "unavailable") return "Session list is unavailable; showing loaded sessions.";
  if (sourceStatus === "loading") return "Session list is loading; showing loaded sessions.";
  return "";
}

function shortcutFallbackLabel(shortcut: Props["shortcut"]): string {
  return shortcut === null ? "Shortcut not set (Settings > Hotkeys)" : "Shortcut unavailable";
}

function trapDialogTabKey(event: KeyboardEvent, dialog: HTMLElement): void {
  const controls = Array.from(dialog.querySelectorAll<HTMLElement>("input, button:not(:disabled)"));
  const current = controls.indexOf(document.activeElement as HTMLElement);
  if (!event.shiftKey && current === controls.length - 1) {
    event.preventDefault();
    controls[0]?.focus();
  } else if (event.shiftKey && current === 0) {
    event.preventDefault();
    controls.at(-1)?.focus();
  }
}

function handleOptionKeyDown(
  event: ReactKeyboardEvent<HTMLLIElement>,
  sessionId: string,
  onPick: (id: string) => void,
): void {
  if (event.key === "Enter" || event.key === " ") {
    event.preventDefault();
    onPick(sessionId);
  }
}

function revealLocationMatch(line: HTMLElement, width: number, overflow: number) {
  const hit = line.querySelector("mark");
  if (!hit) {
    if (line.scrollLeft) line.scrollLeft = 0;
    return;
  }
  const fade = 10; // Keep the edge fades in App.css outside the first match.
  const start = hit.offsetLeft;
  const end = start + hit.offsetWidth;
  const shift = end > width - fade
    ? Math.min(overflow, start - Math.max(0, (width - hit.offsetWidth) / 2))
    : 0;
  line.scrollLeft = shift;
  line.toggleAttribute("data-cut-start", shift > 0 && start - shift >= fade);
  line.toggleAttribute("data-cut-end", shift < overflow && end - shift <= width - fade);
}

function highlightMatches(value: string, terms: readonly string[]) {
  const hits = jumpMatchRanges(value, terms);
  if (!hits.length) return value;
  let cursor = 0;
  const parts = [];
  for (const { start, end } of hits) {
    parts.push(value.slice(cursor, start), <mark key={start}>{value.slice(start, end)}</mark>);
    cursor = end;
  }
  return <span>{parts}{value.slice(cursor)}</span>;
}

function renderSessionJumpOptionContent(
  session: SessionInfo,
  harnesses: HarnessConfig[],
  isRecent: boolean,
  now: Date,
  terms: readonly string[],
) {
  const { branch, worktrees } = sessionJumpLocation(session);
  const highlight = (value: string) => highlightMatches(value, terms);
  const metadata = sessionJumpStatusMetadata(session, harnesses);
  const { toolId, codingTool, lifecycleBadge, attentionLabel, rawStatus, worktreeBadge } = metadata;

  const timestamp = lastActivityTimestamp(session);
  const age = relativeTime(timestamp, now);
  return (
    <>
      {codingTool && <span className="session-jump-icon" aria-hidden="true">
        <HarnessIcon tool={codingTool} size={17} />
      </span>}
      <span className="session-jump-subject">
        <span className="session-jump-title">{highlight(session.label)}</span>
        {isRecent && <span className="session-jump-recent">Recent</span>}
      </span>
      <span className="session-jump-meta session-jump-activity">
        {lifecycleBadge && <span data-jump-state={lifecycleBadge}>{highlight(lifecycleBadge)}</span>}
        {(attentionLabel || !lifecycleBadge) && (
          <span data-jump-state={rawStatus}>
            <span aria-hidden="true"><StatusIndicator tone={attentionTone(rawStatus)} label={attentionLabel} /></span>
            {metadata.searchableAttention ? highlight(metadata.searchableAttention) : attentionLabel || "Unknown"}
          </span>
        )}
        {codingTool && <span data-jump-tool={harnessIconKey(toolId ?? codingTool)}>{highlight(codingTool)}</span>}
        {worktreeBadge && <span data-jump-state={worktreeBadge}>{highlight(worktreeBadge)}</span>}
        {age && <time dateTime={timestamp}>{age}</time>}
      </span>
      {(branch || worktrees.length > 0) && (
        <span className="session-jump-meta session-jump-location">
          {branch && <span>Branch: <span className="session-jump-name">{highlight(branch)}</span></span>}
          {worktrees.length > 0 && <span>Worktree: <span className="session-jump-name">
            {worktrees.map((name, index) => <Fragment key={name}>{index > 0 && " · "}{highlight(name)}</Fragment>)}
          </span></span>}
        </span>
      )}
    </>
  );
}

export default function SessionJumpPicker({
  sessions,
  recentIds,
  harnesses,
  shortcut,
  sourceStatus,
  runningOnly = false,
  onOpenAllSessions,
  onPick,
  onClose,
}: Readonly<Props>) {
  const [query, setQuery] = useState("");
  const [highlight, setHighlight] = useState<{ id: string; keyboard: boolean } | null>(null);
  const [locationDisplay, setLocationDisplay] = useState<"unavailable" | "preview" | "full">("unavailable");
  const fullNames = locationDisplay === "full";
  const dialogRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const fullNamesRef = useRef<HTMLButtonElement>(null);
  const resultsRef = useRef<HTMLUListElement>(null);
  const now = useStableRelativeTimeNow(useCallback((currentNow: Date) => {
    let delay: number | null = null;
    for (const session of sessions) {
      delay = minDelay(delay, nextRelativeTimeRefreshMs(lastActivityTimestamp(session), currentNow));
    }
    return delay;
  }, [sessions]));
  const terms = jumpSearchTerms(query);
  const candidates = jumpCandidates(sessions, query, recentIds, harnesses);
  const sourceHint = jumpSourceHint(sourceStatus, candidates.length);
  const scopeCopy = sessionJumpScopeCopy(runningOnly, sourceHint);
  const showCount = candidates.length > 0 || (sourceStatus !== "loading" && sourceStatus !== "unavailable");
  const recent = new Set(recentIds);
  const highlightIndex = highlight ? candidates.findIndex(session => session.id === highlight.id) : -1;
  const activeIndex = Math.max(0, highlightIndex);
  const highlighted = candidates[activeIndex];
  const showPosition = highlight?.keyboard && highlightIndex >= 0;

  useEffect(() => inputRef.current?.focus(), []);

  useEffect(() => {
    const dialog = dialogRef.current;
    if (!dialog) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.isComposing) return;
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        onClose();
        return;
      }
      if (event.key === "Tab") {
        trapDialogTabKey(event, dialog);
      }
    };
    dialog.addEventListener("keydown", onKeyDown);
    return () => dialog.removeEventListener("keydown", onKeyDown);
  }, [onClose]);

  useLayoutEffect(() => {
    const results = resultsRef.current;
    if (!results) return;

    const updateToggle = () => {
      const lines = results.querySelectorAll<HTMLElement>(".session-jump-name");
      // Keep the collapse control while any location is shown in full.
      if (fullNames && lines.length > 0) return;

      let clipped = false;
      for (const line of lines) {
        const width = line.clientWidth;
        const overflow = line.scrollWidth - width;
        if (overflow > 0) clipped = true;
        revealLocationMatch(line, width, overflow);
      }
      if (!clipped && document.activeElement === fullNamesRef.current) inputRef.current?.focus();
      setLocationDisplay(clipped ? "preview" : "unavailable");
    };

    updateToggle();
    const observer = new ResizeObserver(updateToggle);
    observer.observe(results);
    return () => observer.disconnect();
  }, [fullNames, query, recentIds, sessions]);

  useEffect(() => {
    if (!highlighted) return;
    const row = document.getElementById(`session-jump-${highlighted.id}`);
    const results = row?.parentElement;
    if (!row || !results) return;

    // Nearest-edge scrolling can hide the title when the whole row cannot fit.
    row.scrollIntoView({ block: row.offsetHeight > results.clientHeight ? "start" : "nearest" });
  }, [fullNames, highlighted?.id]);

  const handleInputKeyDown = (event: ReactKeyboardEvent<HTMLInputElement>) => {
    if (event.nativeEvent.isComposing) return;
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      if (!candidates.length) return;
      const delta = event.key === "ArrowDown" ? 1 : -1;
      const nextIndex = (activeIndex + delta + candidates.length) % candidates.length;
      setHighlight({ id: candidates[nextIndex].id, keyboard: true });
    } else if (event.key === "Enter" && highlighted) {
      event.preventDefault();
      onPick(highlighted.id);
    }
  };

  return (
    <ModalBackdrop className="session-jump-backdrop" labelledBy="session-jump-title" dismissOnBackdrop onCancel={onClose}>
      <div ref={dialogRef} className="session-jump-dialog">
        <div className="session-jump-heading">
          <div className="session-jump-heading-text">
            <h2 id="session-jump-title">Jump to Session</h2>
            <p className="session-jump-shortcut">
              {shortcut ? (
                <>
                  Shortcut: <kbd>
                    <span aria-hidden="true">{shortcut.visible}</span>
                    <span className="sr-only">{shortcut.spoken}</span>
                  </kbd>
                </>
              ) : (
                shortcutFallbackLabel(shortcut)
              )}
            </p>
          </div>
          <button type="button" onClick={onClose} aria-label="Close Jump to Session">Close</button>
        </div>
        <div id="session-jump-scope" className="session-jump-scope">
          <div className="session-jump-scope-heading">
            <strong>{scopeCopy.heading}</strong>
            {runningOnly && onOpenAllSessions && (
              <button
                type="button"
                data-jump-open-all-sessions
                onClick={() => onOpenAllSessions(query.trim())}
              >
                {openAllSessionsActionLabel(query)}
              </button>
            )}
            {locationDisplay !== "unavailable" && (
              <button
                ref={fullNamesRef}
                type="button"
                aria-controls="session-jump-results"
                aria-pressed={fullNames}
                onClick={() => setLocationDisplay(fullNames ? "preview" : "full")}
              >
                Full names
              </button>
            )}
          </div>
          <span>{scopeCopy.description}</span>
        </div>
        <div className="session-jump-search">
          <input
            id="session-jump-input"
            ref={inputRef}
            type="search"
            role="combobox"
            aria-expanded="true"
            aria-autocomplete="list"
            aria-label="Search sessions"
            aria-controls="session-jump-results"
            aria-describedby="session-jump-scope session-jump-hints"
            aria-activedescendant={highlighted ? `session-jump-${highlighted.id}` : undefined}
            placeholder="Title, branch, tool, or status"
            value={query}
            onChange={event => { setQuery(event.target.value); setHighlight(null); }}
            onKeyDown={handleInputKeyDown}
          />
          {showCount && (
            <output className="session-jump-count" htmlFor="session-jump-input" aria-live="polite" aria-atomic="true">
              {showPosition
                ? `${activeIndex + 1} of ${candidates.length}`
                : <>{candidates.length}<span>{candidates.length === 1 ? " result" : " results"}</span></>}
            </output>
          )}
        </div>
        <ul ref={resultsRef} id="session-jump-results" role="listbox" aria-label="Sessions" data-full-names={fullNames}>
          {candidates.map(session => (
            <li
              key={session.id}
              id={`session-jump-${session.id}`}
              role="option"
              aria-selected={highlighted?.id === session.id}
              onMouseEnter={() => setHighlight({ id: session.id, keyboard: false })}
              onClick={() => onPick(session.id)}
              onKeyDown={(event) => handleOptionKeyDown(event, session.id, onPick)}
            >
              {renderSessionJumpOptionContent(session, harnesses, recent.has(session.id), now, terms)}
            </li>
          ))}
        </ul>
        {candidates.length === 0 && (
          <output className="session-jump-empty">
            {emptyJumpMessage(sourceStatus, sessions.length, runningOnly)}
          </output>
        )}
        <div id="session-jump-hints" className="session-jump-hints">
          {highlighted && (
            <>
              <span><kbd><span aria-hidden="true">↑↓</span><span className="sr-only">Up and Down arrows</span></kbd> Navigate</span>
              <span><kbd>Enter</kbd> Open</span>
            </>
          )}
          <span><kbd>Esc</kbd> Close</span>
        </div>
      </div>
    </ModalBackdrop>
  );
}
