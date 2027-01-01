import CappedContinuation from "./CappedContinuation";
import { claudeStartTarget, type CapacitySession } from "../cappedContinuation";
import Button from "./Button";
import CodingToolSetupLink from "./CodingToolSetupLink";
import { backendFetch } from "../backendAccess.ts";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { ArrowUpRight, ChevronDown, Paperclip } from "lucide-react";
import type { HarnessConfig, CreateSessionOptions, IntegrationStatusResult } from "../harnessTypes";
import type { ProviderModelsResponse } from "../providerTypes";
import type { CreationDraftOutcome, CreationDraftRecoveryControls } from "../creationDraftRecovery";
import { CreateSessionError, getWorkspaceGitBranches, type ProviderRuntimeResponse, type WorkspaceGitBranchOption, type WorkspaceGitBranchesResponse } from "../api";
import { getHarnessDetectionStatus } from "../harnessDetection";
import {
  CUSTOM_MODEL_VALUE,
  antigravityOrchestratorHint,
  canStartNewSession,
  detectedSelectableHarnesses,
  modelOptionDisplayName,
  orderVisibleModels,
  resolveModelChoice,
  syncDraftWithHarnesses,
  type NewSessionDraft,
} from "../newSessionDialogState";
import { unverifiedAdviceWarning } from "../advice.ts";
import { MAX_CONTINUATION_HANDOVER_BYTES, computeHandoverDigest, frameUntrustedContinuationHandover, validateContinuationHandover, type OrdinaryContinuationDraft } from "../ordinaryContinuation";
import type { RecommendationComposerSeed } from "../taskmasterFixHandoff";

import { IMAGE_ACCEPT, IMAGE_LIMITS, formatImageBytes, prepareImageBatch, releaseImages, type DraftImage } from "../sessionImages";

interface NewSessionDialogProps {
  workspacePath?: string;
  workspaceDisplayPath?: string;
  harnesses: HarnessConfig[];
  providerRuntime: ProviderRuntimeResponse | null;
  recovery?: CreationDraftRecoveryControls;
  continuationSeed?: OrdinaryContinuationDraft | null;
  capacitySessions?: readonly CapacitySession[];
  recommendationSeed?: RecommendationComposerSeed | null;
  onConfirm: (opts: CreateSessionOptions, attemptId?: number) => Promise<void>;
  onCancel: () => void;
  harnessListStatus?: "loading" | "ready" | "failed";
  onRetryHarnessList?: () => Promise<unknown>;
  onOpenCodingTools?: () => void;
  onOpenUsage?: (trigger: HTMLButtonElement) => void;
}

type ImageToolsLookup = "loading" | "failed" | "retrying" | string[];
type ImageRetrySource = "failed" | "unsupported" | null;
type BranchLookupState = WorkspaceGitBranchesResponse | "loading" | "failed" | "retrying" | null;
type ModelLookupState = { harnessId: string; catalog: ProviderModelsResponse | null } | null;
type AcknowledgedOutcomeState = { id: number; outcome: CreationDraftOutcome } | null;
type DraftReservation = ReturnType<CreationDraftRecoveryControls["begin"]> | undefined;

const recoveryOutcomeMessage: Record<CreationDraftOutcome, string> = {
  "not-submitted": "Not submitted. Start will run the current availability checks.",
  "workspace-unavailable": "Workspace unavailable. The earlier attempt was rejected.",
  unconfirmed: "Start outcome unconfirmed. Check Sessions for an existing launch before starting again.",
  accepted: "The previous start was accepted. Starting again will create another session.",
};

function harnessLabel(name: string, state: string | undefined, resetHint: string | null | undefined): string {
  if (state === "capped") return `${name} (capped · ${resetHint?.trim() || "reset time unknown"})`;
  if (!state || state === "healthy" || state === "unknown") return name;
  return `${name} (${state})`;
}

function branchLabel(branch: WorkspaceGitBranchOption): string {
  if (branch.kind === "detached_head") return `${branch.name} (detached)`;
  if (branch.kind === "remote") return `${branch.name} (remote)`;
  return branch.name;
}

const LS_HARNESS_KEY = "orkworks-new-session-harnessId";
const LS_MODEL_KEY = "orkworks-new-session-model";
const LS_MODEL_CUSTOM_KEY = "orkworks-new-session-model-custom";
const MORE_MODELS_VALUE = "__more_models__";
const CLAUDE_MAIN_MODELS = new Set(["fable", "best", "opus", "sonnet", "haiku"]);

function getSavedDraft(): NewSessionDraft | null {
  const savedHarnessId = localStorage.getItem(LS_HARNESS_KEY);
  const savedModel = localStorage.getItem(LS_MODEL_KEY);
  if (!savedHarnessId) return null;
  return { harnessId: savedHarnessId, model: savedModel ?? "" };
}

function resolveInitialDraft(
  harnesses: HarnessConfig[],
  continuationSeed?: OrdinaryContinuationDraft | null,
  recommendationSeed?: RecommendationComposerSeed | null,
) {
  if (continuationSeed) {
    const source = harnesses.find(tool => tool.id === continuationSeed.harnessId && !tool.retired);
    return source && source.id !== "generic-shell"
      ? { harnessId: source.id, model: continuationSeed.model }
      : { harnessId: "", model: "" };
  }
  if (
    recommendationSeed?.harnessId
    && recommendationSeed.harnessId !== "generic-shell"
    && harnesses.some((harness) => harness.id === recommendationSeed.harnessId && !harness.retired)
  ) {
    return { harnessId: recommendationSeed.harnessId, model: recommendationSeed.model ?? "" };
  }
  const codingToolRequired = Boolean(continuationSeed || recommendationSeed);
  const candidateHarnesses = codingToolRequired
    ? harnesses.filter((harness) => harness.id !== "generic-shell")
    : harnesses;
  const savedDraft = getSavedDraft();
  if (
    savedDraft && harnesses.some((harness) => harness.id === savedDraft.harnessId && !harness.retired)
    && (!codingToolRequired || savedDraft.harnessId !== "generic-shell")
  ) {
    return savedDraft;
  }
  return syncDraftWithHarnesses({ harnessId: "", model: "" }, candidateHarnesses);
}

function resolveRecoveryFocusTarget(
  requested: "keep" | "recover",
  keepButton: HTMLButtonElement | null,
  recoverButton: HTMLButtonElement | null,
  confirmBusy: boolean,
  cancelButton: HTMLButtonElement | null,
  prompt: HTMLTextAreaElement | null,
): HTMLElement | null {
  const button = requested === "keep" ? keepButton : recoverButton;
  if (button && !button.disabled) return button;
  return confirmBusy ? cancelButton : prompt;
}

function syncDraftAfterDetection(current: NewSessionDraft, recoveredSelection: boolean, selectable: HarnessConfig[]): NewSessionDraft {
  if (recoveredSelection) return current;
  if (selectable.length === 0) return { harnessId: "", model: "" };
  return syncDraftWithHarnesses(current, selectable, getSavedDraft());
}

function buildToolSelection(
  harnesses: HarnessConfig[],
  selectable: HarnessConfig[],
  providerRuntime: ProviderRuntimeResponse | null,
  detectionComplete: boolean,
  harnessId: string,
  reviewRecoveredSelection: boolean,
  continuation: boolean,
) {
  const pendingHarness = !detectionComplete && harnessId
    ? harnesses.find((harness) => harness.id === harnessId && !harness.retired && !selectable.some((entry) => entry.id === harness.id))
    : undefined;
  const toolOptions = selectable.map(({ id, name }) => {
    const provider = providerRuntime?.providers.find((entry) => entry.id === id);
    return { id, label: harnessLabel(name, provider?.effectiveState, provider?.runtime.resetHint), disabled: false };
  });
  if (pendingHarness) toolOptions.unshift({ id: pendingHarness.id, label: `${pendingHarness.name} (checking availability…)`, disabled: true });
  if (continuation && !harnessId) {
    const label = !detectionComplete ? "Checking coding tools…" : selectable.length ? "Choose a coding tool" : "No coding tool detected";
    toolOptions.unshift({ id: "", label, disabled: true });
  } else if (toolOptions.length === 0) {
    toolOptions.push({ id: "", label: continuation ? "No coding tool detected" : "Default shell", disabled: continuation });
  }
  if (reviewRecoveredSelection && !toolOptions.some((option) => option.id === harnessId)) {
    toolOptions.unshift({ id: harnessId, label: `${harnessId || "Previous default shell"} (unavailable)`, disabled: true });
  }
  const selectedTool = toolOptions.find((option) => option.id === harnessId) ?? toolOptions[0];
  const hasToolAlternative = toolOptions.some((option) => !option.disabled && option.id !== selectedTool.id);
  return { toolOptions, selectedTool, hasToolAlternative };
}

async function fetchImageSupportedHarnesses(): Promise<string[] | "failed"> {
  try {
    const url = await window.orkworks.getBackendUrl();
    const response = await backendFetch(`${url}/session-image-context`);
    const capability = response.ok ? await response.json() : null;
    if (capability?.version === 1 && Array.isArray(capability.supportedHarnesses)) {
      return capability.supportedHarnesses.filter((id: unknown): id is string => typeof id === "string");
    }
    return "failed";
  } catch {
    return "failed";
  }
}

