import Button from "./Button";
import { backendFetch } from "../backendAccess.ts";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { ArrowUpRight, ChevronDown, Paperclip } from "lucide-react";
import type { HarnessConfig, CreateSessionOptions, IntegrationStatusResult } from "../harnessTypes";
import type { ProviderModelsResponse } from "../providerTypes";
import type { CreationDraftOutcome, CreationDraftRecoveryControls } from "../creationDraftRecovery";
import { getWorkspaceGitBranches, type ProviderRuntimeResponse, type WorkspaceGitBranchOption, type WorkspaceGitBranchesResponse } from "../api";
import { getHarnessDetectionStatus } from "../harnessDetection";
import { CUSTOM_MODEL_VALUE, canStartNewSession, detectedSelectableHarnesses, resolveModelChoice, syncDraftWithHarnesses, type NewSessionDraft } from "../newSessionDialogState";
import { MAX_CONTINUATION_HANDOVER_BYTES, computeHandoverDigest, frameUntrustedContinuationHandover, validateContinuationHandover, type OrdinaryContinuationDraft } from "../ordinaryContinuation";

import { IMAGE_ACCEPT, IMAGE_LIMITS, formatImageBytes, prepareImageBatch, releaseImages, type DraftImage } from "../sessionImages";

interface NewSessionDialogProps {
  workspacePath?: string;
  workspaceDisplayPath?: string;
  harnesses: HarnessConfig[];
  providerRuntime: ProviderRuntimeResponse | null;
  recovery?: CreationDraftRecoveryControls;
  continuationSeed?: OrdinaryContinuationDraft | null;
  onConfirm: (opts: CreateSessionOptions, attemptId?: number) => Promise<void>;
  onCancel: () => void;
  onOpenUsage?: (trigger: HTMLButtonElement) => void;
}

const recoveryOutcomeMessage: Record<CreationDraftOutcome, string> = {
  "not-submitted": "Not submitted. Start will run the current availability checks.",
  "workspace-unavailable": "Workspace unavailable. The earlier attempt was rejected.",
  unconfirmed: "Start outcome unconfirmed. Check Sessions for an existing launch before starting again.",
  accepted: "The previous start was accepted. Starting again will create another session.",
};

function harnessLabel(name: string, state: string | undefined, resetHint: string | null | undefined): string {
  if (state === "capped") {
    return `${name} (capped · ${resetHint?.trim() || "reset time unknown"})`;
  }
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
  return {
    harnessId: savedHarnessId,
    model: savedModel ?? "",
  };
}

function resolveInitialDraft(harnesses: HarnessConfig[], continuationSeed?: OrdinaryContinuationDraft | null) {
  if (continuationSeed?.harnessId && harnesses.some((harness) => harness.id === continuationSeed.harnessId && !harness.retired)) {
    return {
      harnessId: continuationSeed.harnessId,
      model: continuationSeed.model,
    };
  }
  const savedDraft = getSavedDraft();
  if (savedDraft && harnesses.some((harness) => harness.id === savedDraft.harnessId && !harness.retired)) {
    return savedDraft;
  }
  return syncDraftWithHarnesses(
    { harnessId: "", model: "" },
    harnesses,
  );
}

