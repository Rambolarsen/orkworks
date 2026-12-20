import { useLayoutEffect, useRef } from "react";
import type { SessionInfo } from "./api";
import { autoArchiveWarningKey, collectNewAutoArchiveWarnings, type AutoArchiveNotificationState } from "./autoArchiveWarning";
import { dismissToast, pushToast } from "./feedback";
import { observeSessionAttention, sessionAlertDelivery } from "./sessionAttentionAlerts";

interface Options {
  scope: string | null;
  sessions: readonly SessionInfo[];
  visibleSessionId: string | null;
  desktopEnabled: boolean;
  dialogOpen: boolean;
  openSession: (id: string) => void;
}

interface ActiveAlert {
  scope: string;
  close: () => void;
}

interface ActiveAttentionAlert extends ActiveAlert {
  delivery: "toast" | "desktop";
}

function pruneAlerts<T extends ActiveAlert>(alerts: Map<string, T>, keep: (key: string, alert: T) => boolean): void {
  for (const [key, alert] of alerts) {
    if (keep(key, alert)) continue;
    alerts.delete(key);
    alert.close();
  }
}

// A late callback must only remove the alert that created it.
function removeCurrentAlert<T>(alerts: Map<string, T>, key: string, alert: T): boolean {
  return alerts.get(key) === alert && alerts.delete(key);
}

export function useSessionAttentionAlerts(options: Options): void {
  const snapshot = useRef<ReturnType<typeof observeSessionAttention>["snapshot"]>(null);
  const autoArchiveState = useRef<AutoArchiveNotificationState | null>(null);
  const activeAutoArchive = useRef(new Map<string, ActiveAlert>());
  const active = useRef(new Map<string, ActiveAttentionAlert>());
  const deferred = useRef(new Set<string>());
  const openSession = useRef(options.openSession);
  const dialogOpenRef = useRef(options.dialogOpen);
  const { scope, sessions, visibleSessionId, desktopEnabled, dialogOpen } = options;

  useLayoutEffect(() => {
    openSession.current = options.openSession;
  }, [options.openSession]);

  useLayoutEffect(() => {
    dialogOpenRef.current = dialogOpen;
  }, [dialogOpen]);

  useLayoutEffect(() => {
    const alerts = active.current;
    const autoArchiveAlerts = activeAutoArchive.current;
    const deferredWaits = deferred.current;
    return () => {
      for (const alert of alerts.values()) alert.close();
      alerts.clear();
      for (const alert of autoArchiveAlerts.values()) alert.close();
      autoArchiveAlerts.clear();
      deferredWaits.clear();
      snapshot.current = null;
      autoArchiveState.current = null;
    };
  }, []);

  useLayoutEffect(() => {
    const notificationScope = desktopEnabled ? scope : null;
    const currentWarningKeys = new Set<string>();
    if (notificationScope !== null) {
      for (const session of sessions) {
        const key = autoArchiveWarningKey(session);
        if (key) currentWarningKeys.add(key);
      }
    }
    pruneAlerts(activeAutoArchive.current, (key, alert) =>
      alert.scope === notificationScope && currentWarningKeys.has(key));
    if (scope === null) autoArchiveState.current = null;
    if (notificationScope === null) return;

    const { state, toNotify } = collectNewAutoArchiveWarnings(autoArchiveState.current, notificationScope, sessions);
    autoArchiveState.current = state;
    for (const session of toNotify) {
      const key = autoArchiveWarningKey(session);
      if (!key) continue;
      const notificationId = crypto.randomUUID();
      const alert: ActiveAlert = {
        scope: notificationScope,
        close: () => {
          void window.orkworks.closeSessionAttentionNotification(notificationId).catch(() => {});
        },
      };
      const complete = (clicked: boolean) => {
        if (removeCurrentAlert(activeAutoArchive.current, key, alert) && clicked && !dialogOpenRef.current) {
          openSession.current(session.id);
        }
      };
      activeAutoArchive.current.set(key, alert);
      void window.orkworks
        .showSessionAttentionNotification(notificationId, "auto_archive_warning")
        .then(complete)
        .catch(() => complete(false));
    }
  }, [scope, sessions, desktopEnabled]);

  useLayoutEffect(() => {
    if (snapshot.current?.scope !== scope) deferred.current.clear();
    const next = observeSessionAttention(snapshot.current, scope, sessions);
    snapshot.current = next.snapshot;
    const focused = document.visibilityState === "visible" && document.hasFocus();
    pruneAlerts(active.current, (id, alert) =>
      !dialogOpen && alert.scope === scope && next.snapshot?.waitingIds.has(id) === true
        && (alert.delivery !== "desktop" || desktopEnabled)
        && (!focused || id !== visibleSessionId));

    if (scope === null) return;
    for (const id of deferred.current) {
      if (!next.snapshot?.waitingIds.has(id)) deferred.current.delete(id);
    }
    // Retain new waits until a dialog can no longer block navigation.
    for (const session of next.newWaits) deferred.current.add(session.id);
    if (dialogOpen || deferred.current.size === 0) return;

    // A session can be renamed while the dialog is open.
    for (const session of sessions) {
      if (!deferred.current.delete(session.id)) continue;
      const delivery = sessionAlertDelivery(session.id, visibleSessionId, focused, desktopEnabled);
      if (!delivery) continue;
      const alert: ActiveAttentionAlert = { scope, delivery, close: () => {} };
      const complete = (clicked: boolean) => {
        if (removeCurrentAlert(active.current, session.id, alert) && clicked) {
          openSession.current(session.id);
        }
      };
      active.current.set(session.id, alert);
      if (delivery === "toast") {
        const id = pushToast("warn", `${session.label} needs you`, 8000, { label: "Open session", run: () => complete(true) });
        alert.close = () => dismissToast(id);
      } else {
        const id = crypto.randomUUID();
        alert.close = () => { void window.orkworks.closeSessionAttentionNotification(id).catch(() => {}); };
        void window.orkworks.showSessionAttentionNotification(id)
          .then(complete)
          .catch(() => complete(false));
      }
    }
  }, [scope, sessions, visibleSessionId, desktopEnabled, dialogOpen]);
}
