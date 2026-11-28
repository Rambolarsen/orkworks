export type AllowedPlatform = "darwin" | "win32" | "linux";
export type AllowedArch = "arm64" | "x64" | "ia32";

export interface DesktopBuildMetadata {
  version: string | null;
  packaged: boolean;
  platform: AllowedPlatform | null;
  arch: AllowedArch | null;
  osRelease: string | null;
}

export interface StartupFailureRecord {
  code: string;
  operation: "launch" | "resume";
  occurredAt: string;
}

export interface StartupBugReportDiagnostics {
  desktop: DesktopBuildMetadata;
  codingToolId: string | null;
  codingToolName: string | null;
  codingToolVersion: string | null;
  startupFailure: StartupFailureRecord | null;
}

const SAFE_DESKTOP_VERSION = /^\d{1,4}\.\d{1,4}\.\d{1,4}(?:-[0-9A-Za-z.-]{1,48})?(?:\+[0-9A-Za-z.-]{1,32})?$/;
const SAFE_TOOL_VERSION = /^\d{1,6}\.\d{1,6}\.\d{1,6}$/;
const SAFE_OS_RELEASE = /^[0-9A-Za-z._-]{1,32}$/;
const SAFE_SESSION_ID = /^[A-Za-z0-9_-]{1,256}$/;
const MAX_DESKTOP_VERSION_LENGTH = 64;
const MAX_DIAGNOSTICS_BODY_BYTES = 4096;

const ALLOWED_PLATFORMS = new Set<AllowedPlatform>(["darwin", "win32", "linux"]);
const ALLOWED_ARCHES = new Set<AllowedArch>(["arm64", "x64", "ia32"]);

const BUILTIN_CODING_TOOLS: Record<string, string> = {
  "claude-code": "Claude Code",
  opencode: "OpenCode",
  codex: "Codex",
  antigravity: "Antigravity CLI",
  gemini: "Gemini CLI",
  aider: "Aider",
  copilot: "GitHub Copilot CLI",
  "generic-shell": "Shell",
  custom: "Custom coding tool",
};

const STARTUP_FAILURE_CODES = new Set<string>([
  "codex_help_failed",
  "codex_help_timeout",
  "codex_help_oversized",
  "pty_open_failed",
  "process_spawn_failed",
  "terminal_io_failed",
  "instruction_setup_failed",
  "image_attachment_unavailable",
  "native_startup_failed",
  "startup_internal_failed",
]);

function sanitizeDesktopVersion(value: unknown): string | null {
  if (typeof value !== "string") return null;
  const trimmed = value.trim();
  if (!trimmed || trimmed.length > MAX_DESKTOP_VERSION_LENGTH) return null;
  return SAFE_DESKTOP_VERSION.test(trimmed) ? trimmed : null;
}

function sanitizePlatform(value: unknown): AllowedPlatform | null {
  return typeof value === "string" && ALLOWED_PLATFORMS.has(value as AllowedPlatform)
    ? (value as AllowedPlatform)
    : null;
}

function sanitizeArch(value: unknown): AllowedArch | null {
  return typeof value === "string" && ALLOWED_ARCHES.has(value as AllowedArch)
    ? (value as AllowedArch)
    : null;
}

function sanitizeOsRelease(value: unknown): string | null {
  if (typeof value !== "string") return null;
  const trimmed = value.trim();
  return SAFE_OS_RELEASE.test(trimmed) ? trimmed : null;
}

function sanitizeToolVersion(value: unknown): string | null {
  if (typeof value !== "string") return null;
  const trimmed = value.trim();
  return SAFE_TOOL_VERSION.test(trimmed) ? trimmed : null;
}

function sanitizeStartupFailure(value: unknown): StartupFailureRecord | null {
  if (!value || typeof value !== "object" || Array.isArray(value)) return null;
  let serialized: string;
  try {
    serialized = JSON.stringify(value);
  } catch {
    return null;
  }
  if (new TextEncoder().encode(serialized).byteLength > 256) return null;
  const record = value as Record<string, unknown>;
  if (typeof record.code !== "string" || !STARTUP_FAILURE_CODES.has(record.code)) return null;
  if (record.operation !== "launch" && record.operation !== "resume") return null;
  if (
    typeof record.occurredAt !== "string" ||
    !/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}Z$/.test(record.occurredAt) ||
    !Number.isFinite(Date.parse(record.occurredAt)) ||
    new Date(record.occurredAt).toISOString() !== record.occurredAt
  ) {
    return null;
  }
  return {
    code: record.code,
    operation: record.operation,
    occurredAt: record.occurredAt,
  };
}

