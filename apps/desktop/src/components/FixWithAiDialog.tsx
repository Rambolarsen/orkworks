import { unverifiedAdviceWarning } from '../advice.ts';
import { useEffect, useRef, useState } from "react";

export interface FixTargetSessionOption {
  id: string;
  label: string;
  toolLabel?: string;
}

interface FixWithAiDialogProps {
  initialPrompt: string;
  promptReadOnly?: boolean;
  unverifiedAdvice?: boolean;
  title?: string;
  confirmLabel?: string;
  targetSessions: readonly FixTargetSessionOption[];
  initialTargetSessionId: string | null;
  onConfirm: (prompt: string, targetSessionId: string) => void;
  onCancel: () => void;
}

export default function FixWithAiDialog({
  initialPrompt,
  promptReadOnly = false,
  unverifiedAdvice = false,
  title = "Fix with AI",
  confirmLabel = "Send to session",
  targetSessions,
  initialTargetSessionId,
  onConfirm,
  onCancel,
}: FixWithAiDialogProps) {
  const [prompt, setPrompt] = useState(initialPrompt);
  const [selectedSessionId, setSelectedSessionId] = useState<string>(initialTargetSessionId ?? "");
  const targetSelectRef = useRef<HTMLSelectElement>(null);
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const cancelButtonRef = useRef<HTMLButtonElement>(null);

  const selectedTargetAvailable = Boolean(selectedSessionId)
    && targetSessions.some((session) => session.id === selectedSessionId);
  const selectedTargetLost = Boolean(selectedSessionId) && !selectedTargetAvailable;
  const selectValue = selectedTargetAvailable ? selectedSessionId : "";

  useEffect(() => {
    if (initialTargetSessionId) {
      textareaRef.current?.focus();
    } else if (targetSessions.length > 0) {
      targetSelectRef.current?.focus();
    } else {
      cancelButtonRef.current?.focus();
    }
  }, [initialTargetSessionId]);

  useEffect(() => {
    if (targetSessions.length === 0 && (document.activeElement === targetSelectRef.current || document.activeElement === document.body)) {
      cancelButtonRef.current?.focus();
    }
  }, [targetSessions.length]);

  useEffect(() => {
    function onDocKeyDown(e: KeyboardEvent) {
      if (e.key === "Escape" && !document.querySelector("dialog:modal")) {
        e.preventDefault();
        onCancel();
      }
    }
    document.addEventListener("keydown", onDocKeyDown);
    return () => document.removeEventListener("keydown", onDocKeyDown);
  }, [onCancel]);

  function handleKeyDown(e: React.KeyboardEvent) {
    if (e.key === "Tab") {
      const container = e.currentTarget as HTMLElement;
      const focusable = container.querySelectorAll<HTMLElement>(
        "select:not([disabled]), textarea:not([disabled]), button:not([disabled])"
      );
      if (focusable.length === 0) return;
      const first = focusable[0];
      const last = focusable[focusable.length - 1];
      if (e.shiftKey && document.activeElement === first) {
        e.preventDefault();
        last.focus();
      } else if (!e.shiftKey && document.activeElement === last) {
        e.preventDefault();
        first.focus();
      }
    }
  }

  return (
    <div className="new-session-backdrop" role="presentation" onKeyDown={handleKeyDown}>
      <section className="new-session-dialog" role="dialog" aria-modal="true" aria-labelledby="fix-with-ai-title">
        <header className="new-session-header">
          <h2 id="fix-with-ai-title">{title}</h2>
        </header>

        <div className="new-session-body">
          {unverifiedAdvice && <p className="advice-warning" role="note">{unverifiedAdviceWarning}</p>}
          <div className="new-session-row">
            <label className="new-session-label" htmlFor="fix-with-ai-target-session">Target session</label>
            <select
              ref={targetSelectRef}
              id="fix-with-ai-target-session"
              className="new-session-select"
              value={selectValue}
              disabled={targetSessions.length === 0}
              onChange={(e) => setSelectedSessionId(e.target.value)}
            >
              {(!selectedTargetAvailable || initialTargetSessionId === null) && (
                <option value="">Choose a live coding-tool session…</option>
              )}
              {targetSessions.map((session) => (
                <option key={session.id} value={session.id}>
                  {session.toolLabel ? `${session.label} (${session.toolLabel})` : session.label}
                </option>
              ))}
            </select>
          </div>
          {targetSessions.length === 0 ? (
            <p className="new-session-launch-error" role="alert">
              No live coding-tool sessions are available in this workspace.
            </p>
          ) : selectedTargetLost ? (
            <p className="new-session-launch-error" role="alert">
              The selected session is no longer live. Choose another live coding-tool session.
            </p>
          ) : !selectedTargetAvailable ? (
            <p className="fix-with-ai-target-hint">
              Select a live coding-tool session to receive this prompt.
            </p>
          ) : null}
          <div className="new-session-row new-session-row--prompt">
            <label className="new-session-label" htmlFor="fix-with-ai-prompt">Prompt</label>
            <textarea
              ref={textareaRef}
              id="fix-with-ai-prompt"
              className="new-session-textarea"
              value={prompt}
              onChange={(e) => setPrompt(e.target.value)}
              readOnly={promptReadOnly}
              rows={8}
            />
          </div>
        </div>

        <footer className="new-session-footer">
          <button ref={cancelButtonRef} type="button" className="new-session-cancel" onClick={onCancel}>Cancel</button>
          <button
            type="button"
            className="new-session-confirm"
            disabled={!selectedTargetAvailable}
            onClick={() => {
              if (selectedTargetAvailable) onConfirm(prompt, selectedSessionId);
            }}
          >
            {confirmLabel}
          </button>
        </footer>
      </section>
    </div>
  );
}