function defaultBranchRef(catalog: WorkspaceGitBranchesResponse): string {
  return catalog.defaultFullRef ?? catalog.defaultRef ?? catalog.refs[0]?.fullRef ?? catalog.refs[0]?.name ?? "";
}

async function detectHarnessStatusSafe(harness: HarnessConfig): Promise<IntegrationStatusResult> {
  try {
    return await getHarnessDetectionStatus(harness);
  } catch (error) {
    return { ok: false, error: error instanceof Error ? error.message : "Coding tool detection unavailable." };
  }
}

function focusNeighborAfterImageRemove(invoker: HTMLButtonElement, attachButton: HTMLButtonElement | null): void {
  if (document.activeElement !== invoker) return;
  const row = invoker.closest("li");
  const neighbor = row?.nextElementSibling ?? row?.previousElementSibling;
  const target = neighbor?.querySelector<HTMLButtonElement>("button") ?? attachButton;
  target?.focus();
}

function computeImageSupportState(imageCount: number, imageToolsLookup: ImageToolsLookup, harnessId: string) {
  const imageTools = Array.isArray(imageToolsLookup) ? imageToolsLookup : [];
  const imageToolsLoading = imageToolsLookup === "loading";
  const imageToolsRetrying = imageToolsLookup === "retrying";
  const imageToolsPending = imageToolsLoading || imageToolsRetrying;
  const hasImages = imageCount > 0;
  const imageCheckLoading = hasImages && imageToolsLoading;
  const imageCheckFailed = hasImages && imageToolsLookup === "failed";
  const imageUnsupported = hasImages && Array.isArray(imageToolsLookup) && !imageTools.includes(harnessId);
  const imageCheckRetrying = hasImages && imageToolsRetrying;
  const imageCheckBlocksStart = imageCheckLoading || imageCheckRetrying || imageCheckFailed || imageUnsupported;
  return { imageTools, imageToolsRetrying, imageToolsPending, imageCheckLoading, imageCheckFailed, imageUnsupported, imageCheckRetrying, imageCheckBlocksStart };
}

type ImageSupportState = ReturnType<typeof computeImageSupportState>;

function formatImageUsage(images: DraftImage[]): string {
  if (!images.length) return `Up to ${IMAGE_LIMITS.count} images · ${IMAGE_LIMITS.totalMiB} MiB total`;
  const imageBytes = images.reduce((total, image) => total + image.bytes, 0);
  return `${images.length} of ${IMAGE_LIMITS.count} images · ${formatImageBytes(imageBytes)} / ${IMAGE_LIMITS.totalMiB} MiB`;
}

function resolveImageRecoveryMessage(retrying: boolean, failed: boolean): string {
  if (retrying) return "Checking image support…";
  if (failed) return "Couldn’t check image support for this coding tool.";
  return "Image context is not verified for this coding tool/version/platform. Choose a supported tool or remove the images.";
}

function resolveImageRetryLabel(retrying: boolean, retrySource: ImageRetrySource, failed: boolean): string {
  const showRetry = retrying ? retrySource === "failed" : failed;
  return showRetry ? "Retry image check" : "Recheck";
}

function deriveModelAndEffortState(
  modelLookup: ModelLookupState,
  draft: NewSessionDraft,
  moreModels: boolean,
  customModelRequested: boolean,
  reasoningEffort: string,
  workspacePath: string,
) {
  const selectedLookup = modelLookup?.harnessId === draft.harnessId ? modelLookup : null;
  const selectedCatalog = selectedLookup?.catalog;
  const models = selectedCatalog?.models ?? [];
  const modelOptions = selectedCatalog?.modelOptions;
  const modelLookupPending = selectedLookup?.catalog === null && draft.harnessId !== "generic-shell";
  const orderedModels = orderVisibleModels(draft.harnessId, models);
  const visibleModels = draft.harnessId === "claude-code" && !moreModels
    ? orderedModels.filter((model) => CLAUDE_MAIN_MODELS.has(model) || model === draft.model)
    : orderedModels;
  const modelChoice = resolveModelChoice(models, draft.model, customModelRequested);
  const selectedModel = models.includes(draft.model) ? draft.model : "";
  const selectedModelLabel = modelChoice.model ? modelOptionDisplayName(modelChoice.model, modelOptions) : undefined;
  const selectedModelTitle = modelChoice.model
    ? (selectedModelLabel && selectedModelLabel !== modelChoice.model
      ? `${selectedModelLabel} (${modelChoice.model})`
      : modelChoice.model)
    : undefined;
  const orchestratorHint = modelChoice.custom ? null : antigravityOrchestratorHint(draft.harnessId, selectedModel);
  const efforts = draft.harnessId === "codex"
    ? modelOptions?.find((option) => option.id === selectedModel)?.reasoningEfforts ?? []
    : [];
  const selectedEffortOption = efforts.find((effort) => effort.id === reasoningEffort);
  const selectedEffort = selectedEffortOption?.id ?? "";
  const effortLabel = selectedEffort ? `${selectedEffort} effort` : "tool default effort";
  const effortDescription = selectedEffortOption?.description?.trim();
  const selectionPunctuation = workspacePath ? "," : ".";
  const modelPunctuation = !modelChoice.custom && efforts.length === 0 ? selectionPunctuation : "";
  return {
    selectedCatalog,
    models,
    modelOptions,
    modelLookupPending,
    visibleModels,
    modelChoice,
    selectedModelTitle,
    orchestratorHint,
    efforts,
    selectedEffort,
    effortLabel,
    effortDescription,
    selectionPunctuation,
    modelPunctuation,
  };
}

type ModelAndEffortState = ReturnType<typeof deriveModelAndEffortState>;

function deriveRecoveryState(
  recovery: CreationDraftRecoveryControls | undefined,
  acknowledgedOutcome: AcknowledgedOutcomeState,
  reviewRecoveredSelection: boolean,
  draftModel: string,
  resolvedModel: string | undefined,
  reasoningEffort: string,
  selectedEffort: string,
) {
  const restored = recovery?.restored;
  const requiresAcknowledgment = restored?.outcome === "unconfirmed" || restored?.outcome === "accepted";
  const acknowledged = restored?.id === acknowledgedOutcome?.id && restored?.outcome === acknowledgedOutcome?.outcome;
  const restoredModelUnavailable = reviewRecoveredSelection && !!draftModel && resolvedModel !== draftModel;
  const restoredEffortUnavailable = reviewRecoveredSelection && !!reasoningEffort && selectedEffort !== reasoningEffort;
  return { restored, requiresAcknowledgment, acknowledged, restoredModelUnavailable, restoredEffortUnavailable };
}

type RecoveryState = ReturnType<typeof deriveRecoveryState>;

function computeConfirmationReadiness({
  confirmBusy, imageBusy, imageCheckBlocksStart, continuationSeed, recommendationSeed, initialPrompt, harnessId, recoveryState, selectable, detectedHarnessIds,
}: {
  confirmBusy: boolean;
  imageBusy: boolean;
  imageCheckBlocksStart: boolean;
  continuationSeed: OrdinaryContinuationDraft | null;
  recommendationSeed: RecommendationComposerSeed | null;
  initialPrompt: string;
  harnessId: string;
  recoveryState: RecoveryState;
  selectable: HarnessConfig[];
  detectedHarnessIds: Set<string>;
}) {
  const handoverValidation = continuationSeed ? validateContinuationHandover(initialPrompt) : null;
  const continuationShellBlocked = Boolean(continuationSeed) && (!harnessId || harnessId === "generic-shell");
  const recommendationShellBlocked = !continuationSeed && Boolean(recommendationSeed) && (!harnessId || harnessId === "generic-shell");
  const canConfirm = !confirmBusy && !imageBusy && !imageCheckBlocksStart
    && !continuationShellBlocked
    && !recommendationShellBlocked
    && (!handoverValidation || handoverValidation.valid)
    && (!recoveryState.requiresAcknowledgment || recoveryState.acknowledged)
    && !recoveryState.restoredModelUnavailable && !recoveryState.restoredEffortUnavailable
    && canStartNewSession(selectable, harnessId, detectedHarnessIds);
  return { handoverValidation, continuationShellBlocked, recommendationShellBlocked, canConfirm };
}

function hasUnsavedDraftChanges(initialPrompt: string, imageCount: number, selectionEdited: boolean, worktreeMode: "current" | "new"): boolean {
  return Boolean(initialPrompt || imageCount || selectionEdited || worktreeMode !== "current");
}

function isConfirmBlocked(
  canConfirm: boolean,
  confirmBusy: boolean,
  imageBusy: boolean,
  imageCount: number,
  imageTools: string[],
  harnessId: string,
): boolean {
  return !canConfirm || confirmBusy || imageBusy || (imageCount > 0 && !imageTools.includes(harnessId));
}

function buildRecoverySubmissionSnapshot(
  skip: boolean,
  prompt: string,
  harnessId: string,
  model: string | undefined,
  reasoningEffort: string,
  customModel: boolean,
) {
  if (skip) return null;
  return { prompt, harnessId, model: model ?? "", reasoningEffort, customModel };
}

