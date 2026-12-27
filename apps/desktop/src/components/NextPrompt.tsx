import { useLayoutEffect, useRef, useState } from "react";
import { PromptDismissals, validDraft, type PromptSuggestion } from "../nextPrompt";
import { promptRowState, promptPlacement } from "../promptPlacement";
import { promptTerminal, type TerminalHandle } from "../terminalStore";

const dismissed = new PromptDismissals();

interface Props {
  handle: TerminalHandle;
  codingTool?: string;
  workspace: string;
  suggestion: PromptSuggestion;
}

export default function NextPrompt({ handle, codingTool, workspace, suggestion }: Props) {
  const { id, terminal, terminalHost } = handle;
  const row = useRef<HTMLDivElement>(null);
  const editor = useRef<HTMLDialogElement>(null);
  const [draft, setDraft] = useState(suggestion.prompt);
  const [failed, setFailed] = useState(false);
  const [hidden, setHidden] = useState(() => dismissed.has(workspace, id, suggestion.turn));
  const { observedAt, outputCursor, turn } = suggestion;

  function eligible() {
    return promptTerminal(id, observedAt, outputCursor) === handle && !terminal.options.disableStdin
      && document.hasFocus() && !dismissed.has(workspace, id, suggestion.turn)
      && promptPlacement(terminal, codingTool) !== null;
  }

  useLayoutEffect(() => {
    const controls = row.current;
    const dialog = editor.current;
    if (hidden || !controls || !dialog) return;
    function onBlur(event: FocusEvent) {
      refresh(event.relatedTarget instanceof Node ? event.relatedTarget : null);
    }
    function update() {
      refresh(document.activeElement);
    }
    function refresh(target: Node | null) {
      if (!controls || !dialog) return;
      const ready = eligible();
      dialog.style.visibility = document.hasFocus() ? "" : "hidden";
      if (!ready && document.hasFocus() && dialog.open) dialog.close();
      const state = promptRowState(ready && !dialog.open, terminalHost, controls, target);
      controls.hidden = state === "hidden";
      controls.dataset.visibility = state;
      if (state === "visible") handle.promptReadiness.countPrompt(observedAt, "displayed");
    }
    const subscriptions = [
      terminal.onRender(update), terminal.onScroll(update), terminal.onResize(update),
      terminal.onSelectionChange(update), terminal.onWriteParsed(update),
    ];
    const observer = new ResizeObserver(update);
    observer.observe(terminalHost);
    window.addEventListener("focus", update, true);
    window.addEventListener("blur", onBlur, true);
    dialog.addEventListener("close", update);
    update();
    return () => {
      subscriptions.forEach(item => item.dispose());
      observer.disconnect();
      window.removeEventListener("focus", update, true);
      window.removeEventListener("blur", onBlur, true);
      dialog.removeEventListener("close", update);
      dialog.close();
    };
  }, [handle, terminal, terminalHost, hidden, codingTool, observedAt, outputCursor, turn, workspace, id]);

  if (hidden) return null;

  function dismiss() {
    dismissed.hide(workspace, id, suggestion.turn);
    editor.current?.close();
    setHidden(true);
    terminal.focus();
  }

  function edit() {
    if (eligible()) editor.current?.showModal();
  }

  async function copy() {
    const dialog = editor.current;
    if (!dialog?.open || !eligible() || !validDraft(draft)) return;
    try {
      if (window.orkworks?.copyToClipboard) await window.orkworks.copyToClipboard(draft);
      else await navigator.clipboard.writeText(draft);
      if (dialog.open && dialog.isConnected && eligible()) dismiss();
    } catch {
      setFailed(true);
    }
  }

  return (
    <div className="next-prompt" onClick={event => event.stopPropagation()}>
      <div className="next-prompt-row" ref={row} hidden>
        <button type="button" aria-haspopup="dialog" title={suggestion.prompt}
          aria-label={`Edit next prompt: ${suggestion.prompt}`} onClick={edit}>
          <span aria-hidden="true">↗</span> {suggestion.prompt}
        </button>
        <button type="button" aria-label="Dismiss next prompt" onClick={dismiss}>×</button>
      </div>
      <dialog ref={editor} aria-label="Edit next prompt" onKeyDown={event => event.stopPropagation()}
        onClose={() => { if (editor.current?.isConnected && eligible()) terminal.focus(); }}>
        <strong>Next prompt</strong>
        <p>{suggestion.reason}</p>
        <textarea aria-label="Edit suggested prompt" rows={4} value={draft}
          onChange={event => setDraft(event.target.value)} />
        {!validDraft(draft) && <p role="alert">Use one line of 1–240 visible characters.</p>}
        {failed && <p role="alert">Copy failed. Select the text to copy manually.</p>}
        <div className="next-prompt-actions">
          <button type="button" onClick={dismiss}>Dismiss</button>
          <button type="button" onClick={() => editor.current?.close()}>Back</button>
          <button type="button" disabled={!validDraft(draft)} onClick={() => void copy()}>Copy prompt</button>
        </div>
      </dialog>
    </div>
  );
}
