import { useEffect, useState } from "react";
import { permissionNotice, type TaskmasterHistory } from "../privacyAuthority";
import WorkspaceAlerts from "./WorkspaceAlerts";

// A limited preload (for example offline replay) can lack either method.
// Isolate synchronous bridge errors just like rejected IPC requests.
async function readPeon() { return window.orkworks.getPeonDisclosure(); }
async function readTaskmaster() { return window.orkworks.getTaskmasterDisclosure(); }

export default function ProviderPermissionNotice({ onReview, taskmasterHistory }: { onReview: () => void; taskmasterHistory?: TaskmasterHistory }) {
  const [message, setMessage] = useState<string | null>(null);
  useEffect(() => {
    let generation = 0;
    async function refresh() {
      const current = ++generation;
      const peon = readPeon().catch(() => null);
      const taskmaster = await readTaskmaster().catch(() => null);
      if (current !== generation) return;
      taskmasterHistory?.record(taskmaster);
      const peonResult = await peon;
      if (current === generation) setMessage(permissionNotice(peonResult, taskmaster));
    }
    void refresh();
    window.addEventListener("focus", refresh);
    return () => {
      generation++;
      window.removeEventListener("focus", refresh);
    };
  }, [taskmasterHistory]);

  return message ? <WorkspaceAlerts alerts={[{
    key: "provider-approval",
    text: message,
    action: { label: "Review permissions", onClick: onReview },
  }]} /> : null;
}