function resolveReservationOutcome(reservation: DraftReservation): { action: "abort" | "unavailable" | "proceed"; attemptId?: number } {
  if (reservation?.kind === "stale" || reservation?.kind === "acknowledgment-required") return { action: "abort" };
  if (reservation?.kind === "unavailable") return { action: "unavailable" };
  return { action: "proceed", attemptId: reservation?.kind === "reserved" ? reservation.id : undefined };
}

async function verifySelectedHarnessAvailable(selectedHarness: HarnessConfig | undefined): Promise<
  | { kind: "skip" }
  | { kind: "ok"; harnessId: string; freshStatus: IntegrationStatusResult }
  | { kind: "error"; error: string }
> {
  if (!selectedHarness || selectedHarness.id === "generic-shell") return { kind: "skip" };
  try {
    const freshStatus = await getHarnessDetectionStatus(selectedHarness);
    if (freshStatus.ok !== true) {
      return { kind: "error", error: `Cannot check ${selectedHarness.name} availability. Check the coding tool settings and try again.` };
    }
    if (!freshStatus.status.toolDetected) {
      return { kind: "error", error: `${selectedHarness.name} could not be found. Check that it is installed and try again.` };
    }
    return { kind: "ok", harnessId: selectedHarness.id, freshStatus };
  } catch {
    return { kind: "error", error: `Cannot check ${selectedHarness.name} availability. Check the coding tool settings and try again.` };
  }
}

function persistNewSessionSelection(harnessId: string | undefined, model: string | undefined, isCustom: boolean): void {
  try {
    if (harnessId) localStorage.setItem(LS_HARNESS_KEY, harnessId);
    if (model) localStorage.setItem(LS_MODEL_KEY, model);
    else localStorage.removeItem(LS_MODEL_KEY);
    if (isCustom && model) localStorage.setItem(LS_MODEL_CUSTOM_KEY, "1");
    else localStorage.removeItem(LS_MODEL_CUSTOM_KEY);
  } catch {
    // Remembering the selection is optional; submit the current draft.
  }
}

async function buildContinuationLineage(continuationSeed: OrdinaryContinuationDraft | null, trimmedHandover: string) {
  if (!continuationSeed) return undefined;
  return {
    lineageId: continuationSeed.lineageId,
    predecessorSessionId: continuationSeed.predecessorSessionId,
    continuationIndex: continuationSeed.continuationIndex,
    handoverDigest: await computeHandoverDigest(trimmedHandover),
  };
}

function buildCreateSessionOptions({
  harnessId, model, selectedEffort, trimmedHandover, continuationLineage, startInWorktree, baseRef, workspacePath, images,
}: {
  harnessId: string | undefined;
  model: string | undefined;
  selectedEffort: string;
  trimmedHandover: string;
  continuationLineage: Awaited<ReturnType<typeof buildContinuationLineage>>;
  startInWorktree: boolean;
  baseRef: string;
  workspacePath: string;
  images: DraftImage[];
}): CreateSessionOptions {
  const submittedPrompt = continuationLineage
    ? frameUntrustedContinuationHandover(trimmedHandover, continuationLineage)
    : trimmedHandover || undefined;
  const worktreeOptions = startInWorktree
    ? { worktreeMode: "new" as const, ...(baseRef ? { baseRef } : {}), expectedWorkspacePath: workspacePath }
    : {};
  const imageOptions = images.length
    ? { imageWorkspacePath: workspacePath, initialImages: images.map(({ name, mimeType, dataBase64 }) => ({ name, mimeType, dataBase64 })) }
    : {};
  return {
    harnessId,
    model,
    ...(selectedEffort ? { reasoningEffort: selectedEffort } : {}),
    initialPrompt: submittedPrompt,
    ...(continuationLineage ? { continuationLineage } : {}),
    ...worktreeOptions,
    ...imageOptions,
  };
}

function formatLaunchError(error: unknown): string {
  return error instanceof Error ? error.message : "Could not start this session.";
}

function extractClipboardFiles(clipboardData: DataTransfer): File[] {
  return Array.from(clipboardData.items)
    .filter((item) => item.kind === "file")
    .map((item) => item.getAsFile())
    .filter((file): file is File => file !== null);
}

function insertPastedPromptText(
  prompt: HTMLTextAreaElement | null,
  eventTarget: EventTarget | null,
  text: string,
  setInitialPrompt: React.Dispatch<React.SetStateAction<string>>,
): void {
  if (!text) return;
  if (prompt && eventTarget === prompt) {
    prompt.setRangeText(text, prompt.selectionStart, prompt.selectionEnd, "end");
    // Notify the controlled input so subsequent edits use the new value.
    prompt.dispatchEvent(new Event("input", { bubbles: true }));
    return;
  }
  setInitialPrompt((current) => current + text);
}

function isPlainPromptSubmitKey(e: React.KeyboardEvent, prompt: HTMLTextAreaElement | null): boolean {
  return Boolean(
    prompt && e.target === prompt && e.key === "Enter"
    && !e.shiftKey && !e.ctrlKey && !e.metaKey && !e.altKey && !e.nativeEvent.isComposing,
  );
}

function handleComposerDragOver(event: React.DragEvent, busy: boolean): void {
  if (!event.dataTransfer.types.includes("Files")) return;
  event.preventDefault();
  event.dataTransfer.dropEffect = busy ? "none" : "copy";
}

function renderModelControls(
  draft: NewSessionDraft,
  modelState: ModelAndEffortState,
  confirmBusy: boolean,
  customModelInput: React.RefObject<HTMLInputElement | null>,
  onSelectModel: (value: string) => void,
  onChangeCustomModel: (value: string) => void,
) {
  const { models, modelOptions, visibleModels, modelChoice, selectedModelTitle, modelPunctuation, selectionPunctuation, efforts } = modelState;
  const defaultOptionLabel = !draft.harnessId || draft.harnessId === "generic-shell" ? "default settings" : "my default model";
  return (
    <span className="new-session-phrase">
      <span className="new-session-phrase new-session-joined-phrase">
        {"using\u00a0"}<span className="new-session-choice">
          <select
            id="nsd-model"
            className="new-session-select new-session-select--truncate"
            aria-label="Model"
            title={modelChoice.custom ? undefined : selectedModelTitle}
            disabled={confirmBusy || models.length === 0}
            value={modelChoice.selectValue}
            onChange={(e) => onSelectModel(e.target.value)}
          >
            <option value="">{defaultOptionLabel}</option>
            {visibleModels.map((model) => (
              <option key={model} value={model}>{modelOptionDisplayName(model, modelOptions)}</option>
            ))}
            {visibleModels.length < models.length && <option value={MORE_MODELS_VALUE}>More options…</option>}
            {models.length > 0 && <option value={CUSTOM_MODEL_VALUE}>Custom model…</option>}
          </select>
          {models.length > 0 && <ChevronDown size={16} aria-hidden="true" />}
        </span>{modelPunctuation}
      </span>{modelChoice.custom && <>{" "}<span className="new-session-phrase new-session-joined-phrase"><input
      ref={customModelInput}
      className="new-session-select new-session-custom-model"
      aria-label="Custom model id"
      title={modelChoice.model}
      placeholder="model id"
      spellCheck={false}
      autoComplete="off"
      disabled={confirmBusy}
      value={draft.model}
      onChange={(e) => onChangeCustomModel(e.target.value)}
    />{efforts.length === 0 && selectionPunctuation}</span></>}</span>
  );
}

function renderEffortControl(
  modelState: ModelAndEffortState,
  confirmBusy: boolean,
  onChangeEffort: (value: string) => void,
) {
  const { efforts, selectedEffort, effortLabel, effortDescription, selectionPunctuation } = modelState;
  if (efforts.length === 0) return null;
  return (
    <>{" "}<span className="new-session-phrase new-session-joined-phrase">{"with\u00a0"}<span className="new-session-choice">
      <select id="nsd-effort" className="new-session-select new-session-select--truncate" aria-label="Reasoning effort"
        title={effortDescription ? `${effortLabel} — ${effortDescription}` : effortLabel}
        disabled={confirmBusy} value={selectedEffort} onChange={(event) => onChangeEffort(event.target.value)}>
        <option value="">tool default effort</option>
        {efforts.map((effort) => <option key={effort.id} value={effort.id}>{effort.id} effort</option>)}
      </select>
      <ChevronDown size={16} aria-hidden="true" />
    </span>{selectionPunctuation}</span></>
  );
}

