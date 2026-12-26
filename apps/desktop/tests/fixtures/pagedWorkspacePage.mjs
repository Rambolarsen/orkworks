// The whole app with a stand-in for the desktop bridge, for the tests that open it
// against `pagedSidecar.mjs`. `window.openWorkspace(path)` opens a workspace.
import { fileURLToPath } from "node:url";
import { build } from "esbuild";

const RENDERER = `
  import { createRoot } from "react-dom/client";
  import App from "./src/App";
  import "./src/styles/tokens.css";
  import "./src/App.css";

  const lifecycle = new Set(), fences = new Set();
  let binding = null;
  const workspace = (path, sessionReadProtocol) => ({
    path, workspaceIdentity: path, repo_root: path, branch: "main", dirty: false,
    lastActiveSessionId: null, activeHarnessIds: ["codex"], activeHarnessRevision: 0, sessionReadProtocol,
  });
  const advice = async () => ({ protocolVersion: 3, recommendations: [], diagnostics: [] });
  const known = {
    platform: "linux",
    getBackendUrl: async () => location.origin,
    onBackendLifecycle: callback => { lifecycle.add(callback); return () => lifecycle.delete(callback); },
    pagedSessionRead: { onFenceEvent: callback => {
      fences.add(callback);
      if (binding) queueMicrotask(() => callback({ kind: "ready", binding }));
      return () => fences.delete(callback);
    } },
    getInitialWorkspace: async () => ({ workspace: null, historyDiagnostic: null }),
    getSettings: async () => ({ hotkeys: {}, defaultHotkeys: {}, debug: { showSessionIds: true, rendererHealthLogMs: 0 } }),
    getShellLayout: async () => ({ preferences: { sessionsWidth: 320, inspectorWidth: 320, sessionsVisible: true, density: "low" }, revision: 0, diagnostic: null }),
    saveShellLayout: async () => ({ ok: true }),
    getLayout: async () => "{}",
    getWorkspaceNavigation: async () => ({ lastCentralSurface: "terminal", revision: 0, diagnostic: null }),
    completeWorkspaceNavigation: async () => ({ ok: true }),
    getWorkspaceHistory: async () => ({ entries: [], recent: [], pinned: [] }),
    getProviderModels: async () => ({ models: [] }),
    getAdviceRecommendations: advice,
    getAdviceRecommendationInbox: async (_path, _url, view) => ({ ...await advice(), view, totals: { toReview: 0, inProgress: 0, needsAttention: 0, history: 0 }, historyWindow: null }),
  };
  window.orkworks = new Proxy(known, {
    get: (target, name) => name in target ? target[name]
      : String(name).startsWith("on") ? () => () => {}
      : ["getBackendToken", "getInitialAppearance", "getPathForFile"].includes(name) ? undefined
      : async () => null,
  });

  let opening = 0;
  window.openWorkspace = async path => {
    for (const callback of lifecycle) callback({ state: "opening" });
    if (binding) for (const callback of fences) callback({ kind: "fenced", fenceToken: binding.fenceToken, reason: "workspace-switched" });
    binding = null;
    const { sessionReadProtocol } = await (await fetch("/fixture/open?workspace=" + path)).json();
    if (sessionReadProtocol === 2) {
      binding = { fenceToken: "opening-" + ++opening, generation: opening, backendUrl: location.origin, workspaceIdentity: path, sessionReadProtocol };
      for (const callback of fences) callback({ kind: "ready", binding });
    }
    for (const callback of lifecycle) callback({ state: "ready", port: Number(location.port), workspace: workspace(path, sessionReadProtocol), historyDiagnostic: null });
  };
  createRoot(document.getElementById("root")).render(<App />);
  const started = setInterval(() => {
    if (lifecycle.size === 0) return;
    clearInterval(started);
    void window.openWorkspace("/json");
  }, 10);
`;

/** The script and the style sheet, by the path that the stand-in sidecar serves. */
export async function buildPagedWorkspacePage() {
  const bundle = await build({
    stdin: { contents: RENDERER, resolveDir: fileURLToPath(new URL("../../", import.meta.url)), loader: "tsx" },
    bundle: true, write: false, outdir: "/", format: "iife", jsx: "automatic", platform: "browser", logLevel: "silent",
    loader: { ".woff2": "dataurl", ".ttf": "dataurl", ".svg": "dataurl", ".png": "dataurl" },
    define: { "process.env.NODE_ENV": '"production"', "import.meta.env": "{}" },
  });
  const output = extension => bundle.outputFiles.find(file => file.path.endsWith(extension)).text;
  return { "/fixture.js": output(".js"), "/fixture.css": output(".css") };
}
