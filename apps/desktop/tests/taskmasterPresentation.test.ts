import { test } from "node:test";
import assert from "node:assert/strict";
import { discoveryAvailability, inboxEmptyState, workflowStatusLabel, readinessStatusLabel, improvementStatusLabel } from "../src/taskmasterPresentation.ts";
import type { TaskmasterRunStatus, TaskmasterSettingsStatus } from "../src/taskmasterSettings.ts";
import type { ReadinessStatus } from "../src/readiness.ts";
import type { ImprovementStatus } from "../src/improvement.ts";

const settings = (analysisStatus: string, configured = true) => ({ analysisStatus, effectiveSettings: { selection: configured ? { provider: "codex", model: "gpt" } : null } }) as TaskmasterSettingsStatus;
const idle: TaskmasterRunStatus = { workspacePath: "/a", activeAttempt: null, latestOutcome: null, assessment: { state: "idle", reused: false, report: null } };
const succeeded = { ...idle, latestOutcome: { state: "succeeded", startedAt: "2026-11-01T00:00:00Z", completedAt: "2026-11-01T00:01:00Z", trigger: "manual", provider: "codex", model: "gpt", errorSummary: null, proposalCounts: { created: 0, suppressed: 0 } } } as TaskmasterRunStatus;
const empty = (overrides: Partial<Parameters<typeof inboxEmptyState>[0]> = {}) => inboxEmptyState({ status: idle, settings: settings("ready"), pending: false, partial: false, busy: false, ...overrides });

test("discovery prerequisites distinguish background disabled, no model, verified knowledge, actual availability and unknown", () => {
  assert.match(discoveryAvailability(settings("disabled")).label, /Background discovery disabled/);
  assert.match(discoveryAvailability(settings("disabled", false)).label, /No model configured/);
  assert.equal(discoveryAvailability(settings("unconfigured", false)).settings, true);
  assert.match(discoveryAvailability(settings("knowledge_unavailable")).label, /Verified reference knowledge/);
  assert.equal(discoveryAvailability(settings("approval_required")).settings, true);
  assert.equal(discoveryAvailability(settings("ledger_unavailable")).blocked, true);
  assert.equal(discoveryAvailability(settings("ledger_unavailable")).settings, false);
  assert.equal(discoveryAvailability(settings("ready")).settings, false);
  assert.match(discoveryAvailability(null).label, /unknown/i);
});

test("empty inbox explains pending, partial, active, failed, cached and legitimate no-proposal without inferring causes", () => {
  assert.match(empty({ pending:true }).message, /checking/i);
  assert.match(empty({ partial:true }).message, /partial/i);
  assert.match(empty({ busy:true }).message, /waiting/i);
  assert.equal(empty({ settings:settings("unconfigured",false) }).action, "settings");
  assert.match(empty({ settings:settings("knowledge_unavailable") }).message, /knowledge/i);
  assert.match(empty({ settings:settings("ledger_unavailable") }).message, /ledger unavailable/i);
  assert.equal(empty({ settings:settings("ledger_unavailable") }).action, "refresh");
  assert.match(empty({ status:succeeded }).message, /No proposals were created/);
  const otherWorkspace = {...idle,assessment:{state:"succeeded",reused:false,report:{workspacePath:"/b",outcome:"no_proposal"}}} as TaskmasterRunStatus;
  assert.doesNotMatch(empty({status:otherWorkspace}).message,/saved workflow review/i);
  const sameWorkspace = {...otherWorkspace,assessment:{...otherWorkspace.assessment!,report:{...otherWorkspace.assessment!.report!,workspacePath:"/a"}}};
  assert.match(empty({status:sameWorkspace}).message,/saved workflow review identified no supported proposal/i);
  assert.match(empty({ status:{ ...succeeded, latestOutcome:{...succeeded.latestOutcome!,state:"failed",errorSummary:"Provider error"} } }).message, /failed/i);
  assert.doesNotMatch(empty({ status:null,settings:null }).message, /no analysis has run|no proposals were created|no supported proposal/i);
  const cached = { ...succeeded, latestManualRequest: { id:1, disposition:"cached", reason:"unchanged_inputs", requestedAt:"2026-11-02T00:00:00Z", completedAt:"2026-11-02T00:01:00Z" } } as TaskmasterRunStatus;
  assert.match(empty({status:cached}).message,/cached/i);
});

test("mode labels distinguish unavailable, pending, idle, queued, running, saved no-proposal and failure", () => {
  assert.equal(workflowStatusLabel(null, false), "Unknown");
  assert.equal(workflowStatusLabel(idle.assessment!,true), "Idle");
  assert.equal(workflowStatusLabel({state:"queued",reused:false},true),"Queued");
  assert.equal(workflowStatusLabel({state:"running",reused:false},true),"Running");
  assert.equal(workflowStatusLabel({state:"failed",reused:false},true),"Failed");
  assert.equal(workflowStatusLabel({state:"succeeded",reused:true,report:{outcome:"no_proposal"} as any},true),"Reused report \u00b7 no proposal");
  const ready = {workspacePath:"/a",run:null,snapshots:[],freshness:"none",retentionLimit:100,reasonCode:null} as ReadinessStatus;
  assert.equal(readinessStatusLabel(null,false),"Checking status");
  assert.equal(readinessStatusLabel(null,true),"Unavailable");
  assert.equal(readinessStatusLabel(ready,false),"Idle");
  assert.equal(readinessStatusLabel({...ready,run:{state:"queued"} as any},false),"Queued");
  assert.equal(readinessStatusLabel({...ready,run:{state:"running"} as any},false),"Running");
  assert.equal(readinessStatusLabel({...ready,run:{state:"failed"} as any},false),"Last run failed");
  const qualified = {workspacePath:"/a",available:false,reasonCode:"qualification_disabled",run:null} as ImprovementStatus;
  assert.equal(improvementStatusLabel(qualified,false),"Dedicated mode disabled");
  assert.equal(improvementStatusLabel({...qualified,available:true,run:{state:"pending_recommendation"} as any},false),"Saving recommendation");
  assert.equal(improvementStatusLabel(null,true),"Unavailable");
});