function renderLocationControls({
  branchCatalog, workspacePath, workspaceDisplayPath, worktreeMode, baseRef, baseBranch, confirmBusy, locationChoice, onChangeWorktreeMode, onChangeBaseRef,
}: {
  branchCatalog: WorkspaceGitBranchesResponse | null;
  workspacePath: string;
  workspaceDisplayPath: string | undefined;
  worktreeMode: "current" | "new";
  baseRef: string;
  baseBranch: WorkspaceGitBranchOption | undefined;
  confirmBusy: boolean;
  locationChoice: React.RefObject<HTMLSelectElement | null>;
  onChangeWorktreeMode: (mode: "current" | "new") => void;
  onChangeBaseRef: (ref: string) => void;
}) {
  if (!branchCatalog?.eligible) {
    if (!workspacePath) return null;
    return <span className="new-session-location-context">{" "}<span className="new-session-phrase" title={workspaceDisplayPath}>working in the current workspace.</span></span>;
  }
  return (
    <span className="new-session-location-context">
      {" "}
      <span className="new-session-phrase new-session-joined-phrase" data-worktree-controls>
        {"working\u00a0in\u00a0"}<span className="new-session-choice">
          <select
            id="nsd-location"
            ref={locationChoice}
            className="new-session-select new-session-select--truncate"
            aria-label="Location"
            title={worktreeMode === "current" ? workspaceDisplayPath : undefined}
            value={worktreeMode}
            disabled={confirmBusy}
            onChange={(event) => onChangeWorktreeMode(event.target.value === "new" ? "new" : "current")}
          >
            <option value="current">the current workspace</option>
            <option value="new">a new worktree</option>
          </select>
          <ChevronDown size={16} aria-hidden="true" />
        </span>{worktreeMode === "current" && "."}
      </span>
      {worktreeMode === "new" && (
        <>
          {" "}
          <span className="new-session-phrase new-session-joined-phrase">
            {"from\u00a0"}<span className="new-session-choice">
              <select
                id="nsd-base-ref"
                className="new-session-select new-session-select--truncate"
                aria-label="Base branch"
                title={baseBranch ? branchLabel(baseBranch) : undefined}
                value={baseRef}
                disabled={confirmBusy || branchCatalog.refs.length < 2}
                onChange={(event) => onChangeBaseRef(event.target.value)}
              >
                {branchCatalog.refs.map((branch: WorkspaceGitBranchOption) => (
                  <option key={`${branch.kind}:${branch.name}`} value={branch.fullRef ?? branch.name}>{branchLabel(branch)}</option>
                ))}
              </select>
              {branchCatalog.refs.length > 1 && <ChevronDown size={16} aria-hidden="true" />}
            </span>.
          </span>
        </>
      )}
    </span>
  );
}

function availableToolsMessage(selectable: HarnessConfig[], disabled: boolean, onSelect: (id: string) => void) {
  const names = new Map(selectable.filter(tool => tool.id !== "generic-shell").map(tool => [tool.id, tool.name]));
  if (!names.size) return null;
  const parts = new Intl.ListFormat("en-GB").formatToParts(names.keys());
  return (
    <>
      {parts.map(({ type, value }) => type === "literal" ? value : (
        <Button key={value} variant="ghost" size="sm" disabled={disabled} onClick={() => onSelect(value)}>
          {names.get(value)}
        </Button>
      ))}
      {names.size === 1 ? " is now available." : " are now available."}
    </>
  );
}

function codingToolSetup(
  listStatus: NewSessionDialogProps["harnessListStatus"],
  harnesses: HarnessConfig[],
  statuses: Record<string, IntegrationStatusResult | undefined>,
) {
  const results = harnesses
    .filter(tool => tool.id !== "generic-shell" && !tool.retired)
    .map(tool => statuses[tool.id]);
  if (results.some(result => !result || (result.ok && result.status.toolDetected))) return null;
  if (listStatus === "failed") {
    return { message: "Could not load coding tools.", showInstallLink: false, canRetry: true };
  }
  if (results.some(result => !result?.ok)) {
    return { message: "Could not check all enabled coding tools.", showInstallLink: false, canRetry: true };
  }
  return {
    message: results.length ? "No enabled coding tool was detected." : "No coding tools are enabled in this workspace.",
    showInstallLink: true,
    canRetry: results.length > 0,
  };
}

function renderWorkspaceContextRow(
  workspacePath: string,
  workspaceDisplayPath: string | undefined,
  startInWorktree: boolean,
  harnesses: HarnessConfig[],
  confirmBusy: boolean,
  onOpenUsage: ((trigger: HTMLButtonElement) => void) | undefined,
) {
  if (!workspacePath) return null;
  const showUsageButton = Boolean(onOpenUsage) && harnesses.some((tool) => tool.id !== "generic-shell");
  return (
    <div className="new-session-context-row">
      <p className="new-session-workspace-context">{startInWorktree ? "Base workspace: " : "Workspace: "}{workspaceDisplayPath || workspacePath}</p>
      {showUsageButton && onOpenUsage && (
        <span className="new-session-tool-usage">
          <Button variant="ghost" size="sm" disabled={confirmBusy} onClick={(event) => onOpenUsage(event.currentTarget)}>Check tool usage</Button>
        </span>
      )}
    </div>
  );
}

function renderInterruptedDraftSection({
  recovery, workspacePath, replaceRecoveryId, busy, keepDraftButton, recoverDraftButton, onRecover, onKeepCurrentDraft, onDiscard,
}: {
  recovery: CreationDraftRecoveryControls | undefined;
  workspacePath: string;
  replaceRecoveryId: number | null;
  busy: boolean;
  keepDraftButton: React.RefObject<HTMLButtonElement | null>;
  recoverDraftButton: React.RefObject<HTMLButtonElement | null>;
  onRecover: (id: number, replace?: boolean) => void;
  onKeepCurrentDraft: () => void;
  onDiscard: (id: number) => void;
}) {
  const entry = recovery?.entry;
  if (!entry) return null;
  return (
    <section data-draft-recovery className="new-session-draft-recovery" aria-label="Recover interrupted draft">
      <p>Recover an interrupted draft for {workspacePath}</p>
      <output>{recoveryOutcomeMessage[entry.outcome]}</output>
      <div className="new-session-recovery-actions">
        {replaceRecoveryId === entry.id ? <>
          <span>Replace the current text and selections?</span>
          <button type="button" data-draft-replace className="ui-button ui-button--secondary" disabled={busy} onClick={() => onRecover(entry.id, true)}>Replace current draft</button>
          <button type="button" ref={keepDraftButton} className="ui-button ui-button--secondary" onClick={onKeepCurrentDraft}>Keep current draft</button>
        </> : <>
          <button type="button" ref={recoverDraftButton} data-draft-recover className="ui-button ui-button--secondary" disabled={busy} onClick={() => onRecover(entry.id)}>Recover draft</button>
          <button type="button" data-draft-discard className="ui-button ui-button--secondary" disabled={busy} onClick={() => onDiscard(entry.id)}>Discard draft</button>
        </>}
      </div>
    </section>
  );
}

function renderRestoredOutcomeSection(
  recoveryState: RecoveryState,
  confirmBusy: boolean,
  onToggleAcknowledge: (next: AcknowledgedOutcomeState) => void,
) {
  const { restored, requiresAcknowledgment, acknowledged } = recoveryState;
  if (!restored) return null;
  const acknowledgeLabel = restored.outcome === "accepted"
    ? "I want to start another session"
    : "I have checked Sessions and want to start again";
  return (
    <section data-draft-outcome className="new-session-draft-recovery" aria-label="Previous start outcome">
      <output>{recoveryOutcomeMessage[restored.outcome]}</output>
      {requiresAcknowledgment && <label>
        <input type="checkbox" data-draft-acknowledge checked={acknowledged} disabled={confirmBusy}
          onChange={(event) => onToggleAcknowledge(event.target.checked ? { id: restored.id, outcome: restored.outcome } : null)} />
        {acknowledgeLabel}
      </label>}
    </section>
  );
}

function renderRestoredSelectionUnavailableSection(
  selectedCatalog: ProviderModelsResponse | null | undefined,
  recoveryState: RecoveryState,
  draftModel: string,
  reasoningEffort: string,
  confirmBusy: boolean,
  onResetDefaults: () => void,
) {
  const { restoredModelUnavailable, restoredEffortUnavailable } = recoveryState;
  if (selectedCatalog == null || (!restoredModelUnavailable && !restoredEffortUnavailable)) return null;
  return (
    <section className="new-session-draft-recovery" aria-label="Recovered selection unavailable">
      <output>{restoredModelUnavailable
        ? <>The recovered model “{draftModel}” is unavailable.{reasoningEffort && <>{" "}Saved reasoning effort: {reasoningEffort}.</>}</>
        : <>The recovered reasoning effort “{reasoningEffort}” is unavailable for “{draftModel}”.</>}
        {" "}{restoredModelUnavailable
          ? "Choose an available model and effort, or use the tool defaults."
          : "Choose another model or effort, or use the default effort."}</output>
      <button type="button" className="ui-button ui-button--secondary" disabled={confirmBusy} onClick={onResetDefaults}>
        {restoredModelUnavailable ? "Use tool defaults" : "Use default effort"}
      </button>
    </section>
  );
}

function renderWorktreeRecoveryNotices(
  branchLookup: BranchLookupState,
  retryingBranches: boolean,
  branchCatalog: WorkspaceGitBranchesResponse | null,
  confirmBusy: boolean,
  retryBranchButton: React.RefObject<HTMLButtonElement | null>,
  onRetryBranchLookup: () => void,
) {
  return (
    <>
      {(branchLookup === "failed" || retryingBranches) && (
        <div className="new-session-worktree-recovery">
          <output className="new-session-worktree-hint">
            {retryingBranches ? "Checking which branches are available…" : "Couldn’t check which branches are available."}
            {" You can still start in the current workspace."}
          </output>
          <button
            type="button"
            ref={retryBranchButton}
            className="new-session-worktree-retry ui-button ui-button--sm ui-button--secondary"
            aria-disabled={retryingBranches || confirmBusy}
            onClick={onRetryBranchLookup}
          >
            Retry branch lookup
          </button>
        </div>
      )}
      {branchCatalog && !branchCatalog.eligible && branchCatalog.reason === "unborn" && (
        <p className="new-session-worktree-hint" data-worktree-ineligible="unborn">
          Create an initial commit before starting a session in a new worktree.
        </p>
      )}
    </>
  );
}

