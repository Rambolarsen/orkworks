import {
  STARTUP_FAILURE_FALLBACK,
  STARTUP_FAILURE_MESSAGES,
  validateStartupFailure,
  type StartupFailure,
} from "./startupDiagnostics.ts";

export type BugReportPlatform = "darwin" | "win32" | "linux";
export type BugReportArch = "arm64" | "x64" | "ia32";

export interface BugReportDesktopBuild {
  version: string | null;
  packaged: boolean;
  platform: BugReportPlatform | null;
  arch: BugReportArch | null;
  osRelease: string | null;
}

export interface StartupBugReportDiagnostics {
  desktop: BugReportDesktopBuild;
  codingToolId: string | null;
  codingToolName: string | null;
  codingToolVersion: string | null;
  startupFailure: StartupFailure | null;
}

export interface StartupBugReportInput {
  diagnostics?: unknown;
  session?: unknown;
  fallbackPlatform?: unknown;
}

const UNAVAILABLE = "Unavailable";
const SAFE_DESKTOP_VERSION = /^\d{1,4}\.\d{1,4}\.\d{1,4}(?:-[0-9A-Za-z.-]{1,48})?(?:\+[0-9A-Za-z.-]{1,32})?$/;
const SAFE_TOOL_VERSION = /^\d{1,6}\.\d{1,6}\.\d{1,6}$/;
const SAFE_OS_RELEASE = /^[0-9A-Za-z._-]{1,32}$/;
const MAX_DESKTOP_VERSION_LENGTH = 64;

const PLATFORM_LABELS: Record<BugReportPlatform, string> = {
  darwin: "macOS",
  win32: "Windows",
  linux: "Linux",
};

const ALLOWED_ARCHES = new Set<BugReportArch>(["arm64", "x64", "ia32"]);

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

function isRecord(value: unknown): value is Record<string, unknown> {
  return Boolean(value) && typeof value === "object" && !Array.isArray(value);
}

function allowDesktopVersion(value: unknown): string | null {
  if (typeof value !== "string") return null;
  const trimmed = value.trim();
  if (!trimmed || trimmed.length > MAX_DESKTOP_VERSION_LENGTH) return null;
  return SAFE_DESKTOP_VERSION.test(trimmed) ? trimmed : null;
}

function allowPlatform(value: unknown): BugReportPlatform | null {
  return typeof value === "string" && Object.hasOwn(PLATFORM_LABELS, value)
    ? (value as BugReportPlatform)
    : null;
}

function allowArch(value: unknown): BugReportArch | null {
  return typeof value === "string" && ALLOWED_ARCHES.has(value as BugReportArch)
    ? (value as BugReportArch)
    : null;
}

function allowOsRelease(value: unknown): string | null {
  if (typeof value !== "string") return null;
  const trimmed = value.trim();
  return SAFE_OS_RELEASE.test(trimmed) ? trimmed : null;
}

function allowToolVersion(value: unknown): string | null {
  if (typeof value !== "string") return null;
  const trimmed = value.trim();
  return SAFE_TOOL_VERSION.test(trimmed) ? trimmed : null;
}

function allowCodingToolName(rawId: unknown): string | null {
  if (typeof rawId !== "string") return null;
  const trimmed = rawId.trim();
  if (!trimmed) return null;
  return Object.hasOwn(BUILTIN_CODING_TOOLS, trimmed)
    ? BUILTIN_CODING_TOOLS[trimmed]
    : BUILTIN_CODING_TOOLS.custom;
}

function formatDesktopBuild(desktop: Record<string, unknown> | null): string {
  if (!desktop) return UNAVAILABLE;
  const version = allowDesktopVersion(desktop.version);
  const packaged = typeof desktop.packaged === "boolean" ? desktop.packaged : null;
  if (version) {
    if (packaged === true) return `${version} (packaged)`;
    if (packaged === false) return `${version} (development)`;
    return version;
  }
  if (packaged === true) return `${UNAVAILABLE} (packaged build — missing version metadata)`;
  if (packaged === false) return `${UNAVAILABLE} (development)`;
  return UNAVAILABLE;
}

function formatPlatform(desktop: Record<string, unknown> | null, fallbackPlatform: unknown): string {
  const platform = allowPlatform(desktop?.platform) ?? allowPlatform(fallbackPlatform);
  if (!platform) return UNAVAILABLE;
  const label = PLATFORM_LABELS[platform];
  const arch = allowArch(desktop?.arch);
  const osRelease = allowOsRelease(desktop?.osRelease);
  const details: string[] = [];
  if (arch) details.push(arch);
  if (osRelease) {
    details.push(platform === "darwin" ? `Darwin ${osRelease}` : osRelease);
  }
  return details.length > 0 ? `${label} (${details.join(", ")})` : label;
}

/**
 * Builds an editable startup bug report strictly from allowlisted fields.
 * Never reads or forwards paths, prompts, session labels/IDs, raw CLI output,
 * or credential-like text from diagnostics or session payloads.
 */
export function buildStartupBugReportDraft(input: StartupBugReportInput): string {
  const diagnostics = isRecord(input.diagnostics) ? input.diagnostics : null;
  const desktop = diagnostics && isRecord(diagnostics.desktop) ? diagnostics.desktop : null;
  const session = isRecord(input.session) ? input.session : null;

  const desktopBuild = formatDesktopBuild(desktop);
  const platform = formatPlatform(desktop, input.fallbackPlatform);
  const codingTool = allowCodingToolName(diagnostics?.codingToolId)
    ?? allowCodingToolName(session?.harnessId)
    ?? allowCodingToolName(session?.harness)
    ?? UNAVAILABLE;
  const codingToolVersion = allowToolVersion(diagnostics?.codingToolVersion) ?? UNAVAILABLE;

  const rawFailurePresent = (diagnostics?.startupFailure !== undefined && diagnostics?.startupFailure !== null)
    || (session?.startupFailure !== undefined && session?.startupFailure !== null);
  const failure = validateStartupFailure(diagnostics?.startupFailure)
    ?? validateStartupFailure(session?.startupFailure);

  const category = failure ? failure.code : (rawFailurePresent ? "startup_internal_failed" : UNAVAILABLE);
  const operation = failure ? failure.operation : UNAVAILABLE;
  const occurredAt = failure ? failure.occurredAt : UNAVAILABLE;
  const summary = failure
    ? STARTUP_FAILURE_MESSAGES[failure.code]
    : (rawFailurePresent ? STARTUP_FAILURE_FALLBACK : UNAVAILABLE);

  return [
    "## Environment",
    `- Desktop build: ${desktopBuild}`,
    `- Platform: ${platform}`,
    `- Coding tool: ${codingTool}`,
    `- Coding tool version: ${codingToolVersion}`,
    "",
    "## Startup failure",
    `- Category: ${category}`,
    `- Operation: ${operation}`,
    `- Occurred at: ${occurredAt}`,
    `- Summary: ${summary}`,
    "",
    "## Reproduction steps",
    "1. ",
    "2. ",
    "",
    "## Expected behavior",
    "Describe what you expected to happen.",
    "",
    "## Additional notes",
    "(Optional — avoid pasting secrets, tokens, or private paths.)",
  ].join("\n");
}
