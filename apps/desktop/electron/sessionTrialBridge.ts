import type { BrowserWindow, IpcMain, IpcMainInvokeEvent } from "electron";
import { sidecarSend, type SidecarFetchImpl } from "./sidecarClient.ts";
import type { WorkspaceRuntime } from "./workspaceRuntime.ts";

interface Dependencies {
  ipc: Pick<IpcMain, "handle">;
  runtime: Pick<WorkspaceRuntime, "runReady">;
  getWindow(): BrowserWindow | null;
  documentUrl(): string;
  packaged: boolean;
  qualified: boolean;
  fetchImpl?: SidecarFetchImpl;
}

const fields = ["completed", "passed", "failed", "notRun", "missing", "reviewed", "findings"] as const;
export type SessionTrialCounts = Record<typeof fields[number], number>;
const unavailable = () => new Error("Session trial unavailable.");
const runId = /^[a-f0-9]{8}-[a-f0-9]{4}-4[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/;

function parseCounts(line: string, first: boolean): SessionTrialCounts {
  const counts: SessionTrialCounts = JSON.parse(line);
  if (!counts || Object.keys(counts).length !== fields.length
    || fields.some(key => !Number.isSafeInteger(counts[key]) || counts[key] < 0)
    || counts.completed !== counts.passed + counts.failed + counts.notRun + counts.missing
    || counts.findings > counts.reviewed || counts.reviewed > counts.completed
    || (first && counts.completed !== 0)) throw unavailable();
  return counts;
}

async function readCounts(response: Response, publish: (counts: SessionTrialCounts) => void) {
  if (response.status !== 200 || !response.body
    || response.headers.get("content-type")?.split(";")[0] !== "application/x-ndjson") throw unavailable();
  const reader = response.body.getReader();
  const decoder = new TextDecoder("utf-8", { fatal: true });
  let partial = "";
  let first = true;
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) return;
      const lines = (partial + decoder.decode(value, { stream: true })).split("\n");
      partial = lines.pop()!;
      if (partial.length > 1024) throw unavailable();
      for (const line of lines) {
        if (line.length > 1024) throw unavailable();
        publish(parseCounts(line, first));
        first = false;
      }
    }
  } finally {
    void reader.cancel().catch(() => {});
  }
}

export function installSessionTrialIpc(deps: Dependencies): () => void {
  let active: { run: string; end(): void } | undefined;

  function trusted(event: IpcMainInvokeEvent) {
    const window = deps.getWindow();
    const frame = event.senderFrame;
    return !deps.packaged && deps.qualified && window && !window.isDestroyed()
      && !window.webContents.isDestroyed() && event.sender === window.webContents
      && frame && frame === window.webContents.mainFrame
      && new URL(frame.url).href === new URL(deps.documentUrl()).href;
  }

  deps.ipc.handle("session-trial:start", async (event, workspace: unknown, run: unknown) => {
    if (!trusted(event) || active || typeof workspace !== "string" || !workspace.trim()
      || typeof run !== "string" || !runId.test(run)) throw unavailable();
    const frame = event.senderFrame!;
    const controller = new AbortController();
    // Resolve IPC on admission, but keep runReady's generation fence for the entire response.
    return new Promise<void>((resolve, reject) => {
      let admitted = false;
      function end() {
        if (active?.end !== end) return;
        active = undefined;
        clearTimeout(timer);
        controller.abort();
        if (!admitted) return reject(unavailable());
        try {
          if (trusted(event)) frame.send("session-trial:counts", run, null);
        } catch { /* The document may have gone away. */ }
      }

      active = { run, end };
      const heartbeatTimeout = 15_000; // Three missed five-second heartbeats.
      let timer = setTimeout(end, heartbeatTimeout);
      void deps.runtime.runReady(async context => {
        if (!context.token || context.workspaceIdentity !== workspace || !context.isCurrent()
          || !trusted(event) || controller.signal.aborted) throw unavailable();
        context.signal.addEventListener("abort", end, { once: true });
        try {
          const response = await sidecarSend(context.port, "orklore/session-trial", {
            method: "POST", token: context.token, signal: controller.signal,
            fetchImpl: (url, init) => (deps.fetchImpl ?? fetch)(url, { ...init, redirect: "error" }),
          });
          await readCounts(response, counts => {
            if (controller.signal.aborted || !context.isCurrent() || !trusted(event)) throw unavailable();
            frame.send("session-trial:counts", run, counts);
            clearTimeout(timer);
            timer = setTimeout(end, heartbeatTimeout);
            admitted = true;
            resolve();
          });
        } finally {
          context.signal.removeEventListener("abort", end);
        }
      }, { expectedWorkspaceIdentity: workspace }).then(end, end);
    });
  });

  deps.ipc.handle("session-trial:stop", async (event, run: unknown) => {
    if (!trusted(event)) throw unavailable();
    if (active && active.run === run) active.end();
  });

  return () => active?.end();
}
