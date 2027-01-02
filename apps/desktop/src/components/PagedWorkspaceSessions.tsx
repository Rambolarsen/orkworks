import { useEffect, useRef, useState, type ReactNode } from "react";
import type { SessionAction } from "../api";
import { buildDeleteConfirmationMessage } from "../deleteConfirmation";
import type { FencedPagedSessionBinding } from "../pagedSessionReads";
import type { PagedSessionActionRequest, PagedSessionResumeRequest } from "../pagedSessionsController";
import type { PagedSessionAction } from "../pagedSessionWire";
import { PagedSessionsSurface, type PagedSearchRequest, type ReadyDetailView } from "./PagedSessionsSurface";
import StorageNotices from "./StorageNotices";

interface PagedWorkspaceSessionsProps {
  /** The list of running sessions. */
  children: ReactNode;
  workspaceIdentity: string;
  activeSessionId: string | null;
  actionsEnabled: boolean;
  openAllRequest?: PagedSearchRequest | null;
  onConsumeOpenAllRequest?: (sequence: number) => void;
  onOpenSession: (id: string) => void;
  onSessionAction?: (id: string, action: SessionAction, token: string) => Promise<void>;
  onResumeSession: (id: string) => unknown;
}

function useSessionReadBinding(workspaceIdentity: string): FencedPagedSessionBinding | null {
  const [binding, setBinding] = useState<FencedPagedSessionBinding | null>(null);
  useEffect(() => window.orkworks.pagedSessionRead?.onFenceEvent(event => {
    setBinding(event.kind === "ready" ? event.binding : null);
  }), []);
  return binding?.workspaceIdentity === workspaceIdentity ? binding : null;
}

/** Splits the height between the rows and the details of the chosen one. */
function useListHeight() {
  const ref = useRef<HTMLDivElement>(null);
  const [height, setHeight] = useState(0);
  useEffect(() => {
    if (!ref.current) return;
    const observer = new ResizeObserver(([entry]) => { if (entry) setHeight(entry.contentRect.height); });
    observer.observe(ref.current);
    return () => observer.disconnect();
  }, []);
  return { ref, listHeight: Math.max(160, Math.round(height * 0.45)) };
}

function confirmAction(detail: Pick<ReadyDetailView, "title" | "organization" | "actions">, action: PagedSessionAction): boolean {
  return action !== "delete" || window.confirm(buildDeleteConfirmationMessage({
    label: detail.title,
    favorited: detail.actions.favorited,
    sessionState: detail.organization.state,
    managedWorktree: detail.actions.managedWorktree,
  }));
}

function AllSessions({ binding, activeSessionId, actionsEnabled, searchRequest, onSearchRequestHandled, onOpenSession, onSessionAction, onResumeSession }:
  Readonly<Omit<PagedWorkspaceSessionsProps, "children" | "workspaceIdentity" | "openAllRequest" | "onConsumeOpenAllRequest"> & {
    binding: FencedPagedSessionBinding | null;
    searchRequest: PagedSearchRequest | null;
    onSearchRequestHandled: (sequence: number) => void;
  }>) {
  const { ref, listHeight } = useListHeight();
  const runAction = async ({ id, action, token }: PagedSessionActionRequest) => {
    if (!token) throw new Error("This session can't be changed right now. Refresh and try again.");
    await onSessionAction?.(id, action, token);
  };
  const resume = async ({ id }: PagedSessionResumeRequest) => { await onResumeSession(id); };
  const initialQuery = searchRequest?.query ? { state: "all" as const, q: searchRequest.query } : undefined;
  return <div ref={ref} className="paged-sessions">
    {binding
      ? <PagedSessionsSurface key={binding.fenceToken} binding={binding} initialQuery={initialQuery}
        searchRequest={searchRequest} onSearchRequestHandled={onSearchRequestHandled}
        initialSelectedId={activeSessionId}
        viewportHeight={listHeight} onOpenSession={onOpenSession} confirmAction={confirmAction}
        executeAction={actionsEnabled && onSessionAction ? runAction : undefined}
        executeResume={actionsEnabled ? resume : undefined} />
      : <p role="status">Connecting to the session database…</p>}
  </div>;
}

/** The sessions of a workspace that keeps them in SQLite: running ones, or all as pages. */
export default function PagedWorkspaceSessions({ children, workspaceIdentity, openAllRequest = null, onConsumeOpenAllRequest, ...props }: Readonly<PagedWorkspaceSessionsProps>) {
  const [view, setView] = useState<"running" | "all">(() => openAllRequest ? "all" : "running");
  const [searchRequest, setSearchRequest] = useState<PagedSearchRequest | null>(openAllRequest);
  const lastSequenceRef = useRef<number | null>(openAllRequest?.sequence ?? null);
  useEffect(() => {
    if (!openAllRequest || openAllRequest.sequence === lastSequenceRef.current) return;
    lastSequenceRef.current = openAllRequest.sequence;
    setSearchRequest(openAllRequest);
    setView("all");
  }, [openAllRequest]);
  const consumeSearchRequest = (sequence: number) => {
    setSearchRequest(previous => previous?.sequence === sequence ? null : previous);
    onConsumeOpenAllRequest?.(sequence);
  };
  const selectManualView = (nextView: "running" | "all") => {
    const pendingSequence = searchRequest?.sequence ?? openAllRequest?.sequence ?? null;
    setSearchRequest(null);
    if (pendingSequence !== null) onConsumeOpenAllRequest?.(pendingSequence);
    setView(nextView);
  };
  const binding = useSessionReadBinding(workspaceIdentity);
  return <>
    {binding && <StorageNotices key={binding.fenceToken} backendUrl={binding.backendUrl} />}
    <div className="session-view-switch" role="group" aria-label="Sessions shown">
      <button type="button" aria-pressed={view === "running"} onClick={() => selectManualView("running")}>Running</button>
      <button type="button" aria-pressed={view === "all"} onClick={() => selectManualView("all")}>All sessions</button>
    </div>
    {view === "running" ? children : <AllSessions binding={binding} searchRequest={searchRequest} onSearchRequestHandled={consumeSearchRequest} {...props} />}
  </>;
}
