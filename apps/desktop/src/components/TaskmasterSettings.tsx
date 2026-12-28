import { useEffect, useRef, useState } from "react";
import { supportsTaskmasterAnalysis, type TaskmasterModelOption, type TaskmasterSettings as Settings, type TaskmasterSettingsStatus } from "../taskmasterSettings";
import Button from "./Button";

const CLI_PROVIDER_IDS = new Set(["codex", "claude-code"]);

function modelRefreshStatusText(
  refreshBusy: boolean,
  hasLiveModels: boolean,
  modelCount: number,
): string {
  if (refreshBusy) return "Loading the provider's current model list…";
  if (hasLiveModels) return `Showing ${modelCount} live model suggestions.`;
  return "Model suggestions unavailable. Retry refresh or enter a model ID.";
}

function saveFeedbackText(busy: boolean, saved: boolean, dirty: boolean): string {
  if (busy) return "Saving recommendation settings…";
  if (saved) return "Recommendation settings saved.";
  if (dirty) return "Unsaved recommendation changes — Save to apply.";
  return "No unsaved changes.";
}

export default function TaskmasterSettings({ enabledToolIds }: Readonly<{ enabledToolIds: readonly string[] }>) {
  const [status, setStatus] = useState<TaskmasterSettingsStatus | null>(null);
  const [draft, setDraft] = useState<Settings | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);
  const [busy, setBusy] = useState(false);
  const [refreshBusy, setRefreshBusy] = useState(false);
  const [refreshError, setRefreshError] = useState<string | null>(null);
  const [refreshed, setRefreshed] = useState<{ key: string; models: TaskmasterModelOption[] } | null>(null);
  const refreshGeneration = useRef(0);
  const editedModels = useRef(new Set<string>());

  useEffect(() => {
    let disposed = false;
    window.orkworks.getTaskmasterSettings().then((value) => {
      if (!disposed) {
        setStatus(value);
        setDraft(value.settings);
      }
    }).catch((reason: unknown) => {
      if (!disposed) setError(String(reason));
    });
    return () => { disposed = true; };
  }, []);

  const provider = draft?.selection?.provider ?? "";
  const isSupportedCliProvider = CLI_PROVIDER_IDS.has(provider);
  const cliProviders = (status?.providers ?? []).filter(
    (item) => CLI_PROVIDER_IDS.has(item.id) && enabledToolIds.includes(item.id),
  );
  const selectedProvider = cliProviders.find((item) => item.id === provider);
  const canRefreshModels = selectedProvider?.id === "codex";
  const currentRefreshKey = useRef(provider);
  currentRefreshKey.current = provider;

  useEffect(() => {
    refreshGeneration.current++;
    setRefreshBusy(false);
    setRefreshError(null);
  }, [provider, canRefreshModels]);

  const models = refreshed?.key === provider
    ? refreshed.models
    : (selectedProvider?.models ?? []).map((id) => ({ id, displayName: id }));

  useEffect(() => {
    if (canRefreshModels) void refreshModels();
    return () => { refreshGeneration.current++; };
  }, [provider, canRefreshModels]);

  useEffect(() => {
    const first = models[0];
    if (!first || !selectedProvider || draft?.selection?.model || editedModels.current.has(provider)) return;
    edit({ selection: { ...draft!.selection!, model: first.id } });
  }, [models, provider, selectedProvider, draft?.selection?.model]);

  function editModel(model: string) {
    editedModels.current.add(provider);
    edit({ selection: { ...draft!.selection!, model } });
  }

  function changeProvider(id: string) {
    editedModels.current.delete(id);
    edit({ selection: id ? { provider: id, model: "" } : null });
  }

  async function refreshModels() {
    if (!canRefreshModels) return;
    const key = provider;
    const generation = ++refreshGeneration.current;
    setRefreshBusy(true);
    setRefreshError(null);
    try {
      const nextModels = await window.orkworks.refreshTaskmasterModels("codex");
      if (generation === refreshGeneration.current && currentRefreshKey.current === key) {
        setRefreshed({ key, models: nextModels });
      }
    } catch (reason) {
      if (generation === refreshGeneration.current && currentRefreshKey.current === key) {
        setRefreshError(String(reason));
      }
    } finally {
      if (generation === refreshGeneration.current && currentRefreshKey.current === key) {
        setRefreshBusy(false);
      }
    }
  }

  function edit(patch: Partial<Settings>) {
    setDraft((value) => (value ? { ...value, ...patch } : value));
    setSaved(false);
  }

  async function save() {
    if (!draft || !status) return;
    setBusy(true);
    setError(null);
    setSaved(false);
    try {
      const current = await window.orkworks.getTaskmasterSettings();
      if (
        draft.selection?.reasoningEffort !== undefined &&
        current.providers.find((item) => item.id === draft.selection?.provider)?.supportsReasoningEffort === false
      ) {
        throw new Error("The selected provider does not support reasoning effort. Select Provider default before saving.");
      }
      const result = await window.orkworks.saveTaskmasterSettings(draft);
      setStatus(result);
      setDraft(result.settings);
      setSaved(true);
      window.dispatchEvent?.(new Event("orkworks:taskmaster-settings-saved"));
    } catch (reason) {
      setError(String(reason));
    } finally {
      setBusy(false);
    }
  }

  if (!draft || !status) {
    return (
      <div className="settings-section">
        <output>{error ?? "Loading recommendation settings…"}</output>
      </div>
    );
  }

  const dirty = (draft.backgroundBrainAnalysis ?? false) !== (status.settings.backgroundBrainAnalysis ?? false)
    || draft.automaticKnowledgeUpdates !== status.settings.automaticKnowledgeUpdates
    || draft.selection?.provider !== status.settings.selection?.provider
    || draft.selection?.model !== status.settings.selection?.model
    || draft.selection?.reasoningEffort !== status.settings.selection?.reasoningEffort;
  return <div className="settings-section taskmaster-settings">
    <h3>Recommendations</h3>
    <label className="taskmaster-checkbox">
      <input
        type="checkbox"
        checked={draft.backgroundBrainAnalysis ?? false}
        onChange={(event) => edit({ backgroundBrainAnalysis: event.target.checked })}
      />{" "}
      Run Brain analysis automatically in the background
    </label>
    <p className="settings-section-copy">Uses the selected coding CLI to inspect the workspace read-only. Changes take effect after Save recommendation settings.</p>

    <label>
      <span>Provider</span>
      <select aria-label="Provider" value={provider} onChange={(event) => changeProvider(event.target.value)}>
        <option value="">Not configured</option>
        {provider && !isSupportedCliProvider && (
          <option value={provider} disabled>{provider} — unsupported for Brain analysis (choose Codex or Claude Code)</option>
        )}
        {provider && isSupportedCliProvider && !selectedProvider && (
          <option value={provider} disabled>
            {status.providers.find((item) => item.id === provider)?.label ?? provider}
            {enabledToolIds.includes(provider) ? " — unavailable" : " — disabled in Coding tools"} (saved selection)
          </option>
        )}
        {cliProviders.map((item) => (
          <option key={item.id} value={item.id} disabled={!supportsTaskmasterAnalysis(item)}>
            {item.label}{item.state !== "ready" ? ` — ${item.state.replaceAll("_", " ")}` : ""}
          </option>
        ))}
      </select>
    </label>

    {!enabledToolIds.some((id) => CLI_PROVIDER_IDS.has(id)) && (
      <p className="settings-section-copy">Enable Codex or Claude Code in Coding tools to choose a provider.</p>
    )}

    {selectedProvider && <>
      <label>
        <span>Model</span>
        <select
          aria-label="Model"
          value={models.some((model) => model.id === draft.selection?.model) ? draft.selection!.model : ""}
          onChange={(event) => editModel(event.target.value)}
        >
          <option value="">Custom model ID</option>
          {models.map((model) => (
            <option key={model.id} value={model.id}>
              {model.displayName === model.id ? model.id : `${model.displayName} (${model.id})`}
            </option>
          ))}
        </select>
      </label>
      <label>
        <span>Model ID (editable)</span>
        <input
          list="taskmaster-model-options"
          value={draft.selection?.model ?? ""}
          onChange={(event) => editModel(event.target.value)}
          placeholder="Model ID"
        />
        <datalist id="taskmaster-model-options">
          {models.map((model) => <option key={model.id} value={model.id}>{model.displayName}</option>)}
        </datalist>
      </label>
      {draft.selection?.model && !models.some((model) => model.id === draft.selection?.model) && (
        <output>Custom model ID — unverified by the current suggestions. It will be saved exactly as entered.</output>
      )}
      <p className="settings-section-copy">Provider readiness or a model suggestion does not confirm successful execution. A successful analysis run confirms the model worked for that request.</p>
      {canRefreshModels && <>
        <div className="settings-subsection-actions">
          <Button variant="secondary" size="sm" disabled={refreshBusy} onClick={() => void refreshModels()}>
            {refreshBusy ? "Refreshing models…" : "Refresh model suggestions"}
          </Button>
          <p className="settings-section-copy" aria-live="polite">
            {modelRefreshStatusText(refreshBusy, refreshed?.key === provider, models.length)}
          </p>
        </div>
        {refreshError && <p role="alert">{refreshError}</p>}
      </>}
      <label>
        <span>Reasoning effort</span>
        <select
          aria-label="Reasoning effort"
          disabled={!selectedProvider?.supportsReasoningEffort && !draft.selection?.reasoningEffort}
          value={draft.selection?.reasoningEffort ?? ""}
          onChange={(event) => edit({ selection: { ...draft.selection!, reasoningEffort: event.target.value || undefined } })}
        >
          <option value="">Provider default</option>
          <option value="low" disabled={!selectedProvider?.supportsReasoningEffort}>Low</option>
          <option value="medium" disabled={!selectedProvider?.supportsReasoningEffort}>Medium</option>
          <option value="high" disabled={!selectedProvider?.supportsReasoningEffort}>High</option>
        </select>
      </label>
    </>}

    <label className="taskmaster-checkbox">
      <input
        type="checkbox"
        aria-describedby="knowledge-updates-description"
        checked={draft.automaticKnowledgeUpdates}
        disabled={busy}
        onChange={(event) => edit({ automaticKnowledgeUpdates: event.target.checked })}
      />{" "}
      Update shared knowledge automatically
    </label>
    <p id="knowledge-updates-description" className="settings-section-copy">
      Checks GitHub Pages for signed guidance across all workspaces, even when Brain analysis is off.
      GitHub receives your IP address. Turn this off and save to use only verified local guidance.
    </p>

    {error && <p role="alert">{error}</p>}
    <div className="settings-subsection-actions">
      <Button variant={dirty ? "primary" : "secondary"} size="sm" disabled={busy} onClick={() => void save()}>
        {busy ? "Saving…" : "Save recommendation settings"}
      </Button>
      <output className="settings-save-feedback">{saveFeedbackText(busy, saved, dirty)}</output>
    </div>
  </div>;
}
