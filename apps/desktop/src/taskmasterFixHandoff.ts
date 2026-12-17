import { adviceIsSupported, isUnverifiedAdvice } from "./advice.ts";
import type { SessionInfo, WorkflowRecommendation } from "./api.ts";
import type { HarnessConfig } from "./harnessTypes.ts";
import { isSessionAlive } from "./sessionRuntimeState.ts";
import { buildFixPromptDraft, readImprovementIntent } from "./taskmaster.ts";

export interface RecommendationComposerSeed {
  key: string;
  recommendationId: string;
  recommendationTitle: string;
  prompt: string;
  harnessId?: string;
  model?: string;
  unverifiedAdvice: boolean;
}

export function isLiveCodingToolSession(
  session: SessionInfo | null | undefined,
): boolean {
  if (!isSessionAlive(session)) return false;
  const harnessId = session?.harnessId?.trim() || session?.harness?.trim();
  return Boolean(harnessId) && harnessId !== "generic-shell";
}

export function eligibleFixTargetSessions(sessions: readonly SessionInfo[]): SessionInfo[] {
  return sessions.filter((session) => isLiveCodingToolSession(session));
}

export function resolveDefaultFixTargetSessionId(
  candidates: readonly Pick<SessionInfo, "id">[],
  activeSessionId: string | null | undefined,
): string | null {
  if (!activeSessionId) return null;
  return candidates.some((session) => session.id === activeSessionId) ? activeSessionId : null;
}

// Mirrors sidecar `complete_indirect` eligibility in
// `crates/orkworksd/src/taskmaster/store.rs`: ordinary unbound proposed
// `improve_workflow` recommendations only (no assessment, packet, approval
// gate, or bound target session).
export function canDraftRecommendationInNewSession(recommendation: WorkflowRecommendation): boolean {
  if (recommendation.type !== "improve_workflow" || recommendation.status !== "proposed") return false;
  if (recommendation.assessment != null) return false;
  if (recommendation.completionPacket != null) return false;
  if (recommendation.requiresApproval) return false;
  if (recommendation.targetSessionId) return false;
  if (!adviceIsSupported(recommendation)) return false;
  if (readImprovementIntent(recommendation.assessment) === null) return false;
  try {
    buildFixPromptDraft(recommendation);
    return true;
  } catch {
    return false;
  }
}

export function buildRecommendationComposerSeed(
  recommendation: WorkflowRecommendation,
  availableHarnesses: readonly Pick<HarnessConfig, "id" | "retired">[],
  key: string,
): RecommendationComposerSeed {
  const prompt = buildFixPromptDraft(recommendation);
  const rawHarnessId = recommendation.suggestedHarnessId?.trim() || "";
  const harnessAvailable = Boolean(rawHarnessId)
    && rawHarnessId !== "generic-shell"
    && availableHarnesses.some((harness) => harness.id === rawHarnessId && !harness.retired);
  const rawModel = recommendation.suggestedModel?.trim() || "";
  return {
    key,
    recommendationId: recommendation.id,
    recommendationTitle: recommendation.title,
    prompt,
    ...(harnessAvailable ? { harnessId: rawHarnessId, ...(rawModel ? { model: rawModel } : {}) } : {}),
    unverifiedAdvice: isUnverifiedAdvice(recommendation),
  };
}

export function handleAcceptedFixWithAi(
  acceptedRecommendation: Pick<WorkflowRecommendation, "targetSessionId">,
  sessions: readonly Pick<SessionInfo, "id" | "label">[],
  selectSession: (sessionId: string) => void,
  showInfo: (message: string) => void,
): void {
  const targetSessionId = acceptedRecommendation.targetSessionId;
  if (!targetSessionId) return;

  selectSession(targetSessionId);
  const targetSession = sessions.find((session) => session.id === targetSessionId);
  showInfo(`Fix sent to ${targetSession?.label ?? targetSessionId}.`);
}
