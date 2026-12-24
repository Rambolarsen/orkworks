import { useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { PromptDismissals, validDraft, type PromptSuggestion } from "../nextPrompt";
import { promptPlacement } from "../promptPlacement";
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
  const preview = useRef<HTMLButtonElement>(null);
  const editor = useRef<HTMLDialogElement>(null);
  const [draft, setDraft] = useState(suggestion.prompt);
  const [failed, setFailed] = useState(false);
  const [hidden, setHidden] = useState(() => dismissed.has(workspace, id, suggestion.turn));
  const [available, setAvailable] = useState(false);
  const toolbar = terminalHost.closest(".shell-main")?.querySelector(".shell-toolbar .shell-context-scope");

  useLayoutEffect(() => {
    if (!hidden) handle.promptReadiness.presented(suggestion.observedAt);
  }, [handle, hidden, suggestion.observedAt]);

  function eligible() {
    return promptTerminal(id, suggestion.observedAt) === handle && !terminal.options.disableStdin
      && document.hasFocus() && !dismissed.has(workspace, id, suggestion.turn)
      && promptPlacement(terminal, codingTool) !== null;
  }

  useLayoutEffect(() => {
    const button = preview.current;
    const dialog = editor.current;
    if (hidden || !button || !dialog) return;
    function update() {
      if (!button || !dialog) return;
      const position = promptPlacement(terminal, codingTool);
      const focused = document.hasFocus();
      setAvailable(focused && position !== null);
      dialog.style.visibility = focused ? "" : "hidden";
      if (!position && dialog.open) dialog.close();
      button.hidden = true;
      if (!focused || !position || position === "toolbar" || dialog.open
        || !terminalHost.contains(document.activeElement)) return;
      const screen = terminalHost.querySelector(".xterm-screen")?.getBoundingClientRect();
      const shell = button.parentElement?.getBoundingClientRect();
      if (!screen?.width || !screen.height || !shell) return;
      // A column refit can trail a pane resize by a frame. Never paint
      // against the old grid outside the visible terminal.
      const host = terminalHost.getBoundingClientRect();
      if (screen.right > host.right + 1 || screen.bottom > host.bottom + 1) return;
      const width = screen.width / terminal.cols;
      const height = screen.height / terminal.rows;
      Object.assign(button.style, {
        left: screen.left - shell.left + position.column * width + "px",
        top: screen.top - shell.top + position.row * height + "px",
        maxWidth: position.columns * width + "px",
        height: height + "px",
        lineHeight: height + "px",
        fontSize: terminal.options.fontSize + "px",
        fontFamily: terminal.options.fontFamily,
      });
      button.hidden = false;
    }
    const subscriptions = [
      terminal.onRender(update), terminal.onScroll(update), terminal.onResize(update),
      terminal.onSelectionChange(update), terminal.onWriteParsed(update),
    ];
    const observer = new ResizeObserver(update);
    observer.observe(terminalHost);
    window.addEventListener("focus", update, true);
    window.addEventListener("blur", update, true);
    dialog.addEventListener("close", update);
    update();
    return () => {
      subscriptions.forEach(item => item.dispose());
      observer.disconnect();
      window.removeEventListener("focus", update, true);
      window.removeEventListener("blur", update, true);
      dialog.removeEventListener("close", update);
      dialog.close();
    };
  }, [terminal, terminalHost, hidden, codingTool]);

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
      {toolbar && available && createPortal(
        <button type="button" className="next-prompt-toolbar" aria-haspopup="dialog"
          aria-label="Edit next prompt" title={suggestion.prompt} onClick={edit}>
          Next ↗ {suggestion.prompt}
        </button>, toolbar)}
      <button ref={preview} type="button" className="next-prompt-inline" tabIndex={-1}
        title={suggestion.prompt} aria-haspopup="dialog" onMouseDown={event => event.preventDefault()}
        onClick={edit}>↗ {suggestion.prompt}</button>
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
