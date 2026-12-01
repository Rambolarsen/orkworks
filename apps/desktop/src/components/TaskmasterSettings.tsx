import { useEffect, useRef, useState } from "react";
import InferenceTrustSettings from "./InferenceTrustSettings";
import { getAdviceRunStatus } from "../adviceApi";
import { editTaskmasterScope, formatTaskmasterRunStatus, supportsTaskmasterAnalysis, type AnalysisContext, type TaskmasterModelOption, type TaskmasterRunStatus, type TaskmasterSettings as Settings, type TaskmasterSettingsStatus } from "../taskmasterSettings";

export default function TaskmasterSettings({ currentWorkspacePath }: { currentWorkspacePath: string | null }) {
  const [status, setStatus] = useState<TaskmasterSettingsStatus | null>(null);
  const [draft, setDraft] = useState<Settings | null>(null);
  const [scope, setScope] = useState<"global" | "workspace">("global");
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);
  const [busy, setBusy] = useState(false);
  const [runStatus, setRunStatus] = useState<TaskmasterRunStatus | null>(null);
  const [runStatusError, setRunStatusError] = useState<string | null>(null);
  const [refreshBusy, setRefreshBusy] = useState(false);
  const [refreshError, setRefreshError] = useState<string | null>(null);
  const [refreshed, setRefreshed] = useState<{ key: string; models: TaskmasterModelOption[] } | null>(null);
  const refreshGeneration = useRef(0);
  const editedModels = useRef(new Set<string>());
  const runStatusWorkspace = useRef<string | null>(null);
  useEffect(() => {
    let disposed = false;
    window.orkworks.getTaskmasterSettings().then((value) => {
      if (!disposed) { setStatus(value); setDraft(value.settings); }
    }).catch((reason: unknown) => { if (!disposed) setError(String(reason)); });
    return () => { disposed = true; };
  }, []);
  useEffect(() => {
    let disposed = false;
    let requestGeneration = 0;
    runStatusWorkspace.current = currentWorkspacePath;
    setRunStatus(null);
    setRunStatusError(null);
    if (!currentWorkspacePath) return () => { disposed = true; };
    let inFlight = false;
    const refreshStatus = () => {
      if (inFlight) return;
      inFlight = true;
      const request = ++requestGeneration;
      void getAdviceRunStatus(currentWorkspacePath).then((value) => {
        if (disposed || request !== requestGeneration) return;
        if (value.workspacePath !== currentWorkspacePath) return;
        runStatusWorkspace.current = value.workspacePath;
        setRunStatus(value);
        setRunStatusError(null);
      }).catch((reason: unknown) => {
        if (!disposed && request === requestGeneration) { runStatusWorkspace.current = null; setRunStatus(null); setRunStatusError(String(reason)); }
      }).finally(() => {
        inFlight = false;
      });
    };
    refreshStatus();
    const timer = window.setInterval(refreshStatus, 5000);
    window.addEventListener("focus", refreshStatus);
    return () => { disposed = true; window.clearInterval(timer); window.removeEventListener("focus", refreshStatus); };
  }, [currentWorkspacePath]);
  const workspace = scope === "workspace" ? status?.workspacePath ?? null : null;
  const effective = draft && workspace ? { ...draft, ...draft.workspaceOverrides[workspace] } : draft;
  const provider = effective?.selection?.provider ?? "";
  const providers = status?.providers ?? [];
  const selectedProvider = providers.find((item) => item.id === provider);
  const ollamaUrl = effective?.selection?.ollamaBaseUrl ?? "http://127.0.0.1:11434";
  const refreshKey = `${provider}\n${provider === "ollama" ? ollamaUrl : ""}`;
  const currentRefreshKey = useRef(refreshKey);
  currentRefreshKey.current = refreshKey;
  useEffect(() => {
    refreshGeneration.current++;
    setRefreshBusy(false);
    setRefreshError(null);
  }, [refreshKey]);
  const canRefreshModels = provider === "codex" || provider === "ollama";
  const models = refreshed?.key === refreshKey ? refreshed.models : (selectedProvider?.models ?? []).map((id) => ({ id, displayName: id }));
  const modelEditKey = JSON.stringify([workspace, refreshKey]);
  useEffect(() => {
    if (canRefreshModels) void refreshModels();
    return () => { refreshGeneration.current++; };
  }, [refreshKey]);
  useEffect(() => {
    const first = models[0];
    if (!first || !provider || effective?.selection?.model || editedModels.current.has(modelEditKey)) return;
    edit({ selection: { ...effective!.selection!, model: first.id } });
  }, [models, modelEditKey, effective?.selection?.model]);
  function editModel(model: string) {
    editedModels.current.add(modelEditKey);
    edit({ selection: { ...effective!.selection!, model } });
  }
  function changeProvider(id: string) {
    const key = JSON.stringify([workspace, `${id}\n${id === "ollama" ? "http://127.0.0.1:11434" : ""}`]);
    editedModels.current.delete(key);
    edit({ selection: id ? { provider: id, model: "" } : null });
  }
  async function refreshModels() {
    if (!canRefreshModels) return;
    const key = refreshKey;
    const generation = ++refreshGeneration.current;
    setRefreshBusy(true); setRefreshError(null);
    try {
      const models = await window.orkworks.refreshTaskmasterModels(provider as "codex" | "ollama", provider === "ollama" ? ollamaUrl : undefined);
      if (generation === refreshGeneration.current && currentRefreshKey.current === key) setRefreshed({ key, models });
    } catch (reason) {
      if (generation === refreshGeneration.current && currentRefreshKey.current === key) setRefreshError(String(reason));
    } finally {
      if (generation === refreshGeneration.current && currentRefreshKey.current === key) setRefreshBusy(false);
    }
  }
  function edit(patch: Partial<Settings>) {
    setDraft((value) => value && editTaskmasterScope(value, workspace, patch));
    setSaved(false);
  }
  async function save() {
    if (!draft || !status) return;
    setBusy(true); setError(null); setSaved(false);
    try {
      const current = await window.orkworks.getTaskmasterSettings();
      if (current.workspacePath !== status.workspacePath) throw new Error("Workspace changed. Reopen these settings before saving.");
      const selections = [draft.selection, ...Object.values(draft.workspaceOverrides).map((override) => override.selection)];
      for (const selection of selections) {
        if (selection?.reasoningEffort !== undefined && current.providers.find((item) => item.id === selection.provider)?.supportsReasoningEffort === false) {
          throw new Error("The selected provider does not support reasoning effort. Select Provider default before saving.");
        }
      }
      const cleanPaths = (paths: string[]) => paths.map((value) => value.trim()).filter(Boolean);
      const normalized = { ...draft, excludedPaths: cleanPaths(draft.excludedPaths), workspaceOverrides: Object.fromEntries(
        Object.entries(draft.workspaceOverrides).map(([key, value]) => [key, { ...value, ...(value.excludedPaths ? { excludedPaths: cleanPaths(value.excludedPaths) } : {}) }]),
      ) };
      const result = await window.orkworks.saveTaskmasterSettings(normalized);
      setStatus(result); setDraft(result.settings); setSaved(true);
    } catch (reason) { setError(String(reason)); }
    finally { setBusy(false); }
  }
  if (!draft || !effective || !status) return <div className="settings-section" role="status">{error ?? "Loading recommendation settings…"}</div>;
  return <div className="settings-section taskmaster-settings">
    <h3>Recommendations</h3>
    <p className="settings-section-copy">Taskmaster uses its own model to suggest improvements. Changes still require your approval.</p>
    <p className="settings-section-copy">Coding-tool providers reuse your existing CLI login. Administrator-managed policies remain active and may run required hooks, add context, or control routing. Taskmaster requests recommendations, not coding actions.</p>
    <label>Settings scope
      <select value={scope} onChange={(event) => { setScope(event.target.value as "global" | "workspace"); setSaved(false); }}>
        <option value="global">All workspaces</option>
        <option value="workspace" disabled={!status.workspacePath}>This workspace</option>
      </select>
    </label>
    {workspace && <button type="button" disabled={busy} onClick={() => { setDraft(editTaskmasterScope(draft, workspace, null)); setSaved(false); }}>Use global defaults for this workspace</button>}
    <label className="taskmaster-checkbox"><input type="checkbox" checked={effective.enabled} onChange={(event) => edit({ enabled: event.target.checked })} /> Discover improvements in the background</label>
    <label>Taskmaster model provider
      <select value={provider} onChange={(event) => changeProvider(event.target.value)}>
        <option value="">Not configured — deterministic recommendations only</option>
        {provider && !selectedProvider && <option value={provider} disabled>{provider} — unavailable (saved selection)</option>}
        {providers.map((item) => <option key={item.id} value={item.id} disabled={!supportsTaskmasterAnalysis(item)}>{item.label}{item.state !== "ready" ? ` — ${item.state.replaceAll("_", " ")}` : ""}</option>)}
      </select>
    </label>
    {provider && <>
      {selectedProvider?.state === "execution_inactive" && <p role="status">Adapter approved. Custom background execution is not active in this build.</p>}
      {selectedProvider?.state === "approval_required" && <p role="status">Approve this adapter below before it can become eligible for background execution.</p>}
      <label>Model
        <select aria-label="Model" value={models.some((model) => model.id === effective.selection?.model) ? effective.selection!.model : ""} onChange={(event) => editModel(event.target.value)}>
          <option value="">Custom model ID</option>
          {models.map((model) => <option key={model.id} value={model.id}>{model.displayName === model.id ? model.id : `${model.displayName} (${model.id})`}</option>)}
        </select>
      </label>
      <label>Model ID (editable)
        <input list="taskmaster-model-options" value={effective.selection?.model ?? ""} onChange={(event) => editModel(event.target.value)} placeholder="Model ID" />
        <datalist id="taskmaster-model-options">{models.map((model) => <option key={model.id} value={model.id}>{model.displayName}</option>)}</datalist>
      </label>
      <p className="settings-section-copy">Choose a suggested model or enter a custom model ID. The first suggestion fills an empty model; existing selections are kept. Codex and Ollama models load automatically.</p>
      {effective.selection?.model && !models.some((model) => model.id === effective.selection?.model) && <p role="status">Custom model ID — unverified by the current suggestions. It will be saved exactly as entered.</p>}
      <p className="settings-section-copy">Provider readiness or a model suggestion does not confirm successful execution. A successful analysis run confirms the model worked for that request.</p>
      {canRefreshModels && <>
        <button type="button" disabled={refreshBusy} onClick={() => void refreshModels()}>{refreshBusy ? "Refreshing models…" : "Refresh model suggestions"}</button>
        <p className="settings-section-copy" aria-live="polite">{refreshBusy ? "Loading the provider's current model list…" : refreshed?.key === refreshKey ? `Showing ${models.length} live model suggestions.` : "Model suggestions unavailable. Retry refresh or enter a model ID."}</p>
        {refreshError && <p role="alert">{refreshError}</p>}
      </>}
      <label>Reasoning effort (optional)
        <select value={effective.selection?.reasoningEffort ?? ""} onChange={(event) => edit({ selection: { ...effective.selection!, reasoningEffort: event.target.value || undefined } })}>
          <option value="">Provider default</option><option value="low" disabled={!selectedProvider?.supportsReasoningEffort}>Low</option><option value="medium" disabled={!selectedProvider?.supportsReasoningEffort}>Medium</option><option value="high" disabled={!selectedProvider?.supportsReasoningEffort}>High</option>
        </select>
      </label>
      {provider === "ollama" && <label>Ollama URL
        <input value={effective.selection?.ollamaBaseUrl ?? "http://127.0.0.1:11434"} onChange={(event) => edit({ selection: { ...effective.selection!, ollamaBaseUrl: event.target.value } })} />
      </label>}
    </>}
    <label>Analysis context
      <select value={effective.contextLevel} onChange={(event) => edit({ contextLevel: event.target.value as AnalysisContext })}>
        <option value="session_observations">Session observations</option>
        <option value="workflow_context">Workflow context</option>
        <option value="source_code">Relevant source code</option>
      </select>
    </label>
    <p className="settings-section-copy">Allowed context may be sent to the selected model provider. Workflow context includes selected instructions, documentation, manifests, and CI configuration. Source code also permits selected source files. Ignored files, credential files, and paths outside the workspace are excluded. Additional terminal replay is not read.</p>
    <label>Excluded paths (one relative path per line)
      <textarea rows={3} value={effective.excludedPaths.join("\n")} onChange={(event) => edit({ excludedPaths: event.target.value.split("\n") })} />
    </label>
    <label>Minimum interval per workspace (minutes)
      <input type="number" min={1} max={1440} value={effective.minIntervalMinutes} onChange={(event) => edit({ minIntervalMinutes: Number(event.target.value) })} />
    </label>
    <label>Daily background AI evaluations across the app
      <input type="number" min={1} max={64} disabled={scope === "workspace"} value={draft.dailyEvaluationLimit} onChange={(event) => edit({ dailyEvaluationLimit: Number(event.target.value) })} />
    </label>
    <p className="settings-section-copy">Automatic background-discovery calls, including failed calls, count toward this limit. Manual Run discovery requests are unlimited. Cost depends on the selected model. The daily limit resets at midnight UTC.</p>
    <label className="taskmaster-checkbox"><input type="checkbox" disabled={scope === "workspace"} checked={draft.automaticKnowledgeUpdates} onChange={(event) => edit({ automaticKnowledgeUpdates: event.target.checked })} /> Update shared knowledge automatically</label>
    <dl className="recommendation-facts">
      <div><dt>Analysis</dt><dd>{status.analysisStatus === "knowledge_unavailable" ? "Verified reference knowledge required" : status.analysisStatus.replaceAll("_", " ")}</dd></div>
      <div><dt>Background evaluations left today</dt><dd>{status.remainingEvaluations}</dd></div>
      <div><dt>Knowledge version</dt><dd>{status.knowledgeUpdate.version ?? status.knowledgeVersion ?? "Not loaded"}</dd></div>
      <div><dt>Last successful knowledge check</dt><dd>{status.knowledgeUpdate.lastSuccessfulUpdate ?? "Not yet checked"}</dd></div>
    </dl>
    <section className="taskmaster-run-status" aria-label="Taskmaster analysis run status">
      <strong>Analysis run</strong>
      {currentWorkspacePath && runStatus?.workspacePath === currentWorkspacePath ? <>
        <p role="status">{formatTaskmasterRunStatus(runStatus)}</p>
        {runStatus.activeAttempt && <p>Queued {runStatus.activeAttempt.queuedAt}{runStatus.activeAttempt.startedAt ? ` · started ${runStatus.activeAttempt.startedAt}` : ""}</p>}
        {runStatus.latestOutcome && <p>Finished {runStatus.latestOutcome.completedAt}{runStatus.latestOutcome.errorSummary ? ` · ${runStatus.latestOutcome.errorSummary}` : ""}</p>}
        {runStatus.latestOutcome?.state === "failed" && <p>Check the failure details first. If they report a model or request validation failure, refresh suggestions and check the exact model ID, provider login, and reasoning effort. Save any changes before retrying analysis. A failure alone does not identify which setting caused it.</p>}
      </> : <p role="status">{currentWorkspacePath ? runStatusError ?? "Loading analysis status…" : "No workspace selected."}</p>}
    </section>
    {status.knowledgeUpdate.lastError && <p role="status">Knowledge update: {status.knowledgeUpdate.lastError}</p>}
    {error && <p role="alert">{error}</p>}
    {saved && <p role="status">Recommendation settings saved.</p>}
    <button type="button" disabled={busy} onClick={() => void save()}>{busy ? "Saving…" : "Save recommendation settings"}</button>
    <InferenceTrustSettings />
  </div>;
}
