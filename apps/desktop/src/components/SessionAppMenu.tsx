import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { ChevronDown, ExternalLink } from "lucide-react";
import HarnessIcon from "./HarnessIcon";
import type { SessionInfo } from "../api";
import { useCompactPopover } from "../useCompactPopover";

type Destination = "native" | "vscode";
type Availability = { label: string; available: boolean; reason?: string; installed?: boolean };

export default function SessionAppMenu({ workspacePath, session, disabled, compact = false }: { workspacePath: string; session: SessionInfo; disabled: boolean; compact?: boolean }) {
  const sessionId = session.id;
  const cwd = session.cwd;
  const worktreeRoot = session.worktreeBinding?.root;
  const locationPending = session.enrichment?.state === "pending";
  const [resolvedLocation, setResolvedLocation] = useState({ cwd, worktreeRoot });
  const [open, setOpen] = useState(false);
  const [availability, setAvailability] = useState<Availability | null>(null);
  const [folderAvailability, setFolderAvailability] = useState<Availability | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [opening, setOpening] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  const intent = useRef(0);
  const refreshAvailability = useRef<(() => void) | null>(null);
  const panelId = useId();
  useCompactPopover(open && compact, trigger, panel, "end");

  useLayoutEffect(() => {
    // Pending status rows omit location. Keep the last resolved location as
    // the warm-check key until a later row supplies a real change.
    if (!locationPending && (cwd !== resolvedLocation.cwd || worktreeRoot !== resolvedLocation.worktreeRoot)) {
      setResolvedLocation({ cwd, worktreeRoot });
    }
  }, [cwd, locationPending, resolvedLocation, worktreeRoot]);

  useLayoutEffect(() => {
    setAvailability(null);
    setFolderAvailability(null);
    setError(null);
    if (disabled) return;

    const pending = new Map<Destination, number>();
    const freshUntil = new Map<Destination, number>();
    let current = true;
    const warmTimer = window.setTimeout(refresh, 250);
    refreshAvailability.current = refresh;

    function refresh() {
      window.clearTimeout(warmTimer);
      for (const destination of ["native", "vscode"] as const) {
        if (pending.has(destination) || (freshUntil.get(destination) ?? 0) > Date.now()) continue;

        let settled = false;
        const finish = (value: Availability, message?: string) => {
          if (!current || settled) return;
          settled = true;
          window.clearTimeout(timer);
          pending.delete(destination);
          if (message) freshUntil.delete(destination);
          else freshUntil.set(destination, Date.now() + 60_000);
          (destination === "native" ? setAvailability : setFolderAvailability)(value);
          if (message) setError(message);
        };
        const fail = (reason: unknown) => finish({
          label: destination === "vscode" ? "Visual Studio Code"
            : session.harnessId === "codex" ? "ChatGPT" : session.harnessId === "claude-code" ? "Claude" : "Native application",
          available: false,
        }, reason instanceof Error && reason.message ? reason.message : "Couldn't check the desktop application.");
        const timer = window.setTimeout(() => fail(new Error("Application check timed out. Close and reopen this menu to try again.")), 15_000);
        pending.set(destination, timer);
        try {
          void window.orkworks.inspectSessionApp(workspacePath, sessionId, destination)
            .then(value => finish(value), fail);
        } catch (error) {
          fail(error);
        }
      }
    }

    return () => {
      current = false;
      refreshAvailability.current = null;
      window.clearTimeout(warmTimer);
      pending.forEach(timer => window.clearTimeout(timer));
    };
  }, [disabled, workspacePath, sessionId, session.harnessId, session.resume?.harnessSessionId, session.lifecycle, resolvedLocation]);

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
        if (!open) {
          setError(null);
          refreshAvailability.current?.();
        }
        setOpen(!open);
      }}><ExternalLink size={14} aria-hidden="true" />Open in…<ChevronDown size={13} aria-hidden="true" /></button>
    {open && <div ref={panel} id={panelId} className="session-app-popover" role="group" aria-label="Open session in application">
      <button type="button" data-session-app-open disabled={!availability?.available || opening || disabled} onClick={() => void launch()}>
        <span aria-hidden="true"><HarnessIcon tool={session.harnessId} size={16} /></span>
        {opening ? "Opening…" : availability ? `Open in ${availability.label}` : "Checking application…"}
      </button>
      {availability?.reason && <p>{availability.reason}</p>}
      {folderAvailability?.installed && <>
        <button type="button" data-session-app-vscode disabled={!folderAvailability.available || opening || disabled} onClick={() => void launch("vscode")}>
          <svg width="16" height="16" viewBox="0 0 24 24" aria-hidden="true" fill="currentColor">
            <path d="M17.5 2 6.2 10.2 2.8 7.7 1 8.7v6.6l1.8 1 3.4-2.5L17.5 22l5.5-2.7V4.7L17.5 2ZM4.8 12 2.8 13.5v-3L4.8 12Zm12.7-5.1v10.2L9.5 12l8-5.1Z" />
          </svg>
          <span className="session-app-destination">Visual Studio Code<small>Open project folder</small></span>
        </button>
        {folderAvailability.reason && <p>{folderAvailability.reason}</p>}
      </>}
      {error && <p role="alert">{error}</p>}
    </div>}
  </div>;
}