export function collectDesktopBuildMetadata(input: {
  version: unknown;
  packaged: boolean;
  platform: unknown;
  arch: unknown;
  osRelease: unknown;
}): DesktopBuildMetadata {
  return {
    version: sanitizeDesktopVersion(input.version),
    packaged: Boolean(input.packaged),
    platform: sanitizePlatform(input.platform),
    arch: sanitizeArch(input.arch),
    osRelease: sanitizeOsRelease(input.osRelease),
  };
}

export function sanitizeSidecarStartupDiagnostics(raw: unknown): Omit<StartupBugReportDiagnostics, "desktop"> {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) {
    return {
      codingToolId: null,
      codingToolName: null,
      codingToolVersion: null,
      startupFailure: null,
    };
  }
  const record = raw as Record<string, unknown>;
  const rawToolId = typeof record.codingToolId === "string" ? record.codingToolId.trim() : "";
  const codingToolId = rawToolId
    ? (Object.hasOwn(BUILTIN_CODING_TOOLS, rawToolId) ? rawToolId : "custom")
    : null;
  const codingToolName = codingToolId ? BUILTIN_CODING_TOOLS[codingToolId] : null;
  return {
    codingToolId,
    codingToolName,
    codingToolVersion: sanitizeToolVersion(record.codingToolVersion),
    startupFailure: sanitizeStartupFailure(record.startupFailure),
  };
}

async function readBoundedText(response: Response, limit: number): Promise<string | null> {
  const reader = response.body?.getReader();
  if (!reader) {
    const text = await response.text();
    return new TextEncoder().encode(text).byteLength <= limit ? text : null;
  }
  const chunks: Uint8Array[] = [];
  let total = 0;
  while (true) {
    const { done, value } = await reader.read();
    if (done) break;
    if (value) {
      total += value.byteLength;
      if (total > limit) {
        await reader.cancel().catch(() => {});
        return null;
      }
      chunks.push(value);
    }
  }
  const merged = new Uint8Array(total);
  let offset = 0;
  for (const chunk of chunks) {
    merged.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return new TextDecoder().decode(merged);
}

export async function readSidecarStartupDiagnostics(
  baseUrl: string,
  sessionId: string,
  token: string,
  fetchImpl: typeof fetch = fetch,
  signal?: AbortSignal,
): Promise<Omit<StartupBugReportDiagnostics, "desktop"> | null> {
  if (!SAFE_SESSION_ID.test(sessionId) || !token) return null;
  const timeoutSignal = AbortSignal.timeout(5_000);
  const requestSignal = signal ? AbortSignal.any([signal, timeoutSignal]) : timeoutSignal;
  const response = await fetchImpl(
    `${baseUrl}/sessions/${encodeURIComponent(sessionId)}/startup-diagnostics`,
    {
      method: "GET",
      headers: { "x-orkworks-open-plan-token": token },
      signal: requestSignal,
    },
  );
  if (!response.ok) return null;
  const text = await readBoundedText(response, MAX_DIAGNOSTICS_BODY_BYTES);
  if (!text) return null;
  try {
    return sanitizeSidecarStartupDiagnostics(JSON.parse(text));
  } catch {
    return null;
  }
}

export async function prepareStartupBugReportDiagnostics(input: {
  desktop: DesktopBuildMetadata;
  sessionId: unknown;
  readSidecar: (sessionId: string) => Promise<Omit<StartupBugReportDiagnostics, "desktop"> | null>;
}): Promise<StartupBugReportDiagnostics> {
  const empty = {
    codingToolId: null,
    codingToolName: null,
    codingToolVersion: null,
    startupFailure: null,
  };
  if (typeof input.sessionId !== "string" || !SAFE_SESSION_ID.test(input.sessionId)) {
    return { desktop: input.desktop, ...empty };
  }
  try {
    const sidecar = await input.readSidecar(input.sessionId);
    return { desktop: input.desktop, ...(sidecar ?? empty) };
  } catch {
    return { desktop: input.desktop, ...empty };
  }
}
