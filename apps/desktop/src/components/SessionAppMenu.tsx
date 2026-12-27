import { useEffect, useId, useRef, useState } from "react";
import { ChevronDown, ExternalLink } from "lucide-react";
import HarnessIcon from "./HarnessIcon";
import type { SessionInfo } from "../api";
import { useCompactPopover } from "../useCompactPopover";

type Destination = "native" | "vscode";
function nativeDestination(session: SessionInfo, builtin: boolean): { label: string; available: boolean; reason?: string } {
  const apps = window.orkworks.sessionApps;
  const claude = session.harnessId === "claude-code";
  const label = claude ? "Claude" : session.harnessId === "codex" ? "ChatGPT" : "Native application";
  const unavailable = (reason: string) => ({ label, available: false, reason });
  if (!claude && session.harnessId !== "codex") return unavailable("This coding tool has no supported desktop destination.");
  if (!/^[a-f0-9]{8}(-[a-f0-9]{4}){3}-[a-f0-9]{12}$/i.test(session.resume?.harnessSessionId ?? "")) {
    return unavailable("The exact native session ID has not been captured.");
  }
  if (!builtin) return unavailable("Desktop opening is not verified for this coding-tool configuration.");
  if (!apps) return unavailable("Restart OrkWorks to enable desktop application detection.");
  if (claude && !apps.claudeSupported) return unavailable("Claude desktop handoff requires macOS or x64 Windows.");
  if (claude && session.lifecycle !== "dead") return unavailable("Close this session in OrkWorks first to open it in Claude.");
  if (claude && !session.cwd) return unavailable("The session directory is unavailable.");
  if (!(claude ? apps.claude : apps.codex)) return unavailable(`${label} has no registered application link handler. Restart OrkWorks after installation.`);
  return { label, available: true };
}

export default function SessionAppMenu({ workspacePath, session, builtin, disabled, compact = false }: {
  workspacePath: string; session: SessionInfo; builtin: boolean; disabled: boolean; compact?: boolean;
}) {
  const sessionId = session.id;
  const availability = nativeDestination(session, builtin);
  const folderAvailable = !!(session.worktreeBinding == null ? session.cwd : session.worktreeBinding.root);
  const [open, setOpen] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [opening, setOpening] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  const intent = useRef(0);
  const panelId = useId();
  useCompactPopover(open && compact, trigger, panel, "end");

  useEffect(() => {
    if (!open || disabled) return;
    const outside = (event: PointerEvent) => {
      if (!root.current?.contains(event.target as Node)) setOpen(false);
    };
    document.addEventListener("pointerdown", outside);
    return () => { document.removeEventListener("pointerdown", outside); };
  }, [open, disabled, workspacePath, sessionId]);
  useEffect(() => () => { intent.current++; }, []);

  async function launch(destination: Destination = "native") {
    const request = ++intent.current;
    setOpening(true);
    setError(null);
    try {
      await window.orkworks.openSessionApp(workspacePath, sessionId, destination);
      if (request !== intent.current) return;
      setOpen(false);
      trigger.current?.focus();
    } catch (reason) {
      if (request === intent.current) setError(reason instanceof Error ? reason.message : "Couldn't open this session.");
    } finally {
      if (request === intent.current) setOpening(false);
    }
  }

  return <div ref={root} className="session-app-menu" onKeyDown={event => {
    if (event.key !== "Escape" || !open) return;
    event.preventDefault(); event.stopPropagation();
    setOpen(false); trigger.current?.focus();
  }} onBlur={event => {
    if (!event.currentTarget.contains(event.relatedTarget as Node | null)) setOpen(false);
  }}>
    <button ref={trigger} type="button" data-session-app-trigger aria-expanded={open} aria-controls={open ? panelId : undefined}
      disabled={disabled} onClick={() => {
        if (!open) setError(null);
        setOpen(!open);
      }}><ExternalLink size={14} aria-hidden="true" />Open in…<ChevronDown size={13} aria-hidden="true" /></button>
    {open && <div ref={panel} id={panelId} className="session-app-popover" role="group" aria-label="Open session in application">
      <button type="button" data-session-app-open disabled={!availability.available || opening || disabled} onClick={() => void launch()}>
        <span aria-hidden="true"><HarnessIcon tool={session.harnessId} size={16} /></span>
        {opening ? "Opening…" : `Open in ${availability.label}`}
      </button>
      {availability.reason && <p>{availability.reason}</p>}
      {window.orkworks.sessionApps?.vscode && <>
        <button type="button" data-session-app-vscode disabled={!folderAvailable || opening || disabled} onClick={() => void launch("vscode")}>
          <svg width="16" height="16" viewBox="0 0 24 24" aria-hidden="true" fill="currentColor">
            <path d="M17.5 2 6.2 10.2 2.8 7.7 1 8.7v6.6l1.8 1 3.4-2.5L17.5 22l5.5-2.7V4.7L17.5 2ZM4.8 12 2.8 13.5v-3L4.8 12Zm12.7-5.1v10.2L9.5 12l8-5.1Z" />
          </svg>
          <span className="session-app-destination">Visual Studio Code<small>Open project folder</small></span>
        </button>
        {!folderAvailable && <p>The session project directory is unavailable.</p>}
      </>}
      {error && <p role="alert">{error}</p>}
    </div>}
  </div>;
}