export default function NewSessionDialog({
  workspacePath = "",
  workspaceDisplayPath,
  harnesses,
  providerRuntime,
  recovery,
  continuationSeed = null,
  onConfirm,
  onCancel,
  onOpenUsage,
}: NewSessionDialogProps) {
  const harnessesKey = useMemo(
    () => JSON.stringify(harnesses.map((harness) => [harness.id, harness.name, harness.retired, harness.launch, harness.integration])),
    [harnesses],
  );
  const [detectionStatuses, setDetectionStatuses] = useState<Record<string, IntegrationStatusResult | undefined>>({});
  const [detectionComplete, setDetectionComplete] = useState(false);
  const detectedHarnessIds = useMemo(() => new Set([
    "generic-shell",
    ...Object.entries(detectionStatuses)
      .filter(([, result]) => result?.ok === true && result.status.toolDetected)
      .map(([harnessId]) => harnessId),
  ]), [detectionStatuses]);
  const selectable = useMemo(
    () => detectedSelectableHarnesses(harnesses, detectedHarnessIds)
      .filter((harness) => !continuationSeed || harness.id !== "generic-shell"),
    [detectedHarnessIds, harnessesKey, continuationSeed],
  );
  const [draft, setDraft] = useState(() => resolveInitialDraft(harnesses, continuationSeed));
  const [initialPrompt, setInitialPrompt] = useState(() => continuationSeed?.handoverText ?? "");
  const [worktreeMode, setWorktreeMode] = useState<"current" | "new">("current");
  const [branchLookup, setBranchLookup] = useState<WorkspaceGitBranchesResponse | "loading" | "failed" | "retrying" | null>(null);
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
  const [imageToolsLookup, setImageToolsLookup] = useState<"loading" | "failed" | "retrying" | string[]>("loading");
  const imageCapabilityGeneration = useRef(0);
  const readImageCapabilities = useRef<(() => void) | null>(null);
  const retryImageButton = useRef<HTMLButtonElement>(null);
  const restoreImageFocus = useRef(false);
  const [imageRetrySource, setImageRetrySource] = useState<"failed" | "unsupported" | null>(null);
  const fileInput = useRef<HTMLInputElement>(null);
  const attachButton = useRef<HTMLButtonElement>(null);
  const [modelLookup, setModelLookup] = useState<{ harnessId: string; catalog: ProviderModelsResponse | null } | null>(null);
  const selectedLookup = modelLookup?.harnessId === draft.harnessId ? modelLookup : null;
  const selectedCatalog = selectedLookup?.catalog;
  const models = selectedCatalog?.models ?? [];
  const modelLookupPending = selectedLookup?.catalog === null && draft.harnessId !== "generic-shell";
  const [moreModels, setMoreModels] = useState(false);
  const visibleModels = draft.harnessId === "claude-code" && !moreModels
    ? models.filter(model => CLAUDE_MAIN_MODELS.has(model) || model === draft.model)
    : models;
  const [customModelRequested, setCustomModelRequested] = useState(() =>
    continuationSeed ? false : localStorage.getItem(LS_MODEL_CUSTOM_KEY) === "1"
  );
  const modelChoice = resolveModelChoice(models, draft.model, customModelRequested);
  const selectedModel = models.includes(draft.model) ? draft.model : "";
  const customModelInput = useRef<HTMLInputElement>(null);
  const [reasoningEffort, setReasoningEffort] = useState("");
  const efforts = draft.harnessId === "codex"
    ? selectedCatalog?.modelOptions?.find((option) => option.id === selectedModel)?.reasoningEfforts ?? [] : [];
  const selectedEffortOption = efforts.find((effort) => effort.id === reasoningEffort);
  const selectedEffort = selectedEffortOption?.id ?? "";
  const effortLabel = selectedEffort ? `${selectedEffort} effort` : "tool default effort";
  const effortDescription = selectedEffortOption?.description?.trim();
  const selectionPunctuation = workspacePath ? "," : ".";
  const modelPunctuation = !modelChoice.custom && efforts.length === 0 ? selectionPunctuation : "";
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
  const [acknowledgedOutcome, setAcknowledgedOutcome] = useState<{ id: number; outcome: CreationDraftOutcome } | null>(null);
  const restored = recovery?.restored;
  const requiresAcknowledgment = restored?.outcome === "unconfirmed" || restored?.outcome === "accepted";
  const acknowledged = restored?.id === acknowledgedOutcome?.id && restored?.outcome === acknowledgedOutcome?.outcome;
  const restoredModelUnavailable = reviewRecoveredSelection && !!draft.model && modelChoice.model !== draft.model;
  const restoredEffortUnavailable = reviewRecoveredSelection && !!reasoningEffort && selectedEffort !== reasoningEffort;
  const promptRef = useRef<HTMLTextAreaElement>(null);
  const cancelButton = useRef<HTMLButtonElement>(null);
  const confirmationGeneration = useRef(0);
  const launchInvoker = useRef<HTMLElement | null>(null);
  useLayoutEffect(() => {
    const requested = recoveryFocusTarget.current;
    recoveryFocusTarget.current = null;
    if (!requested) return;
    const button = requested === "keep" ? keepDraftButton.current : recoverDraftButton.current;
    const target = button && !button.disabled ? button : confirmBusy ? cancelButton.current : promptRef.current;
    target?.focus();
  }, [replaceRecoveryId, confirmBusy]);
  const handleCancel = useCallback(() => {
    confirmationGeneration.current += 1;
    onCancel();
  }, [onCancel]);
  const pendingHarness = !detectionComplete && draft.harnessId
    ? harnesses.find((harness) => harness.id === draft.harnessId && !harness.retired && !selectable.some((entry) => entry.id === harness.id))
    : undefined;
  const toolOptions = selectable.map(({ id, name }) => {
    const provider = providerRuntime?.providers.find((entry) => entry.id === id);
    return { id, label: harnessLabel(name, provider?.effectiveState, provider?.runtime.resetHint), disabled: false };
  });
  if (pendingHarness) {
    toolOptions.unshift({ id: pendingHarness.id, label: `${pendingHarness.name} (checking availability…)`, disabled: true });
  }
  if (toolOptions.length === 0) {
    toolOptions.push({ id: "", label: "Default shell", disabled: false });
  }
  if (reviewRecoveredSelection && !toolOptions.some(option => option.id === draft.harnessId)) {
    toolOptions.unshift({ id: draft.harnessId, label: `${draft.harnessId || "Previous default shell"} (unavailable)`, disabled: true });
  }
  const selectedTool = toolOptions.find((option) => option.id === draft.harnessId) ?? toolOptions[0];
  const hasToolAlternative = toolOptions.some((option) => !option.disabled && option.id !== selectedTool.id);

  useEffect(() => {
    let cancelled = false;
    async function loadImageCapabilities() {
      const generation = ++imageCapabilityGeneration.current;
      try {
        const url = await window.orkworks.getBackendUrl();
        const response = await backendFetch(`${url}/session-image-context`);
        const capability = response.ok ? await response.json() : null;
        if (cancelled || generation !== imageCapabilityGeneration.current) return;
        if (capability?.version === 1 && Array.isArray(capability.supportedHarnesses)) {
          setImageToolsLookup(capability.supportedHarnesses.filter((id: unknown): id is string => typeof id === "string"));
        } else {
          setImageToolsLookup("failed");
        }
      } catch {
        if (!cancelled && generation === imageCapabilityGeneration.current) {
          setImageToolsLookup("failed");
        }
      }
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
        setBaseRef(
          catalog.defaultFullRef
            ?? catalog.defaultRef
            ?? catalog.refs[0]?.fullRef
            ?? catalog.refs[0]?.name
            ?? "",
        );
      } catch {
        if (!cancelled) setBranchLookup("failed");
      } finally {
        pending = false;
      }
    }

    readBranches.current = loadBranches;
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
    if (document.activeElement === invoker) {
      const row = invoker.closest("li");
      const neighbor = row?.nextElementSibling ?? row?.previousElementSibling;
      const target = neighbor?.querySelector<HTMLButtonElement>("button") ?? attachButton.current;
      target?.focus();
    }
    releaseImages([image]);
    imagesRef.current = imagesRef.current.filter((entry) => entry.id !== image.id);
    setImages(imagesRef.current);
  }
  const imageTools = Array.isArray(imageToolsLookup) ? imageToolsLookup : [];
  const imageToolsLoading = imageToolsLookup === "loading";
  const imageToolsRetrying = imageToolsLookup === "retrying";
  const imageToolsPending = imageToolsLoading || imageToolsRetrying;
  const imageCheckLoading = images.length > 0 && imageToolsLoading;
  const imageCheckFailed = images.length > 0 && imageToolsLookup === "failed";
  const imageUnsupported = images.length > 0 && Array.isArray(imageToolsLookup) && !imageTools.includes(draft.harnessId);
  const imageCheckRetrying = images.length > 0 && imageToolsRetrying;
  const imageCheckBlocksStart = imageCheckLoading || imageCheckRetrying || imageCheckFailed || imageUnsupported;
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
  const imageBytes = images.reduce((total, image) => total + image.bytes, 0);
  const imageUsage = images.length
    ? `${images.length} of ${IMAGE_LIMITS.count} images · ${formatImageBytes(imageBytes)} / ${IMAGE_LIMITS.totalMiB} MiB`
    : `Up to ${IMAGE_LIMITS.count} images · ${IMAGE_LIMITS.totalMiB} MiB total`;
  const handoverValidation = continuationSeed ? validateContinuationHandover(initialPrompt) : null;
  const continuationShellBlocked = Boolean(continuationSeed) && (!draft.harnessId || draft.harnessId === "generic-shell");
  const canConfirm = !confirmBusy && !imageBusy && !imageCheckBlocksStart
    && !continuationShellBlocked
    && (!handoverValidation || handoverValidation.valid)
    && (!requiresAcknowledgment || acknowledged)
    && !restoredModelUnavailable && !restoredEffortUnavailable
    && canStartNewSession(selectable, draft.harnessId, detectedHarnessIds);

  useEffect(() => {
    let cancelled = false;
    setDetectionComplete(false);
    setDetectionStatuses({});
    void Promise.all(
      harnesses
        .filter((harness) => harness.id !== "generic-shell" && !harness.retired)
        .map(async (harness) => {
          let result: IntegrationStatusResult;
          try {
            result = await getHarnessDetectionStatus(harness);
          } catch (error) {
            result = {
              ok: false,
              error: error instanceof Error ? error.message : "Coding tool detection unavailable.",
            };
          }
          if (!cancelled) {
            setDetectionStatuses((current) => ({ ...current, [harness.id]: result }));
          }
        }),
    ).then(() => {
      if (!cancelled) {
        setDetectionComplete(true);
      }
    });
    return () => {
      cancelled = true;
    };
  }, [harnessesKey]);

  useEffect(() => {
    promptRef.current?.focus();
    return () => { confirmationGeneration.current += 1; };
  }, []);

  useEffect(() => {
    if (!detectionComplete || recoveredSelectionRef.current) return;
    setDraft((current) => recoveredSelectionRef.current ? current : selectable.length === 0
      ? { harnessId: "", model: "" }
      : syncDraftWithHarnesses(current, selectable, getSavedDraft()));
  }, [detectionComplete, selectable, reviewRecoveredSelection]);

  useEffect(() => {
    if (!continuationSeed?.model || selectionEdited.current || !selectedCatalog) return;
    if (draft.harnessId !== continuationSeed.harnessId) return;
    if (models.length > 0 && draft.model && !models.includes(draft.model)) {
      setCustomModelRequested(true);
    }
  }, [continuationSeed?.harnessId, continuationSeed?.model, selectedCatalog, models, draft.harnessId, draft.model]);

  useEffect(() => {
    const { harnessId } = draft;
    if (!harnessId) {
      setModelLookup(null);
      return;
    }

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
    selectionEdited.current = true;
    recoveredSelectionRef.current = false;
    setReviewRecoveredSelection(false);
    setMoreModels(false);
    setReasoningEffort("");
    setCustomModelRequested(false);
    const h = selectable.find((h) => h.id === id);
    setDraft({
      harnessId: id,
      model: h?.defaultModel ?? "",
    });
  }

  function recoverDraft(id: number, replace = false) {
    if (!recovery || confirmBusyRef.current || imageBusyRef.current) return;
    if (!replace && (initialPrompt || imagesRef.current.length || selectionEdited.current || worktreeMode !== "current")) {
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

  const handleConfirm = useCallback(async (invoker: HTMLElement, keyEvent?: React.KeyboardEvent, withoutRecovery = false) => {
    if (!canConfirm || confirmBusyRef.current || imageBusyRef.current || (imagesRef.current.length > 0 && !imageTools.includes(draft.harnessId))) return;
    keyEvent?.preventDefault();
    const reservation = recovery?.begin(startInWorktree || imagesRef.current.length || continuationSeed ? null : {
      prompt: initialPrompt,
      harnessId: draft.harnessId,
      model: modelChoice.model ?? "",
      reasoningEffort: selectedEffort,
      customModel: modelChoice.custom,
    }, withoutRecovery, acknowledgedOutcome);
    if (reservation?.kind === "stale" || reservation?.kind === "acknowledgment-required") return;
    if (reservation?.kind === "unavailable") {
      setRecoveryUnavailable(true);
      return;
    }
    const attemptId = reservation?.kind === "reserved" ? reservation.id : undefined;
    setRecoveryUnavailable(false);
    confirmBusyRef.current = true;
    const selectedHarness = selectable.find((harness) => harness.id === draft.harnessId);
    const generation = confirmationGeneration.current;
    launchInvoker.current = document.activeElement === invoker ? invoker : null;
    setConfirmBusy(true);
    setImageError("");
    setLaunchError("");
    try {
      if (selectedHarness && selectedHarness.id !== "generic-shell") {
        try {
          const freshStatus = await getHarnessDetectionStatus(selectedHarness);
          if (generation !== confirmationGeneration.current) return;
          if (freshStatus.ok !== true) {
            setLaunchError(`Cannot check ${selectedHarness.name} availability. Check the coding tool settings and try again.`);
            return;
          }
          if (!freshStatus.status.toolDetected) {
            setLaunchError(`${selectedHarness.name} could not be found. Check that it is installed and try again.`);
            return;
          }
          setDetectionStatuses((current) => ({ ...current, [selectedHarness.id]: freshStatus }));
        } catch {
          if (generation !== confirmationGeneration.current) return;
          setLaunchError(`Cannot check ${selectedHarness.name} availability. Check the coding tool settings and try again.`);
          return;
        }
      }
      if (generation !== confirmationGeneration.current) return;
      const harnessId = draft.harnessId || undefined;
      const model = modelChoice.model;
      try {
        if (harnessId) localStorage.setItem(LS_HARNESS_KEY, harnessId);
        if (model) localStorage.setItem(LS_MODEL_KEY, model);
        else localStorage.removeItem(LS_MODEL_KEY);
        if (modelChoice.custom && model) localStorage.setItem(LS_MODEL_CUSTOM_KEY, "1");
        else localStorage.removeItem(LS_MODEL_CUSTOM_KEY);
      } catch {
        // Remembering the selection is optional; submit the current draft.
      }
      const trimmedHandover = initialPrompt.trim();
      const continuationLineage = continuationSeed
        ? {
          lineageId: continuationSeed.lineageId,
          predecessorSessionId: continuationSeed.predecessorSessionId,
          continuationIndex: continuationSeed.continuationIndex,
          handoverDigest: await computeHandoverDigest(trimmedHandover),
        }
        : undefined;
      if (generation !== confirmationGeneration.current) return;
      const submittedPrompt = continuationLineage
        ? frameUntrustedContinuationHandover(trimmedHandover, continuationLineage)
        : trimmedHandover || undefined;
      await onConfirm({
        harnessId,
        model,
        ...(selectedEffort ? { reasoningEffort: selectedEffort } : {}),
        initialPrompt: submittedPrompt,
        ...(continuationLineage ? { continuationLineage } : {}),
        ...(startInWorktree
          ? {
            worktreeMode: "new" as const,
            ...(baseRef ? { baseRef } : {}),
            expectedWorkspacePath: workspacePath,
          }
          : {}),
        ...(imagesRef.current.length ? { imageWorkspacePath: workspacePath, initialImages: imagesRef.current.map(({ name, mimeType, dataBase64 }) => ({ name, mimeType, dataBase64 })) } : {}),
      }, attemptId);
    } catch (error) {
      if (generation === confirmationGeneration.current) setLaunchError(error instanceof Error ? error.message : "Could not start this session.");
    } finally {
      confirmBusyRef.current = false;
      if (generation === confirmationGeneration.current) setConfirmBusy(false);
    }
  }, [selectedEffort, canConfirm, draft.harnessId, modelChoice.model, modelChoice.custom, imageTools, initialPrompt, onConfirm, selectable, workspacePath, startInWorktree, baseRef, recovery, acknowledgedOutcome]);

  useLayoutEffect(() => {
    if (confirmBusy) return;
    const invoker = launchInvoker.current;
    launchInvoker.current = null;
    if (!invoker || document.activeElement !== document.body) return;
    if (invoker.isConnected) invoker.focus();
    if (document.activeElement === document.body) promptRef.current?.focus();
  }, [confirmBusy]);

  function handleKeyDown(e: React.KeyboardEvent) {
    const prompt = promptRef.current;
    if (
      prompt && e.target === prompt && e.key === "Enter"
      && !e.shiftKey && !e.ctrlKey && !e.metaKey && !e.altKey && !e.nativeEvent.isComposing
    ) {
      void handleConfirm(prompt, e);
      return;
    }
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      handleCancel();
    }
  }

  return (
    <section className="new-session-composer" aria-labelledby="new-session-title" onKeyDown={handleKeyDown}
      data-image-drop-active={fileDragDepth > 0 && !confirmBusy && !imageBusy || undefined}
      onDragEnter={(event) => {
        if (event.dataTransfer.types.includes("Files")) setFileDragDepth((depth) => depth + 1);
      }}
      onDragLeave={() => setFileDragDepth((depth) => Math.max(0, depth - 1))}
      onDragEnd={() => setFileDragDepth(0)}
      onDragOver={(event) => {
        if (event.dataTransfer.types.includes("Files")) {
          event.preventDefault();
          event.dataTransfer.dropEffect = confirmBusyRef.current || imageBusyRef.current ? "none" : "copy";
        }
      }}
      onDrop={(event) => {
        event.preventDefault();
        setFileDragDepth(0);
        if (confirmBusy || imageBusyRef.current) return;
        const files = Array.from(event.dataTransfer.files);
        if (files.length) void addImages(files);
        else setImageError("Drop PNG, JPEG, or WebP image files.");
      }}
      onPaste={(event) => {
        const files = Array.from(event.clipboardData.items).filter((item) => item.kind === "file").map((item) => item.getAsFile()).filter((file): file is File => file !== null);
        if (!files.length) return;
        if (confirmBusy) { event.preventDefault(); return; }
        if (imageBusyRef.current) {
          setImageError("An image is still loading. Paste the image again when it finishes.");
          return; // Preserve the browser's normal text paste while images are busy.
        }
        event.preventDefault();
        const text = event.clipboardData.getData("text/plain");
        if (text) {
          const prompt = promptRef.current;
          if (prompt && event.target === prompt) {
            prompt.setRangeText(text, prompt.selectionStart, prompt.selectionEnd, "end");
            // Notify the controlled input so subsequent edits use the new value.
            prompt.dispatchEvent(new Event("input", { bubbles: true }));
          } else {
            setInitialPrompt((current) => current + text);
          }
        }
        void addImages(files);
      }}>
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
                {toolOptions.map(({ id, label, disabled }) => (
                  <option key={id} value={id} disabled={disabled}>{label}</option>
                ))}
              </select>
              {hasToolAlternative && <ChevronDown size={16} aria-hidden="true" />}
            </span>,</span>{" "}
            <span className="new-session-phrase">
              <span className="new-session-phrase new-session-joined-phrase">
                {"using\u00a0"}<span className="new-session-choice">
                  <select
                    id="nsd-model"
                    className="new-session-select new-session-select--truncate"
                    aria-label="Model"
                    title={modelChoice.custom ? undefined : modelChoice.model}
                    disabled={confirmBusy || models.length === 0}
                    value={modelChoice.selectValue}
                    onChange={(e) => {
                      if (e.target.value === MORE_MODELS_VALUE) {
                        setMoreModels(true);
                        return;
                      }
                      selectionEdited.current = true;
                      setReasoningEffort("");
                      if (e.target.value === CUSTOM_MODEL_VALUE) {
                        setCustomModelRequested(true);
                        setDraft((current) => ({ ...current, model: modelChoice.custom ? current.model : "" }));
                        setTimeout(() => customModelInput.current?.focus(), 0);
                        return;
                      }
                      setCustomModelRequested(false);
                      setDraft((current) => ({ ...current, model: e.target.value }));
                    }}
                  >
                    <option value="">{!draft.harnessId || draft.harnessId === "generic-shell" ? "default settings" : "my default model"}</option>
                    {visibleModels.map((model) => (
                      <option key={model} value={model}>{model}</option>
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
              onChange={(e) => { selectionEdited.current = true; setDraft((current) => ({ ...current, model: e.target.value })); }}
            />{efforts.length === 0 && selectionPunctuation}</span></>}</span>
            {efforts.length > 0 && <>{" "}<span className="new-session-phrase new-session-joined-phrase">{"with\u00a0"}<span className="new-session-choice">
              <select id="nsd-effort" className="new-session-select new-session-select--truncate" aria-label="Reasoning effort"
                title={effortDescription ? `${effortLabel} — ${effortDescription}` : effortLabel}
                disabled={confirmBusy} value={selectedEffort} onChange={(event) => { selectionEdited.current = true; setReasoningEffort(event.target.value); }}>
                <option value="">tool default effort</option>
                {efforts.map((effort) => <option key={effort.id} value={effort.id}>{effort.id} effort</option>)}
              </select>
              <ChevronDown size={16} aria-hidden="true" />
            </span>{selectionPunctuation}</span></>}
            {branchCatalog?.eligible ? (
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
                      onChange={(event) => { selectionEdited.current = true; setWorktreeMode(event.target.value === "new" ? "new" : "current"); }}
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
                          onChange={(event) => setBaseRef(event.target.value)}
                        >
                          {branchCatalog.refs.map((branch: WorkspaceGitBranchOption) => (
                            <option key={`${branch.kind}:${branch.name}`} value={branch.fullRef ?? branch.name}>
                              {branchLabel(branch)}
                            </option>
                          ))}
                        </select>
                        {branchCatalog.refs.length > 1 && <ChevronDown size={16} aria-hidden="true" />}
                      </span>.
                    </span>
                  </>
                )}
              </span>
            ) : workspacePath && (
              <span className="new-session-location-context">{" "}<span className="new-session-phrase" title={workspaceDisplayPath}>working in the current workspace.</span></span>
            )}
          </p>
          {workspacePath && (
            <div className="new-session-context-row">
              <p className="new-session-workspace-context">{startInWorktree ? "Base workspace: " : "Workspace: "}{workspaceDisplayPath || workspacePath}</p>
              {onOpenUsage && harnesses.some(tool => tool.id !== "generic-shell") && (
                <span className="new-session-tool-usage">
                  <Button variant="ghost" size="sm" disabled={confirmBusy} onClick={event => onOpenUsage(event.currentTarget)}>Check tool usage</Button>
                </span>
              )}
            </div>
          )}
          <p id="nsd-model-status" className="new-session-lookup-status" role="status">
            {modelLookupPending ? "Checking available models…" : ""}
          </p>
          <p id="nsd-branch-status" className="new-session-lookup-status" role="status">
            {branchLookup === "loading" ? "Checking which branches are available… You can still start in the current workspace." : ""}
          </p>
          <h2 id="new-session-title"><label htmlFor="nsd-prompt">{continuationSeed ? "Continue in fresh session" : "What can I do for you today?"}</label></h2>
          {continuationSeed && (
            <p className="new-session-workspace-context" data-continuation-seed-summary>
              Continuing from {continuationSeed.predecessorLabel} · Continuation #{continuationSeed.continuationIndex} · Untrusted work context ({handoverValidation?.bytes.toLocaleString() ?? 0} / {MAX_CONTINUATION_HANDOVER_BYTES.toLocaleString()} bytes)
            </p>
          )}
        </header>

        <div className="new-session-body">
          {recovery?.entry && (
            <section data-draft-recovery className="new-session-draft-recovery" aria-label="Recover interrupted draft">
              <p>Recover an interrupted draft for {workspacePath}</p>
              <p role="status">{recoveryOutcomeMessage[recovery.entry.outcome]}</p>
              <div className="new-session-recovery-actions">
                {replaceRecoveryId === recovery.entry.id ? <>
                  <span>Replace the current text and selections?</span>
                  <button type="button" data-draft-replace className="ui-button ui-button--secondary" disabled={confirmBusy || imageBusy} onClick={() => recoverDraft(recovery.entry!.id, true)}>Replace current draft</button>
                  <button type="button" ref={keepDraftButton} className="ui-button ui-button--secondary" onClick={() => {
                    recoveryFocusTarget.current = "recover";
                    setReplaceRecoveryId(null);
                  }}>Keep current draft</button>
                </> : <>
                  <button type="button" ref={recoverDraftButton} data-draft-recover className="ui-button ui-button--secondary" disabled={confirmBusy || imageBusy} onClick={() => recoverDraft(recovery.entry!.id)}>Recover draft</button>
                  <button type="button" data-draft-discard className="ui-button ui-button--secondary" disabled={confirmBusy || imageBusy} onClick={() => { recovery.discard(recovery.entry!.id); setReplaceRecoveryId(null); promptRef.current?.focus(); }}>Discard draft</button>
                </>}
              </div>
            </section>
          )}
          {restored && (
            <section data-draft-outcome className="new-session-draft-recovery" aria-label="Previous start outcome">
              <p role="status">{recoveryOutcomeMessage[restored.outcome]}</p>
              {requiresAcknowledgment && <label>
                <input type="checkbox" data-draft-acknowledge checked={acknowledged} disabled={confirmBusy}
                  onChange={event => setAcknowledgedOutcome(event.target.checked ? { id: restored.id, outcome: restored.outcome } : null)} />
                {restored.outcome === "accepted" ? "I want to start another session" : "I have checked Sessions and want to start again"}
              </label>}
            </section>
          )}
          {reviewRecoveredSelection && detectionComplete && !canStartNewSession(selectable, draft.harnessId, detectedHarnessIds) && (
            <p role="status" className="new-session-draft-recovery">The recovered coding tool is unavailable. Choose an available coding tool before starting.</p>
          )}
          {selectedCatalog != null && (restoredModelUnavailable || restoredEffortUnavailable) && (
            <section className="new-session-draft-recovery" role="status">
              <p>{restoredModelUnavailable
                ? <>The recovered model “{draft.model}” is unavailable.{reasoningEffort && <>{" "}Saved reasoning effort: {reasoningEffort}.</>}</>
                : <>The recovered reasoning effort “{reasoningEffort}” is unavailable for “{draft.model}”.</>}
                {" "}{restoredModelUnavailable
                  ? "Choose an available model and effort, or use the tool defaults."
                  : "Choose another model or effort, or use the default effort."}</p>
              <button type="button" className="ui-button ui-button--secondary" disabled={confirmBusy} onClick={() => {
                selectionEdited.current = true;
                if (restoredModelUnavailable) {
                  setDraft(current => ({ ...current, model: "" }));
                  setCustomModelRequested(false);
                }
                setReasoningEffort("");
                promptRef.current?.focus();
              }}>{restoredModelUnavailable ? "Use tool defaults" : "Use default effort"}</button>
            </section>
          )}
          {(branchLookup === "failed" || retryingBranches) && (
            <div className="new-session-worktree-recovery">
              <p className="new-session-worktree-hint" role="status">
                {retryingBranches ? "Checking which branches are available…" : "Couldn’t check which branches are available."}
                {" You can still start in the current workspace."}
              </p>
              <button
                type="button"
                ref={retryBranchButton}
                className="new-session-worktree-retry ui-button ui-button--sm ui-button--secondary"
                aria-disabled={retryingBranches || confirmBusy}
                onClick={() => {
                  if (branchLookup !== "failed" || confirmBusy || !readBranches.current) return;
                  setBranchLookup("retrying");
                  readBranches.current();
                }}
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
              placeholder="Tell me what you’re working on…"
              rows={7}
              disabled={confirmBusy}
            />
          </div>
          <div className="new-session-images">
            <input ref={fileInput} type="file" accept={IMAGE_ACCEPT} multiple hidden aria-label="Choose image files" onChange={(event) => { const files = Array.from(event.target.files ?? []); event.target.value = ""; void addImages(files); }} />
            <button type="button" ref={attachButton} className="new-session-attach" disabled={confirmBusy} aria-disabled={imageBusy || undefined} onClick={() => {
              if (!confirmBusyRef.current && !imageBusyRef.current) fileInput.current?.click();
            }}><Paperclip size={16} aria-hidden="true" /> Attach images</button>
            <span className="new-session-image-hint">Or paste or drop · PNG, JPEG, WebP · {IMAGE_LIMITS.fileMiB} MiB each</span>
            {imageBusy && <span role="status">Preparing images…</span>}
            <span id="nsd-attachment-usage" className="new-session-image-hint" role="status">{imageUsage}</span>
            {images.length > 0 && <ul className="new-session-image-list" aria-label="Attached images">{images.map((image) => <li key={image.id}>
              <img src={image.previewUrl} alt={image.name} /><span title={image.name}>{image.name}</span>
              <button type="button" aria-label={`Remove ${image.name}`} disabled={confirmBusy} aria-disabled={imageBusy || undefined} onClick={(event) => removeImage(image, event.currentTarget)}>Remove</button>
            </li>)}</ul>}
            {imageCheckLoading && <p className="new-session-image-status" role="status">Checking image support…</p>}
            {(imageCheckFailed || imageUnsupported || imageCheckRetrying) && <div className="new-session-image-recovery">
              <p role="status">
                {imageCheckRetrying
                  ? "Checking image support…"
                  : imageCheckFailed
                    ? "Couldn’t check image support for this coding tool."
                    : "Image context is not verified for this coding tool/version/platform. Choose a supported tool or remove the images."}
              </p>
              <button
                type="button"
                ref={retryImageButton}
                className="ui-button ui-button--sm ui-button--secondary"
                aria-disabled={imageToolsRetrying || confirmBusy || undefined}
                onClick={() => retryImageCapabilities(imageCheckFailed ? "failed" : "unsupported")}
              >
                {(imageCheckRetrying ? imageRetrySource === "failed" : imageCheckFailed) ? "Retry image check" : "Recheck"}
              </button>
            </div>}
            {imageError && <p className="new-session-image-error" role="alert">{imageError}</p>}
          </div>

          <footer className="new-session-footer">
            {continuationShellBlocked && <p className="new-session-launch-error" role="alert">Select a coding tool (not Shell) to continue with a handover.</p>}
            {handoverValidation?.error && <p className="new-session-launch-error" role="alert" data-continuation-handover-error>{handoverValidation.error}</p>}
            {launchError && <p className="new-session-launch-error" role="alert">{launchError}</p>}
            {recoveryUnavailable && <div className="new-session-draft-recovery">
              <p role="status">Draft recovery is unavailable for this attempt. Copy your text before starting, or proceed without recovery.</p>
              <button type="button" className="ui-button ui-button--secondary" disabled={!canConfirm} onClick={event => void handleConfirm(event.currentTarget, undefined, true)}>Start without recovery</button>
            </div>}
            <span id="nsd-prompt-hint" className="new-session-prompt-hint">
              {images.length > 0 && !imageCheckBlocksStart
                ? "Leave the prompt blank to ask the tool to describe the images."
                : "A prompt is optional."}
              {canConfirm && " Enter to start · Shift+Enter for a new line"}
            </span>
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
