import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { SessionInfo } from "../api";
import type { HarnessConfig } from "../harnessTypes";
import type { formatHotkeyLabel } from "../hotkeyLabel";
import type { ActionsSourceStatus } from "../actionsOverview";
import { harnessDisplayName, sessionCodingTool } from "../sessionProviderContext";
import { sessionAttentionStatus } from "../sessionSort";
import { attentionRowLabel, liveAttentionReason } from "../labels";
import { jumpCandidates, sessionJumpLocation, SESSION_LIST_FILTER_LABELS, type SessionListFilter } from "../sessionJump";
import { isHistoricalSession } from "../sessionRuntimeState";
import ModalBackdrop from "./ModalBackdrop";

interface Props {
  sessions: SessionInfo[];
  recentIds: string[];
  harnesses: HarnessConfig[];
  filter: SessionListFilter;
  shortcut?: ReturnType<typeof formatHotkeyLabel> | null;
  sourceStatus?: ActionsSourceStatus;
  onPick: (id: string) => void;
  onClose: () => void;
}

export default function SessionJumpPicker({ sessions, recentIds, harnesses, filter, shortcut, sourceStatus, onPick, onClose }: Props) {
  const [query, setQuery] = useState("");
  const [highlightedId, setHighlightedId] = useState<string | null>(null);
  const [locationDisplay, setLocationDisplay] = useState<"unavailable" | "preview" | "full">("unavailable");
  const fullNames = locationDisplay === "full";
  const inputRef = useRef<HTMLInputElement>(null);
  const fullNamesRef = useRef<HTMLButtonElement>(null);
  const resultsRef = useRef<HTMLUListElement>(null);
  const candidates = jumpCandidates(sessions, query, recentIds);
  const scopeLabel = SESSION_LIST_FILTER_LABELS[filter];
  const sourceHint = sourceStatus === "partial" ? "The session list is incomplete."
    : candidates.length > 0 && sourceStatus === "unavailable" ? "Session list is unavailable; showing loaded sessions."
    : candidates.length > 0 && sourceStatus === "loading" ? "Session list is loading; showing loaded sessions." : "";
  const recent = new Set(recentIds);
  const highlighted = candidates.find(session => session.id === highlightedId) ?? candidates[0] ?? null;
  useEffect(() => inputRef.current?.focus(), []);
  useLayoutEffect(() => {
    const results = resultsRef.current;
    if (!results) return;

    const updateToggle = () => {
      const lines = results.querySelectorAll<HTMLElement>(".session-jump-location > span");
      // Keep the collapse control while any location is shown in full.
      if (fullNames && lines.length > 0) return;

      const clipped = Array.from(lines).some(line => line.scrollWidth > line.clientWidth);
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
  return <ModalBackdrop className="session-jump-backdrop" labelledBy="session-jump-title" dismissOnBackdrop onCancel={onClose}>
    <div className="session-jump-dialog"
      onKeyDown={event => {
        if (event.nativeEvent.isComposing) return;
        if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); onClose(); return; }
        if (event.key === "Tab") {
          const buttons = Array.from(event.currentTarget.querySelectorAll<HTMLElement>('input, button:not(:disabled)'));
          const current = buttons.indexOf(document.activeElement as HTMLElement);
          if (!event.shiftKey && current === buttons.length - 1) { event.preventDefault(); buttons[0]?.focus(); }
          else if (event.shiftKey && current === 0) { event.preventDefault(); buttons[buttons.length - 1]?.focus(); }
        }
      }}>
      <div className="session-jump-heading">
        <div className="session-jump-heading-text">
          <h2 id="session-jump-title">Jump to Session</h2>
          <p className="session-jump-shortcut">{shortcut
            ? <>Shortcut: <kbd>
                <span aria-hidden="true">{shortcut.visible}</span>
                <span className="sr-only">{shortcut.spoken}</span>
              </kbd></>
            : shortcut === null ? "Shortcut not set (Settings > Hotkeys)" : "Shortcut unavailable"}</p>
        </div>
        <button type="button" onClick={onClose} aria-label="Close Jump to Session">Close</button>
      </div>
      <div id="session-jump-scope" className="session-jump-scope">
        <div className="session-jump-scope-heading">
          <strong>State: {scopeLabel}</strong>
          {locationDisplay !== "unavailable" && <button ref={fullNamesRef} type="button"
            aria-controls="session-jump-results" aria-pressed={fullNames}
            onClick={() => setLocationDisplay(fullNames ? "preview" : "full")}>Full names</button>}
        </div>
        <span>Loaded sessions in this view. Change State in Sessions {filter === "all" ? "to search archives." : "for another view."} {sourceHint}</span>
      </div>
      <input ref={inputRef} type="search" role="combobox" aria-expanded="true" aria-autocomplete="list" aria-label="Search sessions" aria-controls="session-jump-results" aria-describedby="session-jump-scope"
        aria-activedescendant={highlighted ? `session-jump-${highlighted.id}` : undefined}
        placeholder="Title, branch, or worktree"
        value={query} onChange={event => { setQuery(event.target.value); setHighlightedId(null); }}
        onKeyDown={event => {
          if (event.nativeEvent.isComposing) return;
          if (event.key === "ArrowDown" || event.key === "ArrowUp") {
            event.preventDefault();
            if (!candidates.length) return;
            const index = candidates.findIndex(session => session.id === highlighted?.id);
            const delta = event.key === "ArrowDown" ? 1 : -1;
            setHighlightedId(candidates[(index + delta + candidates.length) % candidates.length].id);
          } else if (event.key === "Enter" && highlighted) {
            event.preventDefault(); onPick(highlighted.id);
          }
        }} />
      <ul ref={resultsRef} id="session-jump-results" role="listbox" aria-label="Sessions" data-full-names={fullNames}>
        {candidates.map(session => {
          const { branch, worktrees } = sessionJumpLocation(session);
          const historical = isHistoricalSession(session) || session.sessionState === "closed";
          const status = historical ? session.terminalOutcome ?? "neutral" : sessionAttentionStatus(session);
          const attention = attentionRowLabel(status, historical ? undefined : liveAttentionReason(session, status));
          const statusLabel = historical
            ? [session.sessionState === "archived" ? "Archived" : "Closed", attention].filter(Boolean).join(" | ")
            : attention || "Unknown";
          return (
            <li
              key={session.id}
              id={`session-jump-${session.id}`}
              role="option"
              aria-selected={highlighted?.id === session.id}
              onMouseEnter={() => setHighlightedId(session.id)}
              onClick={() => onPick(session.id)}
            >
              <span className="session-jump-title">{session.label}</span>
              <span className="session-jump-meta">{harnessDisplayName(harnesses, sessionCodingTool(session))} | {statusLabel}
                {recent.has(session.id) && <> | <span className="session-jump-recent">Recent</span></>}
              </span>
              {(branch || worktrees.length > 0) && <span className="session-jump-meta session-jump-location">
                {branch && <span>Branch: {branch}</span>}
                {worktrees.length > 0 && <span>Worktree: {worktrees.join(" · ")}</span>}
              </span>}
            </li>
          );
        })}
      </ul>
      {candidates.length === 0 && <p className="session-jump-empty" role="status">
        {sourceStatus === "loading" ? "Session list is loading."
          : sourceStatus === "unavailable" ? "Session list is unavailable."
          : sourceStatus === "partial" ? `No matching loaded sessions in ${scopeLabel}.`
          : sessions.length === 0 ? `No sessions in ${scopeLabel}.`
          : `No matching sessions in ${scopeLabel}. Try another search.`}
      </p>}
    </div>
  </ModalBackdrop>;
}
