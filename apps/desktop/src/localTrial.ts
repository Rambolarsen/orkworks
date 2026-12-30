import { packet, project } from "../tests/fixtures/orklorePackets.ts";

// Each explicit step finishes one invented recommendation. Only totals
// survive the step. There is no subscription or live packet input.
const samples = [
  () => [packet("passed", "no_findings")],
  () => [packet("passed", "findings")],
  () => [packet("failed", "findings"), packet("passed", "no_findings", 2)],
  () => [packet("failed")],
  () => [packet("not_run")],
  () => [],
];

export const sampleCount = samples.length;

export function startTrial() {
  return {completed: 0, passed: 0, failed: 0, notRun: 0, missing: 0, reviewed: 0, findings: 0};
}

export type Trial = ReturnType<typeof startTrial>;

export function advanceTrial(current: Trial | null, expected: Trial): Trial | null {
  // A prior click cannot consume another step or cross a stop/restart.
  if (!current || current !== expected || current.completed >= sampleCount) return current;
  const reports = project(samples[current.completed]());
  const latest = reports.at(-1);
  const next = {...current, completed: current.completed + 1};
  switch (latest?.result) {
    case "passed": next.passed++; break;
    case "failed": next.failed++; break;
    case "not_run": next.notRun++; break;
    default: next.missing++;
  }
  if (latest?.usable && reports.some(row => row.review !== null)) {
    next.reviewed++;
    if (reports.some(row => row.review === "findings")) next.findings++;
  }
  return next;
}
