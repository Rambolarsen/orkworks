import { parseAdviceResponse } from './advice.ts';
import { ApiError } from './requestError.ts';
import type { AcceptRecommendationOptions, RecommendationListResponse, RecommendationInboxResponse, RecommendationInboxView, WorkflowRecommendation } from './api.ts';

function method<T>(value: T): T {
  if (typeof value !== 'function') throw Error('Advice protocol upgrade required');
  return value;
}
function inWorkspace(item: Record<string, unknown>, workspacePath: string): void {
  if (item.workspaceId !== workspacePath) throw Error('Workspace changed; reload Recommendations');
}

export async function getAdviceRecommendations(baseUrl: string, workspacePath: string): Promise<RecommendationListResponse> {
  const item = parseAdviceResponse(await method(window.orkworks.getAdviceRecommendations)(workspacePath, baseUrl));
  if (!Array.isArray(item.recommendations) || !Array.isArray(item.diagnostics)) throw Error('Invalid advice list');
  item.recommendations.forEach(value => inWorkspace(value, workspacePath));
  return item as unknown as RecommendationListResponse;
}
export const inboxTotalKeys = {
  "to-review": "toReview", "in-progress": "inProgress",
  "needs-attention": "needsAttention", history: "history",
} as const;

export function recommendationInboxView(status: unknown): RecommendationInboxView | null {
  switch (status) {
    case "proposed": return "to-review";
    case "accepted": case "executing": return "in-progress";
    case "failed": return "needs-attention";
    case "completed": case "dismissed": case "superseded": case "expired": return "history";
    default: return null;
  }
}

export async function getAdviceRecommendationInbox(baseUrl: string, workspacePath: string, view: RecommendationInboxView): Promise<RecommendationInboxResponse> {
  // Older desktop/sidecar combinations still support the established actionable list.
  if (typeof window.orkworks.getAdviceRecommendationInbox !== 'function') throw new ApiError('Lifecycle inbox unavailable', 404);
  const item = parseAdviceResponse(await window.orkworks.getAdviceRecommendationInbox(workspacePath, baseUrl, view));
  inWorkspace(item, workspacePath);
  const totals = item.totals as Record<string, unknown> | undefined;
  if (item.view !== view || !totals || !Object.values(inboxTotalKeys).every(key => Number.isSafeInteger(totals[key]) && (totals[key] as number) >= 0)
    || !Array.isArray(item.recommendations) || !Array.isArray(item.diagnostics)) throw Error('Invalid recommendation inbox');
  const count = totals[inboxTotalKeys[view]] as number;
  const history = view === 'history';
  const windowMeta = item.historyWindow as { limit?: unknown; hasOlder?: unknown } | null;
  if (item.recommendations.length !== (history ? Math.min(50, count) : count)
    || (history ? windowMeta?.limit !== 50 || windowMeta.hasOlder !== (count > 50) : windowMeta !== null)) {
    throw Error('Invalid recommendation inbox count');
  }
  const seen = new Set<string>();
  for (const recommendation of item.recommendations) {
    if (!recommendation || typeof recommendation !== 'object' || typeof recommendation.id !== 'string'
      || seen.has(recommendation.id) || recommendationInboxView(recommendation.status) !== view) throw Error('Invalid recommendation inbox record');
    inWorkspace(recommendation, workspacePath);
    seen.add(recommendation.id);
  }
  return item as unknown as RecommendationInboxResponse;
}

export async function getAdviceRecommendation(baseUrl: string, id: string, workspacePath: string): Promise<WorkflowRecommendation> {
  const item = parseAdviceResponse(await method(window.orkworks.getAdviceRecommendation)(workspacePath, baseUrl, id));
  inWorkspace(item, workspacePath);
  if (item.id !== id) throw Error('Invalid recommendation identity');
  return item as unknown as WorkflowRecommendation;
}
export async function acceptAdviceRecommendation(workspacePath: string, id: string, options: AcceptRecommendationOptions): Promise<Record<string, unknown>> {
  return parseAdviceResponse(await method(window.orkworks.acceptAdviceRecommendation)(workspacePath, id, options));
}
export async function dismissAdviceRecommendation(workspacePath: string, id: string, reason?: string): Promise<void> {
  parseAdviceResponse(await method(window.orkworks.dismissAdviceRecommendation)(workspacePath, id, reason));
}
