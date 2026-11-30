import { useEffect, useRef, useState } from "react";
import type { SessionInfo } from "../api";
import type { HarnessConfig } from "../harnessTypes";
import { harnessDisplayName, sessionCodingTool } from "../sessionProviderContext";
import { sessionAttentionStatus } from "../sessionSort";
import { attentionRowLabel, liveAttentionReason } from "../labels";
import { jumpCandidates, sessionJumpLocation } from "../sessionJump";

interface Props {
  sessions: SessionInfo[];
  recentIds: string[];
  harnesses: HarnessConfig[];
  onPick: (id: string) => void;
  onClose: () => void;
}

export default function SessionJumpPicker({ sessions, recentIds, harnesses, onPick, onClose }: Props) {
  const [query, setQuery] = useState("");
  const [highlightedId, setHighlightedId] = useState<string | null>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const candidates = jumpCandidates(sessions, query, recentIds);
  const highlighted = candidates.find(session => session.id === highlightedId) ?? candidates[0] ?? null;
  useEffect(() => inputRef.current?.focus(), []);
  useEffect(() => {
    if (highlighted) document.getElementById(`session-jump-${highlighted.id}`)?.scrollIntoView({ block: "nearest" });
  }, [highlighted?.id]);
  return <div className="session-jump-backdrop" onMouseDown={event => { if (event.target === event.currentTarget) onClose(); }}>
    <div className="session-jump-dialog" role="dialog" aria-modal="true" aria-labelledby="session-jump-title"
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
      <div className="session-jump-heading"><h2 id="session-jump-title">Jump to Session</h2><button type="button" onClick={onClose} aria-label="Close Jump to Session">Close</button></div>
      <input ref={inputRef} type="search" role="combobox" aria-expanded="true" aria-autocomplete="list" aria-label="Search sessions" aria-controls="session-jump-results"
        aria-activedescendant={highlighted ? `session-jump-${highlighted.id}` : undefined}
        placeholder="Search by title, branch, or worktree"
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
      <ul id="session-jump-results" role="listbox" aria-label="Sessions">
        {candidates.map(session => {
          const { branch, worktrees } = sessionJumpLocation(session);
          const location = [
            branch && `Branch: ${branch}`,
            ...worktrees.map(name => `Worktree: ${name}`),
          ].filter(Boolean).join(" · ");
          const status = sessionAttentionStatus(session);
          const statusLabel = attentionRowLabel(status, liveAttentionReason(session, status))
            || (session.sessionState === "archived" ? "Archived" : "Closed");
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
              <span className="session-jump-meta">{harnessDisplayName(harnesses, sessionCodingTool(session))} | {statusLabel}</span>
              {location && <span className="session-jump-meta session-jump-location">{location}</span>}
            </li>
          );
        })}
      </ul>
      {candidates.length === 0 && <p className="session-jump-empty">No matching sessions.</p>}
    </div>
  </div>;
}
