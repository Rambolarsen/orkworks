import { useEffect, useState } from "react";
import type { SessionInfo } from "../api";
import { createPeonHealthMonitor } from "../peonHealthMonitor";
import WorkspaceAlerts from "./WorkspaceAlerts";

type Props = Readonly<{
  sessions: readonly SessionInfo[];
  settingsOpen: boolean;
  onReview: () => void;
}>;

export default function PeonHealthNotice({ sessions, settingsOpen, onReview }: Props) {
  const [observe] = useState(createPeonHealthMonitor);
  const [message, setMessage] = useState<string | null>(null);
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    function refresh() {
      const result = observe(sessions, Date.now());
      setMessage(result.message);
      if (result.nextCheckAt !== null) {
        timer = setTimeout(refresh, Math.max(1, result.nextCheckAt - Date.now()));
      }
    }
    refresh();
    return () => clearTimeout(timer);
  }, [sessions, observe]);

  return !settingsOpen && message ? <WorkspaceAlerts alerts={[{
    key: "peon-health",
    text: message,
    action: { label: "Check Peon health", onClick: onReview },
  }]} /> : null;
}