function renderImageAttachmentSection({
  fileInput, attachButton, retryImageButton, images, imageSupport, imageBusy, confirmBusy, imageUsage, imageRetrySource, imageError, onSelectFiles, onAttachClick, onRemoveImage, onRetryImageCheck,
}: {
  fileInput: React.RefObject<HTMLInputElement | null>;
  attachButton: React.RefObject<HTMLButtonElement | null>;
  retryImageButton: React.RefObject<HTMLButtonElement | null>;
  images: DraftImage[];
  imageSupport: ImageSupportState;
  imageBusy: boolean;
  confirmBusy: boolean;
  imageUsage: string;
  imageRetrySource: ImageRetrySource;
  imageError: string;
  onSelectFiles: (files: File[]) => void;
  onAttachClick: () => void;
  onRemoveImage: (image: DraftImage, invoker: HTMLButtonElement) => void;
  onRetryImageCheck: (source: "failed" | "unsupported") => void;
}) {
  const { imageCheckLoading, imageCheckFailed, imageUnsupported, imageCheckRetrying, imageToolsRetrying } = imageSupport;
  const showImageRecovery = imageCheckFailed || imageUnsupported || imageCheckRetrying;
  return (
    <div className="new-session-images">
      <input
        ref={fileInput}
        type="file"
        accept={IMAGE_ACCEPT}
        multiple
        hidden
        aria-label="Choose image files"
        onChange={(event) => {
          const files = Array.from(event.target.files ?? []);
          event.target.value = "";
          onSelectFiles(files);
        }}
      />
      <button type="button" ref={attachButton} className="new-session-attach" disabled={confirmBusy} aria-disabled={imageBusy || undefined} onClick={onAttachClick}>
        <Paperclip size={16} aria-hidden="true" /> Attach images
      </button>
      <span className="new-session-image-hint">Or paste or drop · PNG, JPEG, WebP · {IMAGE_LIMITS.fileMiB} MiB each</span>
      {imageBusy && <output>Preparing images…</output>}
      <output id="nsd-attachment-usage" className="new-session-image-hint">{imageUsage}</output>
      {images.length > 0 && <ul className="new-session-image-list" aria-label="Attached images">{images.map((image) => <li key={image.id}>
        <img src={image.previewUrl} alt={image.name} /><span title={image.name}>{image.name}</span>
        <button type="button" aria-label={`Remove ${image.name}`} disabled={confirmBusy} aria-disabled={imageBusy || undefined} onClick={(event) => onRemoveImage(image, event.currentTarget)}>Remove</button>
      </li>)}</ul>}
      {imageCheckLoading && <output className="new-session-image-status">Checking image support…</output>}
      {showImageRecovery && <div className="new-session-image-recovery">
        <output>{resolveImageRecoveryMessage(imageCheckRetrying, imageCheckFailed)}</output>
        <button
          type="button"
          ref={retryImageButton}
          className="ui-button ui-button--sm ui-button--secondary"
          aria-disabled={imageToolsRetrying || confirmBusy || undefined}
          onClick={() => onRetryImageCheck(imageCheckFailed ? "failed" : "unsupported")}
        >
          {resolveImageRetryLabel(imageCheckRetrying, imageRetrySource, imageCheckFailed)}
        </button>
      </div>}
      {imageError && <p className="new-session-image-error" role="alert">{imageError}</p>}
    </div>
  );
}

function renderFooterNotices({
  continuationShellBlocked,
  recommendationShellBlocked,
  handoverError,
  launchError,
  recoveryUnavailable,
  canConfirm,
  hasReadyImages,
  onConfirmWithoutRecovery,
}: {
  continuationShellBlocked: boolean;
  recommendationShellBlocked: boolean;
  handoverError: string | null | undefined;
  launchError: string;
  recoveryUnavailable: boolean;
  canConfirm: boolean;
  hasReadyImages: boolean;
  onConfirmWithoutRecovery: (invoker: HTMLButtonElement) => void;
}) {
  const promptHint = hasReadyImages
    ? "Leave the prompt blank to ask the tool to describe the images."
    : "A prompt is optional.";
  return (
    <>
      {continuationShellBlocked && <p className="new-session-launch-error" role="alert">Select a coding tool (not Shell) to continue with a handover.</p>}
      {recommendationShellBlocked && <p className="new-session-launch-error" role="alert">Select a coding tool (not Shell) to draft a recommendation session.</p>}
      {handoverError && <p className="new-session-launch-error" role="alert" data-continuation-handover-error>{handoverError}</p>}
      {launchError && <p className="new-session-launch-error" role="alert">{launchError}</p>}
      {recoveryUnavailable && <div className="new-session-draft-recovery">
        <output>Draft recovery is unavailable for this attempt. Copy your text before starting, or proceed without recovery.</output>
        <button type="button" className="ui-button ui-button--secondary" disabled={!canConfirm} onClick={(event) => onConfirmWithoutRecovery(event.currentTarget)}>Start without recovery</button>
      </div>}
      <span id="nsd-prompt-hint" className="new-session-prompt-hint">
        {promptHint}
        {canConfirm && " Enter to start · Shift+Enter for a new line"}
      </span>
    </>
  );
}

