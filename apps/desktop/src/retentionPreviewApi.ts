const MAX_BYTES = 8 * 1024 * 1024;
const idPattern = /^brain-snapshot-[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;
const protection = ["latest", "previous", "baseline", "current_run", "recommendation"] as const;
const unavailable = ["capture_unavailable", "workspace_unavailable", "busy", "deadline", "unsupported_platform", "invalid_history", "running", "invalid_threshold"] as const;
type Protection = typeof protection[number];
type UnavailableReason = typeof unavailable[number];
export type RetentionPreviewRow = { id: string; completedAt: string; estimatedLogicalBytes: number } & (
  { classification: "eligible"; reason: "obsolete" } |
  { classification: "protected"; reason: Protection } |
  { classification: "too_young"; reason: "too_young" }
);
interface Common { days: number; recoverability: "unverified"; diagnostics: "unavailable"; legacyReports: "unavailable" }
export type RetentionPreview = Common & (
  { outcome: "available"; reason: null; counts: { eligible: number; protected: number; tooYoung: number }; rows: RetentionPreviewRow[]; danglingReferences: number } |
  { outcome: "off"; reason: null; counts: null; rows: []; danglingReferences: null } |
  { outcome: "unavailable"; reason: UnavailableReason; counts: null; rows: []; danglingReferences: null }
);
function invalid(): never { throw new Error("Invalid retention preview response"); }
function object(value: unknown): Record<string, unknown> {
  if (!value || typeof value !== "object" || Array.isArray(value)) invalid();
  return value as Record<string, unknown>;
}
function boundedInt(value: unknown, max: number): number {
  if (typeof value !== "number" || !Number.isSafeInteger(value) || value < 0 || value > max) invalid();
  return value;
}
function parseRow(value: unknown): RetentionPreviewRow {
  const row = object(value);
  const { id, completedAt, classification, reason } = row;
  if (typeof id !== "string" || !idPattern.test(id) || typeof completedAt !== "string" || !/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z$/.test(completedAt)) invalid();
  const date = new Date(completedAt);
  if (!Number.isFinite(date.getTime()) || date.toISOString().replace(".000Z", "Z") !== completedAt) invalid();
  const common = { id, completedAt, estimatedLogicalBytes: boundedInt(row.estimatedLogicalBytes, MAX_BYTES) };
  if (classification === "eligible" && reason === "obsolete") return { ...common, classification, reason };
  if (classification === "too_young" && reason === "too_young") return { ...common, classification, reason };
  if (classification === "protected" && protection.includes(reason as Protection)) return { ...common, classification, reason: reason as Protection };
  return invalid();
}
export function parseRetentionPreview(value: unknown, expectedDays: number): RetentionPreview {
  const p = object(value);
  const days = boundedInt(p.days, 999);
  if (days !== expectedDays || p.recoverability !== "unverified" || p.diagnostics !== "unavailable" || p.legacyReports !== "unavailable" || !Array.isArray(p.rows)) invalid();
  const common: Common = { days, recoverability: "unverified", diagnostics: "unavailable", legacyReports: "unavailable" };
  if (p.outcome === "off" || p.outcome === "unavailable") {
    if (p.counts !== null || p.rows.length || p.danglingReferences !== null) invalid();
    const empty = { ...common, counts: null, rows: [] as [], danglingReferences: null };
    if (p.outcome === "off" && days === 0 && p.reason === null) return { ...empty, outcome: "off", reason: null };
    if (p.outcome === "unavailable" && unavailable.includes(p.reason as UnavailableReason)) return { ...empty, outcome: "unavailable", reason: p.reason as UnavailableReason };
    return invalid();
  }
  if (p.outcome !== "available" || days === 0 || p.reason !== null || p.rows.length > 50) invalid();
  const rows = p.rows.map(parseRow);
  const unique = new Set(rows.map(row => row.id));
  const counts = object(p.counts);
  const derived = { eligible: 0, protected: 0, tooYoung: 0 };
  let bytes = 0;
  for (const row of rows) {
    derived[row.classification === "too_young" ? "tooYoung" : row.classification]++;
    bytes += row.estimatedLogicalBytes;
  }
  if (unique.size !== rows.length || bytes > MAX_BYTES || Object.entries(derived).some(([key, count]) => counts[key] !== count)) invalid();
  return { ...common, outcome: "available", reason: null, rows, counts: derived, danglingReferences: boundedInt(p.danglingReferences, 1024) };
}

export async function previewBrainRetention(workspacePath: string, days: number): Promise<RetentionPreview> {
  const invoke = window.orkworks?.previewBrainRetention;
  if (typeof invoke !== "function") throw new Error("Retention preview unavailable");
  return parseRetentionPreview(await invoke(workspacePath, days), days);
}
