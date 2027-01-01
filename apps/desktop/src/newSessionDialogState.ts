import type { HarnessConfig } from "./harnessTypes.ts";
import type { ProviderModelOption } from "./providerTypes.ts";

export interface NewSessionDraft {
  harnessId: string;
  model: string;
}

export function selectableHarnesses<T extends HarnessConfig>(harnesses: T[]): T[] {
  return harnesses.filter((harness) => !harness.retired);
}

export function detectedSelectableHarnesses<T extends HarnessConfig>(
  harnesses: T[],
  detectedHarnessIds: ReadonlySet<string>,
): T[] {
  return selectableHarnesses(harnesses).filter(
    (harness) => harness.id === "generic-shell" || detectedHarnessIds.has(harness.id),
  );
}

export function normalizeActiveHarnessIds(
  harnesses: HarnessConfig[],
  activeHarnessIds: string[],
): string[] {
  const antigravityAvailable = selectableHarnesses(harnesses).some(
    (harness) => harness.id === "antigravity",
  );
  return activeHarnessIds.flatMap((id) => {
    const harness = harnesses.find((entry) => entry.id === id);
    if (!harness?.retired) return [id];
    return id === "gemini" && antigravityAvailable ? ["antigravity"] : [];
  });
}

export function activeNewSessionHarnesses(
  harnesses: HarnessConfig[],
  activeHarnessIds: string[],
): HarnessConfig[] {
  if (activeHarnessIds.length === 0) {
    return harnesses.filter((harness) => harness.id === "generic-shell");
  }

  const selectable = selectableHarnesses(harnesses);
  const normalizedActiveHarnessIds = normalizeActiveHarnessIds(harnesses, activeHarnessIds);
  const active = selectable.filter(
    (harness) => harness.id === "generic-shell" || normalizedActiveHarnessIds.includes(harness.id),
  );
  return active;
}

export function syncDraftWithHarnesses(
  draft: NewSessionDraft,
  harnesses: HarnessConfig[],
  savedDraft?: NewSessionDraft | null,
): NewSessionDraft {
  const selectable = selectableHarnesses(harnesses);
  if (selectable.length === 0) {
    return draft;
  }

  if (selectable.some((harness) => harness.id === draft.harnessId)) {
    return draft;
  }

  if (savedDraft && selectable.some((harness) => harness.id === savedDraft.harnessId)) {
    return savedDraft;
  }

  const fallback = selectable[0];
  return {
    harnessId: fallback.id,
    model: harnesses.some((harness) => harness.id === draft.harnessId && harness.retired)
      ? fallback.defaultModel || ""
      : draft.model || fallback.defaultModel || "",
  };
}

export function canStartNewSession(
  harnesses: HarnessConfig[],
  harnessId: string,
  detectedHarnessIds?: ReadonlySet<string>,
): boolean {
  if (detectedHarnessIds) {
    const selectable = detectedSelectableHarnesses(harnesses, detectedHarnessIds);
    return harnessId === "" ? selectable.length === 0 : selectable.some((harness) => harness.id === harnessId);
  }
  const selectable = selectableHarnesses(harnesses);
  return selectable.length === 0 || selectable.some((harness) => harness.id === harnessId);
}

export const CUSTOM_MODEL_VALUE = "__custom__";

export interface ModelChoice {
  custom: boolean;
  selectValue: string;
  model: string | undefined;
}

/**
 * Resolves the Model select and the optional custom-id input into the model to launch with.
 * Custom entry needs a model list; an unlisted model without the custom flag falls back to the default.
 */
export function resolveModelChoice(models: string[], draftModel: string, customRequested: boolean): ModelChoice {
  if (models.length === 0) return { custom: false, selectValue: "", model: undefined };
  if (customRequested) {
    return { custom: true, selectValue: CUSTOM_MODEL_VALUE, model: draftModel.trim() || undefined };
  }
  const listed = models.includes(draftModel) ? draftModel : "";
  return { custom: false, selectValue: listed, model: listed || undefined };
}

export function isAntigravityOrchestratorModel(modelId: string): boolean {
  return modelId === "gemini-pro-orchestrator" || modelId.startsWith("gemini-pro-orchestrator-");
}

export function orderVisibleModels(harnessId: string, models: string[]): string[] {
  if (harnessId !== "antigravity") return models;
  const orchestrators: string[] = [];
  const others: string[] = [];
  for (const model of models) {
    if (isAntigravityOrchestratorModel(model)) {
      orchestrators.push(model);
    } else {
      others.push(model);
    }
  }
  return orchestrators.length > 0 ? [...orchestrators, ...others] : models;
}

export function modelOptionDisplayName(
  modelId: string,
  modelOptions?: readonly ProviderModelOption[],
): string {
  const label = modelOptions?.find((option) => option.id === modelId)?.displayName?.trim();
  return label || modelId;
}

export function antigravityOrchestratorHint(harnessId: string, selectedModel: string): string | null {
  if (harnessId !== "antigravity" || !isAntigravityOrchestratorModel(selectedModel)) {
    return null;
  }
  return "Orchestrator pairs a planner model with a fast executor for better quota efficiency. Configure pairing via /model in agy.";
}
