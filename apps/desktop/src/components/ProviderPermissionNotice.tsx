import { useEffect, useState } from "react";
import { permissionNotice } from "../privacyAuthority";
import WorkspaceAlerts from "./WorkspaceAlerts";

// A limited preload (for example offline replay) can lack either method.
// Isolate synchronous bridge errors just like rejected IPC requests.
async function readPeon() { return window.orkworks.getPeonDisclosure(); }
async function readTaskmaster() { return window.orkworks.getTaskmasterDisclosure(); }

export default function ProviderPermissionNotice({ onReview }: { onReview: () => void }) {
  const [message, setMessage] = useState<string | null>(null);
  useEffect(() => {
    let generation = 0;
    async function refresh() {
      const current = ++generation;
      const [peon, taskmaster] = await Promise.allSettled([
        readPeon(),
        readTaskmaster(),
      ]);
      if (current === generation) setMessage(permissionNotice(
        peon.status === "fulfilled" ? peon.value : null,
        taskmaster.status === "fulfilled" ? taskmaster.value : null,
      ));
    }
    void refresh();
    window.addEventListener("focus", refresh);
    return () => {
      generation++;
      window.removeEventListener("focus", refresh);
    };
  }, []);

  return message ? <WorkspaceAlerts alerts={[{
    key: "provider-approval",
    text: message,
    action: { label: "Review permissions", onClick: onReview },
  }]} /> : null;
}