export default function NewSessionDialog({
  workspacePath = "",
  workspaceDisplayPath,
  harnesses,
  providerRuntime,
  recovery,
  continuationSeed = null,
  capacitySessions = [],
  recommendationSeed = null,
  onConfirm,
  onCancel,
  harnessListStatus = "ready",
  onRetryHarnessList,
  onOpenCodingTools,
  onOpenUsage,
}: Readonly<NewSessionDialogProps>) {
  const harnessesKey = useMemo(
    () => JSON.stringify(harnesses.map((harness) => [harness.id, harness.name, harness.retired, harness.launch, harness.integration])),
    [harnesses],
  );
  const [detectionStatuses, setDetectionStatuses] = useState<Record<string, IntegrationStatusResult | undefined>>({});
  const [detectionComplete, setDetectionComplete] = useState(false);
  const [detectionAttempt, setDetectionAttempt] = useState(0);
  const [retryFeedback, setRetryFeedback] = useState<"checking" | "complete" | null>(null);
  const [retryingList, setRetryingList] = useState(false);
  const detectedHarnessIds = useMemo(() => new Set([
    "generic-shell",
    ...Object.entries(detectionStatuses)
      .filter(([, result]) => result?.ok === true && result.status.toolDetected)
      .map(([harnessId]) => harnessId),
  ]), [detectionStatuses]);
  const selectable = useMemo(
    () => detectedSelectableHarnesses(harnesses, detectedHarnessIds)
      .filter((harness) => !(continuationSeed || recommendationSeed) || harness.id !== "generic-shell"),
    [detectedHarnessIds, harnessesKey, continuationSeed, recommendationSeed],
  );
  const [draft, setDraft] = useState(() => resolveInitialDraft(harnesses, continuationSeed, recommendationSeed));
  const [initialPrompt, setInitialPrompt] = useState(() => continuationSeed?.handoverText ?? recommendationSeed?.prompt ?? "");
  const [worktreeMode, setWorktreeMode] = useState<"current" | "new">("current");
  const [branchLookup, setBranchLookup] = useState<BranchLookupState>(null);
  const retryingBranches = branchLookup === "retrying";
  const branchCatalog = typeof branchLookup === "object" ? branchLookup : null;
  const startInWorktree = worktreeMode === "new" && branchCatalog?.eligible === true;
  const startLabel = startInWorktree ? "Start in new worktree" : "Start session";
  const readBranches = useRef<(() => void) | null>(null);
  const retryBranchButton = useRef<HTMLButtonElement>(null);
  const locationChoice = useRef<HTMLSelectElement>(null);
  const restoreBranchFocus = useRef(false);
  const [baseRef, setBaseRef] = useState("");
  const baseBranch = branchCatalog?.refs.find((branch) => (branch.fullRef ?? branch.name) === baseRef);
  const [images, setImages] = useState<DraftImage[]>([]);
  const [fileDragDepth, setFileDragDepth] = useState(0);
  const imagesRef = useRef<DraftImage[]>([]);
  const [imageBusy, setImageBusy] = useState(false);
  const imageBusyRef = useRef(false);
  const [imageError, setImageError] = useState("");
  const [launchError, setLaunchError] = useState("");
  const [imageToolsLookup, setImageToolsLookup] = useState<ImageToolsLookup>("loading");
  const imageCapabilityGeneration = useRef(0);
  const readImageCapabilities = useRef<(() => void) | null>(null);
  const retryImageButton = useRef<HTMLButtonElement>(null);
  const restoreImageFocus = useRef(false);
  const [imageRetrySource, setImageRetrySource] = useState<ImageRetrySource>(null);
  const fileInput = useRef<HTMLInputElement>(null);
  const attachButton = useRef<HTMLButtonElement>(null);
  const [modelLookup, setModelLookup] = useState<ModelLookupState>(null);
  const [moreModels, setMoreModels] = useState(false);
  const [customModelRequested, setCustomModelRequested] = useState(() => {
    const usesRecommendationSelection = Boolean(
      recommendationSeed?.harnessId
      && recommendationSeed.harnessId !== "generic-shell"
      && harnesses.some((harness) => harness.id === recommendationSeed.harnessId && !harness.retired),
    );
    return (continuationSeed || usesRecommendationSelection)
      ? false
      : localStorage.getItem(LS_MODEL_CUSTOM_KEY) === "1";
  });
  const customModelInput = useRef<HTMLInputElement>(null);
  const [reasoningEffort, setReasoningEffort] = useState("");
  const modelState = deriveModelAndEffortState(modelLookup, draft, moreModels, customModelRequested, reasoningEffort, workspacePath);
  const { selectedCatalog, models, modelLookupPending, modelChoice, selectedEffort } = modelState;
  const [confirmBusy, setConfirmBusy] = useState(false);
  const confirmBusyRef = useRef(false);
  const selectionEdited = useRef(false);
  const [reviewRecoveredSelection, setReviewRecoveredSelection] = useState(false);
  const recoveredSelectionRef = useRef(false);
  const [replaceRecoveryId, setReplaceRecoveryId] = useState<number | null>(null);
  const recoverDraftButton = useRef<HTMLButtonElement>(null);
  const keepDraftButton = useRef<HTMLButtonElement>(null);
  const recoveryFocusTarget = useRef<"keep" | "recover" | null>(null);
  const [recoveryUnavailable, setRecoveryUnavailable] = useState(false);
  const [acknowledgedOutcome, setAcknowledgedOutcome] = useState<AcknowledgedOutcomeState>(null);
  const recoveryState = deriveRecoveryState(recovery, acknowledgedOutcome, reviewRecoveredSelection, draft.model, modelChoice.model, reasoningEffort, selectedEffort);
  const composerRef = useRef<HTMLElement>(null);
  const promptRef = useRef<HTMLTextAreaElement>(null);
  const cancelButton = useRef<HTMLButtonElement>(null);
  const confirmationGeneration = useRef(0);
  const launchInvoker = useRef<HTMLElement | null>(null);

  useLayoutEffect(() => {
    const requested = recoveryFocusTarget.current;
    recoveryFocusTarget.current = null;
    if (!requested) return;
    resolveRecoveryFocusTarget(requested, keepDraftButton.current, recoverDraftButton.current, confirmBusy, cancelButton.current, promptRef.current)?.focus();
  }, [replaceRecoveryId, confirmBusy]);

  const handleCancel = useCallback(() => {
    confirmationGeneration.current += 1;
    onCancel();
  }, [onCancel]);

  const { toolOptions, selectedTool, hasToolAlternative } = buildToolSelection(
    harnesses, selectable, providerRuntime, detectionComplete, draft.harnessId, reviewRecoveredSelection, Boolean(continuationSeed),
  );

  useEffect(() => {
    let cancelled = false;
    async function loadImageCapabilities() {
      const generation = ++imageCapabilityGeneration.current;
      const result = await fetchImageSupportedHarnesses();
      if (!cancelled && generation === imageCapabilityGeneration.current) setImageToolsLookup(result);
    }
    readImageCapabilities.current = () => { void loadImageCapabilities(); };
    void loadImageCapabilities();
    return () => {
      cancelled = true;
      readImageCapabilities.current = null;
      confirmationGeneration.current += 1;
      releaseImages(imagesRef.current);
      imagesRef.current = [];
    };
  }, []);

  useEffect(() => {
    let cancelled = false;
    let pending = false;
    // Always default to Current workspace; never persist worktree mode across opens.
    setWorktreeMode("current");
    setBranchLookup(workspacePath ? "loading" : null);
    setBaseRef("");
    if (!workspacePath) return;

    async function loadBranches() {
      if (pending || cancelled) return;
      pending = true;
      try {
        const url = await window.orkworks.getBackendUrl();
        const catalog = await getWorkspaceGitBranches(url);
        if (cancelled) return;
        restoreBranchFocus.current = document.activeElement === retryBranchButton.current;
        setBranchLookup(catalog);
        setBaseRef(defaultBranchRef(catalog));
      } catch {
        if (!cancelled) setBranchLookup("failed");
      } finally {
        pending = false;
      }
    }

    readBranches.current = () => { void loadBranches(); };
    void loadBranches();
    return () => {
      cancelled = true;
      readBranches.current = null;
    };
  }, [workspacePath]);

  useLayoutEffect(() => {
    if (!branchCatalog || !restoreBranchFocus.current) return;
    restoreBranchFocus.current = false;
    if (document.activeElement !== document.body) return;
    const target = confirmBusy ? cancelButton.current : locationChoice.current ?? promptRef.current;
    target?.focus();
  }, [branchCatalog, confirmBusy]);

  async function addImages(files: File[]) {
    if (!files.length || imageBusyRef.current || confirmBusy) return;
    imageBusyRef.current = true; setImageBusy(true); setImageError("");
    const generation = confirmationGeneration.current;
    try {
      const added = await prepareImageBatch(imagesRef.current, files);
      if (generation !== confirmationGeneration.current) { releaseImages(added); return; }
      imagesRef.current = [...imagesRef.current, ...added]; setImages(imagesRef.current);
    } catch (error) {
      if (generation === confirmationGeneration.current) setImageError(error instanceof Error ? error.message : "Cannot attach these images.");
    } finally {
      imageBusyRef.current = false;
      if (generation === confirmationGeneration.current) setImageBusy(false);
    }
  }

  function removeImage(image: DraftImage, invoker: HTMLButtonElement) {
    if (confirmBusyRef.current || imageBusyRef.current) return;
    focusNeighborAfterImageRemove(invoker, attachButton.current);
    releaseImages([image]);
    imagesRef.current = imagesRef.current.filter((entry) => entry.id !== image.id);
    setImages(imagesRef.current);
  }

  const imageSupport = computeImageSupportState(images.length, imageToolsLookup, draft.harnessId);
  const { imageTools, imageToolsPending, imageCheckBlocksStart } = imageSupport;
  const retryImageCapabilities = (source: "failed" | "unsupported") => {
    if (confirmBusy || imageToolsPending || !readImageCapabilities.current) return;
    restoreImageFocus.current = document.activeElement === retryImageButton.current;
    setImageRetrySource(source);
    setImageToolsLookup("retrying");
    readImageCapabilities.current();
  };

  useLayoutEffect(() => {
    if (!restoreImageFocus.current || imageCheckBlocksStart) return;
    restoreImageFocus.current = false;
    if (document.activeElement !== document.body) return;
    const target = confirmBusy ? cancelButton.current : promptRef.current;
    target?.focus();
  }, [imageCheckBlocksStart, confirmBusy]);

  const imageUsage = formatImageUsage(images);
  const { handoverValidation, continuationShellBlocked, recommendationShellBlocked, canConfirm } = computeConfirmationReadiness({
    confirmBusy, imageBusy, imageCheckBlocksStart, continuationSeed, recommendationSeed, initialPrompt, harnessId: draft.harnessId, recoveryState, selectable, detectedHarnessIds,
  });

  useEffect(() => {
    let cancelled = false;
    if (retryingList) return;
    setDetectionComplete(false);
    setDetectionStatuses({});
    void Promise.all(
      harnesses
        .filter((harness) => harness.id !== "generic-shell" && !harness.retired)
        .map(async (harness) => {
          const result = await detectHarnessStatusSafe(harness);
          if (!cancelled) setDetectionStatuses((current) => ({ ...current, [harness.id]: result }));
        }),
    ).then(() => {
      if (cancelled) return;
      setDetectionComplete(true);
      setRetryFeedback(current => current === "checking" ? "complete" : null);
    });
    return () => { cancelled = true; };
  }, [harnessesKey, detectionAttempt, retryingList]);

  useEffect(() => {
    promptRef.current?.focus();
    return () => { confirmationGeneration.current += 1; };
  }, []);

  useEffect(() => {
    if (!detectionComplete || recoveredSelectionRef.current) return;
    if (continuationSeed && !selectable.some(tool => tool.id === draft.harnessId)) {
      if (draft.harnessId) handleHarnessChange("");
      return;
    }
    setDraft((current) => syncDraftAfterDetection(current, recoveredSelectionRef.current, selectable));
  }, [detectionComplete, selectable, reviewRecoveredSelection, continuationSeed, draft.harnessId]);

  useEffect(() => {
    if (!continuationSeed?.model || selectionEdited.current || !selectedCatalog) return;
    if (draft.harnessId !== continuationSeed.harnessId) return;
    if (models.length > 0 && draft.model && !models.includes(draft.model)) setCustomModelRequested(true);
  }, [continuationSeed?.harnessId, continuationSeed?.model, selectedCatalog, models, draft.harnessId, draft.model]);

  useEffect(() => {
    if (!recommendationSeed?.model || selectionEdited.current || !selectedCatalog) return;
    if (draft.harnessId !== recommendationSeed.harnessId) return;
    if (draft.model === recommendationSeed.model && !models.includes(draft.model)) {
      setDraft((current) => (current.model === recommendationSeed.model ? { ...current, model: "" } : current));
    }
  }, [recommendationSeed?.harnessId, recommendationSeed?.model, selectedCatalog, models, draft.harnessId, draft.model]);

  useEffect(() => {
    const { harnessId } = draft;
    if (!harnessId) { setModelLookup(null); return; }
    let cancelled = false;
    setModelLookup({ harnessId, catalog: null });
    async function load() {
      try {
        const catalog = await window.orkworks.getProviderModels(harnessId);
        if (!cancelled) setModelLookup({ harnessId, catalog });
      } catch {
        if (!cancelled) setModelLookup({ harnessId, catalog: { models: [] } });
      }
    }
    void load();
    return () => { cancelled = true; };
  }, [draft.harnessId]);

  function handleHarnessChange(id: string) {
    setRetryFeedback(null);
    selectionEdited.current = true;
    recoveredSelectionRef.current = false;
    setReviewRecoveredSelection(false);
    setMoreModels(false);
    setReasoningEffort("");
    setCustomModelRequested(false);
    const h = selectable.find((entry) => entry.id === id);
    setDraft({ harnessId: id, model: h?.defaultModel ?? "" });
  }

  function handleModelSelect(value: string) {
    if (value === MORE_MODELS_VALUE) { setMoreModels(true); return; }
    selectionEdited.current = true;
    setReasoningEffort("");
    if (value === CUSTOM_MODEL_VALUE) {
      setCustomModelRequested(true);
      setDraft((current) => ({ ...current, model: modelChoice.custom ? current.model : "" }));
      setTimeout(() => customModelInput.current?.focus(), 0);
      return;
    }
    setCustomModelRequested(false);
    setDraft((current) => ({ ...current, model: value }));
  }

  function recoverDraft(id: number, replace = false) {
    if (!recovery || confirmBusyRef.current || imageBusyRef.current) return;
    if (!replace && hasUnsavedDraftChanges(initialPrompt, imagesRef.current.length, selectionEdited.current, worktreeMode)) {
      recoveryFocusTarget.current = "keep";
      setReplaceRecoveryId(id);
      return;
    }
    const snapshot = recovery.restore(id);
    if (!snapshot) return;
    releaseImages(imagesRef.current);
    imagesRef.current = [];
    setImages([]);
    setImageError("");
    setLaunchError("");
    recoveredSelectionRef.current = true;
    setReviewRecoveredSelection(true);
    setInitialPrompt(snapshot.prompt);
    setDraft({ harnessId: snapshot.harnessId, model: snapshot.model });
    setCustomModelRequested(snapshot.customModel);
    setReasoningEffort(snapshot.reasoningEffort);
    setMoreModels(false);
    setWorktreeMode("current");
    selectionEdited.current = false;
    setReplaceRecoveryId(null);
    setRecoveryUnavailable(false);
    setAcknowledgedOutcome(null);
    promptRef.current?.focus();
  }

  const claude = continuationSeed && detectionComplete && !startInWorktree && !images.length
    ? claudeStartTarget(continuationSeed.predecessorSessionId, capacitySessions, selectable,
      providerRuntime?.providers ?? null, draft.harnessId)
    : undefined;
  // Capacity may change while checking the executable or hashing the note.
  const claudeEligible = useRef(false);
  useLayoutEffect(() => { claudeEligible.current = Boolean(claude); }, [claude]);

  const handleConfirm = useCallback(async (invoker: HTMLElement, keyEvent?: React.KeyboardEvent, withoutRecovery = false, startClaude = false) => {
    if (startClaude && (!claude || !initialPrompt.trim() || imagesRef.current.length)) return;
    const targetId = startClaude ? "claude-code" : draft.harnessId;
    const model = startClaude ? claude?.defaultModel ?? "" : modelChoice.model;
    const effort = startClaude ? "" : selectedEffort;
    const custom = !startClaude && modelChoice.custom;
    if (isConfirmBlocked(canConfirm, confirmBusyRef.current, imageBusyRef.current, imagesRef.current.length, imageTools, targetId)) return;
    keyEvent?.preventDefault();
    const snapshot = buildRecoverySubmissionSnapshot(
      startInWorktree || imagesRef.current.length > 0 || Boolean(continuationSeed) || Boolean(recommendationSeed),
      initialPrompt, targetId, model, effort, custom,
    );
    const reservationOutcome = resolveReservationOutcome(recovery?.begin(snapshot, withoutRecovery, acknowledgedOutcome));
    if (reservationOutcome.action === "abort") return;
    if (reservationOutcome.action === "unavailable") { setRecoveryUnavailable(true); return; }
    setRecoveryUnavailable(false);
    confirmBusyRef.current = true;
    const selectedHarness = selectable.find((harness) => harness.id === targetId);
    const generation = confirmationGeneration.current;
    launchInvoker.current = document.activeElement === invoker ? invoker : null;
    setConfirmBusy(true);
    setImageError("");
    setLaunchError("");
    try {
      const verification = await verifySelectedHarnessAvailable(selectedHarness);
      if (generation !== confirmationGeneration.current) return;
      if (verification.kind === "error") { setLaunchError(verification.error); return; }
      if (verification.kind === "ok") {
        setDetectionStatuses((current) => ({ ...current, [verification.harnessId]: verification.freshStatus }));
      }
      const harnessId = targetId || undefined;
      const trimmedHandover = initialPrompt.trim();
      const continuationLineage = await buildContinuationLineage(continuationSeed, trimmedHandover);
      if (generation !== confirmationGeneration.current) return;
      if (startClaude && !claudeEligible.current) {
        setLaunchError("Claude Code handover availability changed. Review the draft before starting.");
        return;
      }
      if (!startClaude) persistNewSessionSelection(harnessId, model, custom);
      await onConfirm(
        buildCreateSessionOptions({
          harnessId, model, selectedEffort: effort, trimmedHandover, continuationLineage, startInWorktree, baseRef, workspacePath, images: imagesRef.current,
        }),
        reservationOutcome.attemptId,
      );
    } catch (error) {
      if (generation === confirmationGeneration.current) {
        setLaunchError(continuationSeed && !(error instanceof CreateSessionError && error.reason === "workspace-conflict")
          ? "Handover unconfirmed. Copy your edits before leaving this draft. Check for a new session and any changes before starting again."
          : formatLaunchError(error));
      }
    } finally {
      confirmBusyRef.current = false;
      if (generation === confirmationGeneration.current) setConfirmBusy(false);
    }
  }, [claude, selectedEffort, canConfirm, draft.harnessId, modelChoice.model, modelChoice.custom, imageTools, initialPrompt, onConfirm, selectable, workspacePath, startInWorktree, baseRef, recovery, acknowledgedOutcome, continuationSeed, recommendationSeed]);

  useLayoutEffect(() => {
    if (confirmBusy) return;
    const invoker = launchInvoker.current;
    launchInvoker.current = null;
    if (!invoker || document.activeElement !== document.body) return;
    if (invoker.isConnected) invoker.focus();
    if (document.activeElement === document.body) promptRef.current?.focus();
  }, [confirmBusy]);

  useEffect(() => {
    const composer = composerRef.current;
    if (!composer) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        handleCancel();
      }
    };
    composer.addEventListener("keydown", onKeyDown);
    return () => composer.removeEventListener("keydown", onKeyDown);
  }, [handleCancel]);

  function handlePromptKeyDown(e: React.KeyboardEvent<HTMLTextAreaElement>) {
    if (isPlainPromptSubmitKey(e, e.currentTarget)) {
      void handleConfirm(e.currentTarget, e);
    }
  }

  function handleDrop(event: React.DragEvent) {
    event.preventDefault();
    setFileDragDepth(0);
    if (confirmBusy || imageBusyRef.current) return;
    const files = Array.from(event.dataTransfer.files);
    if (files.length) void addImages(files);
    else setImageError("Drop PNG, JPEG, or WebP image files.");
  }

  function handlePaste(event: React.ClipboardEvent) {
    const files = extractClipboardFiles(event.clipboardData);
    if (!files.length) return;
    if (confirmBusy) { event.preventDefault(); return; }
    if (imageBusyRef.current) {
      setImageError("An image is still loading. Paste the image again when it finishes.");
      return; // Preserve the browser's normal text paste while images are busy.
    }
    event.preventDefault();
    insertPastedPromptText(promptRef.current, event.target, event.clipboardData.getData("text/plain"), setInitialPrompt);
    void addImages(files);
  }

  function handleResetRecoveredDefaults() {
    selectionEdited.current = true;
    if (recoveryState.restoredModelUnavailable) {
      setDraft((current) => ({ ...current, model: "" }));
      setCustomModelRequested(false);
    }
    setReasoningEffort("");
    promptRef.current?.focus();
  }

  function handleRetryBranchLookup() {
    if (branchLookup !== "failed" || confirmBusy || !readBranches.current) return;
    setBranchLookup("retrying");
    readBranches.current();
  }

  async function retryDetection() {
    setRetryFeedback("checking");
    promptRef.current?.focus();
    setDetectionComplete(false);
    if (harnessListStatus === "failed" && onRetryHarnessList) {
      // Wait for the refreshed list before checking tools, even if its contents are unchanged.
      setRetryingList(true);
      await onRetryHarnessList().catch(() => {
        // App reports failed list requests through harnessListStatus.
      });
      setRetryingList(false);
    }
    setDetectionAttempt(attempt => attempt + 1);
  }

  const setup = harnessListStatus !== "loading" && detectionComplete && !continuationSeed && !recommendationSeed
    ? codingToolSetup(harnessListStatus, harnesses, detectionStatuses)
    : null;
  const showRecoveredToolUnavailable = reviewRecoveredSelection && detectionComplete
    && !canStartNewSession(selectable, draft.harnessId, detectedHarnessIds);

  return (
    <section ref={composerRef} className="new-session-composer" aria-labelledby="new-session-title"
      data-image-drop-active={fileDragDepth > 0 && !confirmBusy && !imageBusy || undefined}
      onDragEnter={(event) => { if (event.dataTransfer.types.includes("Files")) setFileDragDepth((depth) => depth + 1); }}
      onDragLeave={() => setFileDragDepth((depth) => Math.max(0, depth - 1))}
      onDragEnd={() => setFileDragDepth(0)}
      onDragOver={(event) => handleComposerDragOver(event, confirmBusyRef.current || imageBusyRef.current)}
      onDrop={handleDrop}
      onPaste={handlePaste}>
      <div className="new-session-composer-card">
        <header className="new-session-header">
          <p className="new-session-introduction">
            <span className="new-session-phrase new-session-joined-phrase">{"Hi,\u00a0I’m\u00a0"}<span className="new-session-choice">
              <select
                id="nsd-harness"
                className="new-session-select new-session-select--truncate"
                aria-label="Coding tool"
                title={selectedTool.label}
                value={draft.harnessId}
                onChange={(e) => handleHarnessChange(e.target.value)}
                disabled={confirmBusy || !hasToolAlternative}
              >
                {toolOptions.map(({ id, label, disabled }) => <option key={id} value={id} disabled={disabled}>{label}</option>)}
              </select>
              {hasToolAlternative && <ChevronDown size={16} aria-hidden="true" />}
            </span>,</span>{" "}
            {renderModelControls(draft, modelState, confirmBusy, customModelInput, handleModelSelect, (value) => {
              selectionEdited.current = true;
              setDraft((current) => ({ ...current, model: value }));
            })}
            {renderEffortControl(modelState, confirmBusy, (value) => { selectionEdited.current = true; setReasoningEffort(value); })}
            {renderLocationControls({
              branchCatalog, workspacePath, workspaceDisplayPath, worktreeMode, baseRef, baseBranch, confirmBusy, locationChoice,
              onChangeWorktreeMode: (mode) => { selectionEdited.current = true; setWorktreeMode(mode); },
              onChangeBaseRef: setBaseRef,
            })}
          </p>
          {renderWorkspaceContextRow(workspacePath, workspaceDisplayPath, startInWorktree, harnesses, confirmBusy, onOpenUsage)}
          <output id="nsd-tool-status" className="new-session-lookup-status">
            {retryFeedback === "checking" && "Checking coding tools…"}
            {retryFeedback === "complete" && detectionComplete && harnessListStatus === "ready"
              && availableToolsMessage(selectable, confirmBusy, id => {
                handleHarnessChange(id);
                promptRef.current?.focus();
              })}
          </output>
          {setup && (
            <div className="new-session-tool-setup">
              <span role="status">{setup.message}</span>
              {setup.showInstallLink && <CodingToolSetupLink />}
              {setup.canRetry && (harnessListStatus !== "failed" || onRetryHarnessList) && (
                <Button size="sm" disabled={confirmBusy} onClick={retryDetection}>Retry detection</Button>
              )}
              {onOpenCodingTools && (
                <Button size="sm" disabled={confirmBusy} onClick={onOpenCodingTools}>Open Coding tools</Button>
              )}
            </div>
          )}
          <output id="nsd-model-status" className="new-session-lookup-status">
            {modelLookupPending ? "Checking available models…" : ""}
          </output>
          {modelState.orchestratorHint && (
            <p className="new-session-workspace-context" data-antigravity-orchestrator-hint>
              {modelState.orchestratorHint}
            </p>
          )}
          <output id="nsd-branch-status" className="new-session-lookup-status">
            {branchLookup === "loading" ? "Checking which branches are available… You can still start in the current workspace." : ""}
          </output>
          <h2 id="new-session-title"><label htmlFor="nsd-prompt">{continuationSeed ? "Continue in fresh session" : "What can I do for you today?"}</label></h2>
          {continuationSeed && (
            <p className="new-session-workspace-context" data-continuation-seed-summary>
              Continuing from {continuationSeed.predecessorLabel} · Continuation #{continuationSeed.continuationIndex} · Untrusted work context ({handoverValidation?.bytes.toLocaleString() ?? 0} / {MAX_CONTINUATION_HANDOVER_BYTES.toLocaleString()} bytes)
            </p>
          )}
          {continuationSeed && (
            <CappedContinuation
              predecessorId={continuationSeed.predecessorSessionId}
              checkpointAt={continuationSeed.checkpointAt}
              sessions={capacitySessions}
              selectable={selectable}
              selectedId={draft.harnessId}
              providerRuntime={providerRuntime}
              detecting={!detectionComplete}
              busy={confirmBusy || imageBusy}
              onSwitch={handleHarnessChange}
              canStartClaude={canConfirm && Boolean(initialPrompt.trim())}
              onStartClaude={claude ? button => void handleConfirm(button, undefined, false, true) : undefined}
            />
          )}
          {recommendationSeed && !continuationSeed && (
            <>
              <p className="new-session-workspace-context" data-recommendation-draft-summary>
                Drafting from recommendation: {recommendationSeed.recommendationTitle}
              </p>
              {recommendationSeed.unverifiedAdvice && (
                <p className="advice-warning" role="note">{unverifiedAdviceWarning}</p>
              )}
            </>
          )}
        </header>

        <div className="new-session-body">
          {renderInterruptedDraftSection({
            recovery, workspacePath, replaceRecoveryId, busy: confirmBusy || imageBusy, keepDraftButton, recoverDraftButton, onRecover: recoverDraft,
            onKeepCurrentDraft: () => { recoveryFocusTarget.current = "recover"; setReplaceRecoveryId(null); },
            onDiscard: (id) => { recovery?.discard(id); setReplaceRecoveryId(null); promptRef.current?.focus(); },
          })}
          {renderRestoredOutcomeSection(recoveryState, confirmBusy, setAcknowledgedOutcome)}
          {showRecoveredToolUnavailable && (
            <output className="new-session-draft-recovery">The recovered coding tool is unavailable. Choose an available coding tool before starting.</output>
          )}
          {renderRestoredSelectionUnavailableSection(selectedCatalog, recoveryState, draft.model, reasoningEffort, confirmBusy, handleResetRecoveredDefaults)}
          {renderWorktreeRecoveryNotices(branchLookup, retryingBranches, branchCatalog, confirmBusy, retryBranchButton, handleRetryBranchLookup)}
          <div className="new-session-row new-session-row--prompt">
            <textarea
              ref={promptRef}
              id="nsd-prompt"
              data-shell-composer-focus
              className="new-session-textarea"
              aria-label="Initial prompt"
              aria-describedby="nsd-prompt-hint"
              value={initialPrompt}
              onChange={(e) => setInitialPrompt(e.target.value)}
              onKeyDown={handlePromptKeyDown}
              placeholder="Tell me what you’re working on…"
              rows={7}
              disabled={confirmBusy}
            />
          </div>
          {renderImageAttachmentSection({
            fileInput, attachButton, retryImageButton, images, imageSupport, imageBusy, confirmBusy, imageUsage, imageRetrySource, imageError,
            onSelectFiles: (files) => { void addImages(files); },
            onAttachClick: () => { if (!confirmBusyRef.current && !imageBusyRef.current) fileInput.current?.click(); },
            onRemoveImage: removeImage, onRetryImageCheck: retryImageCapabilities,
          })}

          <footer className="new-session-footer">
            {renderFooterNotices({
              continuationShellBlocked,
              recommendationShellBlocked,
              handoverError: handoverValidation?.error,
              launchError,
              recoveryUnavailable,
              canConfirm,
              hasReadyImages: images.length > 0 && !imageCheckBlocksStart,
              onConfirmWithoutRecovery: (target) => { void handleConfirm(target, undefined, true); },
            })}
            <div className="new-session-actions">
              <button type="button" ref={cancelButton} className="new-session-cancel" onClick={handleCancel}>Cancel</button>
              <button
                type="button"
                className="new-session-confirm"
                onClick={(event) => void handleConfirm(event.currentTarget)}
                disabled={!canConfirm}
              >
                {confirmBusy ? "Starting…" : startLabel} <ArrowUpRight size={16} aria-hidden="true" />
              </button>
            </div>
          </footer>
        </div>
      </div>
    </section>
  );
}
