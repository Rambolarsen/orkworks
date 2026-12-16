export interface TaskmasterModelOption { id: string; displayName: string }

export type AnalysisContext = "session_observations" | "workflow_context" | "source_code";
export type TaskmasterProviderState = "ready" | "unsupported_capability" | "approval_required" | "execution_inactive" | "unavailable";
export interface TaskmasterProvider {
  id: string; label: string; state: TaskmasterProviderState;
  models: string[]; supportsReasoningEffort: boolean;
}
export function supportsTaskmasterAnalysis(provider: Pick<TaskmasterProvider, "id" | "state">): boolean {
  return provider.state === "ready" || provider.state === "approval_required" || provider.state === "execution_inactive";
}
export interface TaskmasterSelection {
  provider: string; model: string; reasoningEffort?: string; ollamaBaseUrl?: string;
}
export interface TaskmasterOverride {
  enabled?: boolean; selection?: TaskmasterSelection | null; contextLevel?: AnalysisContext;
  excludedPaths?: string[]; minIntervalMinutes?: number;
}
export interface TaskmasterSettings {
  enabled: boolean; backgroundBrainAnalysis?: boolean; selection: TaskmasterSelection | null; contextLevel: AnalysisContext;
  excludedPaths: string[]; dailyEvaluationLimit: number; minIntervalMinutes: number;
  automaticKnowledgeUpdates: boolean; workspaceOverrides: Record<string, TaskmasterOverride>;
}
export interface TaskmasterSettingsStatus {
  providers: TaskmasterProvider[];
  settings: TaskmasterSettings; effectiveSettings: TaskmasterSettings;
  remainingEvaluations: number; analysisStatus: string; knowledgeVersion: string | null;
  lastEvaluatedAt: string | null; workspacePath: string | null;
  knowledgeUpdate: { version: string | null; lastSuccessfulUpdate: string | null; lastError: string | null };
}
