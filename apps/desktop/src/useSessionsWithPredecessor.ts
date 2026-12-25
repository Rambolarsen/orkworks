import { useEffect, useMemo, useState } from "react";
import { listSessions, type SessionInfo } from "./api";
import { startAbortablePolling } from "./sessionPolling";

/**
 * A SQLite workspace lists no other ended session than the selected one. A
 * continuation still needs the session it came from, to name it and to recover
 * its handover, so that one is read separately while the continuation is shown.
 */
export function useSessionsWithPredecessor(
  sessions: SessionInfo[],
  activeSessionId: string | null,
  isPaged: boolean,
  workspaceGeneration: number,
): SessionInfo[] {
  const [predecessor, setPredecessor] = useState<SessionInfo | null>(null);
  const id = isPaged
    ? sessions.find(session => session.id === activeSessionId)?.continuationLineage?.predecessorSessionId ?? null
    : null;
  const unlistedId = id !== null && !sessions.some(session => session.id === id) ? id : null;

  useEffect(() => {
    setPredecessor(null);
    if (unlistedId === null) return;
    const poller = startAbortablePolling(async signal => {
      const listed = await listSessions(await window.orkworks.getBackendUrl(), unlistedId);
      if (signal.aborted) return;
      setPredecessor(listed.find(session => session.id === unlistedId) ?? null);
      poller.stop();
    });
    return () => poller.stop();
  }, [unlistedId, workspaceGeneration]);

  return useMemo(
    () => predecessor && predecessor.id === unlistedId ? [...sessions, predecessor] : sessions,
    [sessions, predecessor, unlistedId],
  );
}
