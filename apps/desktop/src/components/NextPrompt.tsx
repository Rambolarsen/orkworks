import { useLayoutEffect, useRef, useState } from "react";
import { dismissForData, PromptDismissals, validDraft, type PromptSuggestion } from "../nextPrompt";
import { getTerminal } from "../terminalStore";

const dismissed = new PromptDismissals();

interface Props {
  sessionId: string;
  workspace: string;
  suggestion: PromptSuggestion;
}

export default function NextPrompt({ sessionId, workspace, suggestion }: Props) {
  const row = useRef<HTMLDivElement>(null);
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState(suggestion.prompt);
  const [failed, setFailed] = useState(false);
  const [hidden, setHidden] = useState(() => dismissed.has(workspace, sessionId, suggestion.turn));
  const [focused, setFocused] = useState(document.hasFocus());

  useLayoutEffect(() => {
    if (hidden) return;
    const host = row.current?.parentElement;
    const terminal = getTerminal(sessionId)?.terminal;
    if (!host || !terminal) return;
    function hideOnInput(event: Event) {
      if (event.target instanceof Node && row.current?.contains(event.target)) return;
      dismiss();
    }
    function dismiss() {
      dismissed.hide(workspace, sessionId, suggestion.turn);
      setHidden(true);
    }
    function updateFocus() { setFocused(document.hasFocus()); }
    const subscription = terminal.onData(data => { if (dismissForData(data)) dismiss(); });
    const events = ["beforeinput", "compositionstart", "paste", "drop"];
    for (const name of events) host.addEventListener(name, hideOnInput, true);
    window.addEventListener("focus", updateFocus);
    window.addEventListener("blur", updateFocus);
    return () => {
      subscription.dispose();
      for (const name of events) host.removeEventListener(name, hideOnInput, true);
      window.removeEventListener("focus", updateFocus);
      window.removeEventListener("blur", updateFocus);
    };
  }, [hidden, workspace, sessionId, suggestion.turn]);

  if (hidden) return null;

  function dismiss() {
    dismissed.hide(workspace, sessionId, suggestion.turn);
    setHidden(true);
    getTerminal(sessionId)?.terminal.focus();
  }

  async function copy() {
    const handle = getTerminal(sessionId);
    if (!handle || handle.disposed || handle.ended || handle.unavailable || !document.hasFocus()
      || !row.current?.isConnected || dismissed.has(workspace, sessionId, suggestion.turn)
      || !validDraft(draft)) return;
    try {
      if (window.orkworks?.copyToClipboard) await window.orkworks.copyToClipboard(draft);
      else await navigator.clipboard.writeText(draft);
      if (row.current?.contains(document.activeElement)) dismiss();
    } catch {
      setFailed(true);
    }
  }

  return (
    <div ref={row} className="next-prompt" hidden={!focused} role="group" aria-label="Next prompt"
      onClick={event => event.stopPropagation()}>
      <strong>Next prompt</strong>
      {editing ? (
        <input aria-label="Edit suggested prompt" autoFocus value={draft}
          onChange={event => setDraft(event.target.value)}
          onKeyDown={event => {
            event.stopPropagation();
            if (event.key === "Escape" && !event.nativeEvent.isComposing) dismiss();
          }} />
      ) : (
        <span title={suggestion.reason}>{suggestion.prompt}</span>
      )}
      {failed && <span role="alert">Copy failed. Select the text to copy manually.</span>}
      {editing
        ? <button type="button" disabled={!validDraft(draft)} onClick={() => void copy()}>Copy</button>
        : <button type="button" onClick={() => setEditing(true)}>Edit</button>}
      <button type="button" onClick={dismiss}>Dismiss</button>
    </div>
  );
}
