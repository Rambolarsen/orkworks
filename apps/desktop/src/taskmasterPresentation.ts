import { formatTaskmasterManualRequest, formatTaskmasterProposalCounts, taskmasterAssessmentForWorkspace, type TaskmasterAssessmentStatus, type TaskmasterRunStatus, type TaskmasterSettingsStatus } from "./taskmasterSettings.ts";
import type { ImprovementStatus } from "./improvement.ts";
import type { ReadinessStatus } from "./readiness.ts";

// Presentation only: background-discovery availability is not manual admission.
export function discoveryAvailability(status: TaskmasterSettingsStatus | null): { label: string; settings: boolean; blocked?: boolean } {
  if (!status) return { label: "Discovery prerequisites unknown", settings: false };
  if (status.effectiveSettings?.selection === null || status.analysisStatus === "unconfigured") return { label: "No model configured for Taskmaster", settings: true };
  switch (status.analysisStatus) {
    case "disabled": return { label: "Background discovery disabled; manual assessments are separate", settings: false };
    case "ready": return { label: "Discovery prerequisites ready", settings: false };
    case "knowledge_unavailable": return { label: "Verified reference knowledge required", settings: true };
    case "approval_required": return { label: "Selected provider requires approval", settings: true };
    case "unsupported_capability": return { label: "Selected provider does not support discovery", settings: true };
    case "unsupported_reasoning_effort": return { label: "Selected reasoning effort is unsupported", settings: true };
    case "ledger_unavailable": return { label: "Taskmaster evaluation ledger unavailable", settings: false, blocked: true };
    case "unavailable": return { label: "Selected discovery provider unavailable", settings: true };
    default: return { label: "Discovery prerequisites unknown", settings: false };
  }
}

export function inboxEmptyState({ status, settings, pending, partial, busy, error }: {
  status: TaskmasterRunStatus | null; settings: TaskmasterSettingsStatus | null;
  pending: boolean; partial: boolean; busy: boolean; error?: boolean;
}): { message: string; action?: "settings" | "refresh" } {
  const assessment = status?.workspacePath ? taskmasterAssessmentForWorkspace(status, status.workspacePath) : null;
  if (partial) return { message: "No matching recommendations in this partial result. Some evidence or records may be unavailable.", action: "refresh" };
  if (pending) return { message: "No proposals in the loaded inbox. Checking Taskmaster status…" };
  if (busy || status?.activeAttempt || ["queued", "running"].includes(assessment?.state ?? "")) return { message: "No proposals in the loaded inbox. Waiting for Taskmaster to finish its current request." };
  const availability = discoveryAvailability(settings);
  if (availability.settings) return { message: `No proposals in the loaded inbox. ${availability.label}.`, action: "settings" };
  if (availability.blocked) return { message: `No proposals in the loaded inbox. ${availability.label}. Refresh status before retrying.`, action: "refresh" };
  if (error || !status) return { message: "No proposals in the loaded inbox. Taskmaster status is unavailable or unknown; refresh to check.", action: "refresh" };
  const outcome = status.latestOutcome;
  const manual = status.latestManualRequest;
  if (manual && (!outcome || Date.parse(manual.completedAt) >= Date.parse(outcome.completedAt))) {
    return { message: `No proposals in the loaded inbox. ${formatTaskmasterManualRequest(manual)}` };
  }
  if (outcome?.state === "failed" || outcome?.state === "interrupted") return { message: `No proposals in the loaded inbox. Last discovery ${outcome.state}. Review status before retrying.`, action: "refresh" };
  if (assessment?.state === "succeeded" && assessment.report?.outcome === "no_proposal") return { message: "No proposals in the loaded inbox. The saved workflow review identified no supported proposal; review its report for the recorded reason." };
  if (outcome?.state === "succeeded") return { message: `No proposals in the loaded inbox. Last discovery: ${formatTaskmasterProposalCounts(outcome) || "Completed; proposal counts unknown."}` };
  return { message: `No proposals in the loaded inbox. ${settings?.analysisStatus === "disabled" ? availability.label + "." : "Review Taskmaster status or choose an assessment above."}` };
}

export function workflowStatusLabel(assessment: TaskmasterAssessmentStatus | null, known: boolean): string {
  if (!known || !assessment) return "Unknown";
  if (assessment.state === "succeeded") return assessment.report
    ? `${assessment.reused ? "Reused report" : "Last review complete"} · ${assessment.report.outcome === "no_proposal" ? "no proposal" : "proposal recorded"}`
    : "Report unavailable";
  return assessment.state[0].toUpperCase() + assessment.state.slice(1);
}

export function readinessStatusLabel(status: ReadinessStatus | null, error: boolean): string {
  if (error || status?.reasonCode) return "Unavailable";
  if (!status) return "Checking status";
  const combined = status.suggestionRun;
  if (combined?.state === "queued" || combined?.state === "running") return `Combined assessment ${combined.state}`;
  const run = status.run;
  if (run?.state === "queued") return "Queued";
  if (run?.state === "running") return "Running";
  if (run?.state === "failed" || run?.state === "interrupted") return `Last run ${run.state}`;
  if (combined?.state === "failed" || combined?.state === "interrupted") return `Last combined assessment ${combined.state}`;
  if (combined?.state === "succeeded" && combined.reasonCode === "active_recommendation") return "Waiting for existing recommendation";
  if (combined?.state === "succeeded" && combined.reasonCode === "no_proposal") return "Last combined assessment · no proposal";
  if (run?.state === "succeeded") return "Last assessment complete";
  return status.snapshots.length ? "Saved assessment" : "Idle";
}

export function improvementStatusLabel(status: ImprovementStatus | null, error: boolean): string {
  if (error) return "Unavailable";
  if (!status) return "Checking status";
  const run = status.run;
  if (run?.state === "queued") return "Queued";
  if (run?.state === "running") return "Running";
  if (run?.state === "pending_recommendation") return "Saving recommendation";
  if (!status.available) return status.reasonCode === "qualification_disabled" ? "Dedicated mode disabled" : "Unavailable";
  if (run?.state === "failed" || run?.state === "interrupted") return `Last investigation ${run.state}`;
  if (run?.state === "access_redacted") return "Result unavailable after access change";
  if (run?.state === "succeeded") return run.report ? `Last investigation complete${run.report.preferredOpportunityId ? "" : " · no proposal"}` : "Report unavailable";
  return "Idle";
}
