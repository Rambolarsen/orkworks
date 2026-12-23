import { validateInferenceDefinition, type InferenceDefinition } from "./inferenceDefinition.ts";
import type { ResolvedTheme } from "./appSettingsTypes.ts";

/** Mirrors crates/orkworksd/src/harness/definition.rs LaunchCapability. */
export type HarnessLaunch =
  | { kind: "command-template"; command: string; args: string[]; modelPrefix: string | null }
  | { kind: "platform-shell"; login: boolean };

export interface HarnessVoiceCapability {
  nativeVoice: boolean;
  requiresMicrophonePermission: boolean;
  orkworksDictation: boolean;
  orkworksVoiceCommands: boolean;
}

/** Mirrors crates/orkworksd/src/harness/definition.rs HarnessDefinition (v2, resolved-registry shape). */
export interface HarnessConfig {
  id: string;
  name: string;
  retired: boolean;
  launch: HarnessLaunch;
  defaultModel: string | null;
  resume: unknown;
  models: unknown;
  peon: unknown;
  inference?: InferenceDefinition | null;
  capacity: unknown;
  sessionSignals: unknown;
  integration: unknown;
  voice: HarnessVoiceCapability | null;
}

export type HarnessOrigin = "builtin" | "override" | "custom";

export interface HarnessCompatibilityMetadata {
  profile: string | null;
  sessionSignals: unknown;
  integration: unknown;
}

export interface HarnessConfigEntry extends HarnessConfig {
  origin: HarnessOrigin;
  profile: string | null;
  compatibility: HarnessCompatibilityMetadata;
  storedOverride?: unknown;
  documentRevision?: string | null;
}

export interface HarnessListResponse {
  documentRevision: string | null;
  harnesses: HarnessConfigEntry[];
  terminalColorHintVersion?: number;
  terminalColorReplyVersion?: number;
}

export type HarnessEditorMode = "create" | "custom" | "override";

export interface HarnessEditorMetadata {
  entry?: HarnessConfigEntry;
  documentRevision: string | null;
  duplicateSourceId?: string;
}

export interface HarnessValidationDiagnostic {
  code: string;
  message: string;
  path?: string;
  line?: number;
  column?: number;
}

export interface HarnessDraftParseResult {
  value: Record<string, unknown> | null;
  diagnostics: HarnessValidationDiagnostic[];
}

const MAX_HARNESS_DEFINITION_BYTES = 256 * 1024;
const DERIVED_HARNESS_FIELDS = new Set([
  "integration",
  "sessionSignals",
  "compatibilityProfile",
  "compatibilityProfiles",
  "profile",
  "compatibility",
  "origin",
  "storedOverride",
  "documentRevision",
]);
const COMPLETE_FIELDS = new Set([
  "id",
  "name",
  "retired",
  "launch",
  "defaultModel",
  "resume",
  "models",
  "peon",
  "inference",
  "capacity",
  "voice",
  "minVersion",
  "labelResetCommands",
]);
const PATCH_FIELDS = new Set([
  "name",
  "launch",
  "defaultModel",
  "resume",
  "models",
  "peon",
  "inference",
  "capacity",
  "voice",
  "minVersion",
  "labelResetCommands",
]);
const PLACEHOLDERS = new Set(["{model}", "{effort}", "{cwd}", "{repoRoot}", "{harnessSessionId}"]);

function isRecord(value: unknown): value is Record<string, unknown> {
  return !!value && typeof value === "object" && !Array.isArray(value);
}

function jsonParseErrorDiagnostic(text: string, error: unknown): HarnessValidationDiagnostic {
  const message = error instanceof Error ? error.message : "Invalid JSON.";
  const lineColumn = /line\s+(\d+)\s+column\s+(\d+)/i.exec(message);
  if (lineColumn) {
    return {
      code: "invalid_json",
      message,
      line: Number(lineColumn[1]),
      column: Number(lineColumn[2]),
    };
  }
  const position = /position\s+(\d+)/i.exec(message)?.[1];
  const offset = position === undefined ? text.length : Number(position);
  const location = lineAndColumn(text, Number.isFinite(offset) ? offset : text.length);
  return {
    code: "invalid_json",
    message,
    line: location.line,
    column: location.column,
  };
}

function validateTopLevelFields(
  object: Record<string, unknown>,
  mode: HarnessEditorMode,
  diagnostics: HarnessValidationDiagnostic[],
) {
  const isOverride = mode === "override";
  const allowedFields = isOverride ? PATCH_FIELDS : COMPLETE_FIELDS;
  const fieldKind = isOverride ? "override" : "custom definition";
  for (const field of Object.keys(object)) {
    if (DERIVED_HARNESS_FIELDS.has(field)) {
      diagnostics.push({
        code: "custom_authority_binding",
        message: `${field} is derived by OrkWorks and cannot be edited here.`,
        path: `$.${field}`,
      });
    } else if (!allowedFields.has(field)) {
      diagnostics.push({
        code: "unknown_field",
        message: `Unknown ${fieldKind} field ${field}.`,
        path: `$.${field}`,
      });
    }
  }
}

export function parseHarnessDraft(text: string, mode: HarnessEditorMode): HarnessDraftParseResult {
  if (new TextEncoder().encode(text).byteLength > MAX_HARNESS_DEFINITION_BYTES) {
    return {
      value: null,
      diagnostics: [{
        code: "document_too_large",
        message: "Harness definition exceeds the 256 KiB limit.",
        path: "$",
      }],
    };
  }
  let value: unknown;
  try {
    value = JSON.parse(text);
  } catch (error) {
    return {
      value: null,
      diagnostics: [jsonParseErrorDiagnostic(text, error)],
    };
  }
  if (!isRecord(value)) {
    return {
      value: null,
      diagnostics: [{ code: "invalid_schema", message: "Configuration must be a JSON object.", path: "$" }],
    };
  }

  const object = value;
  const diagnostics: HarnessValidationDiagnostic[] = [];
  const duplicate = findDuplicateJsonKey(text);
  if (duplicate) {
    const location = lineAndColumn(text, duplicate.offset);
    diagnostics.push({
      code: "duplicate_key",
      message: `Duplicate object key ${duplicate.key}.`,
      path: "$",
      line: location.line,
      column: location.column,
    });
  }
  validateTopLevelFields(object, mode, diagnostics);

  if (mode === "override") validatePatch(object, diagnostics);
  else validateCompleteDefinition(object, diagnostics);
  diagnostics.push(...validateInferenceDefinition(object.inference));

  return { value: object, diagnostics };
}

function validateCompleteDefinition(
  object: Record<string, unknown>,
  diagnostics: HarnessValidationDiagnostic[],
) {
  requireField(object, "id", diagnostics);
  requireField(object, "name", diagnostics);
  requireField(object, "launch", diagnostics);
  validateId(object.id, "$.id", diagnostics);
  validateString(object.name, "$.name", diagnostics, "invalid_schema");
  if (typeof object.name === "string" && !object.name.trim()) {
    diagnostics.push({ code: "invalid_name", message: "Harness name is required.", path: "$.name" });
  }
  validateBooleanIfPresent(object.retired, "$.retired", diagnostics);
  validateSharedDefinitionFields(object, true, diagnostics);

  if (isRecord(object.peon)) {
    const commandOverride = object.peon.commandOverride;
    const launchIsPlatformShell = isRecord(object.launch) && object.launch.kind === "platform-shell";
    if ((typeof commandOverride === "string" && !commandOverride.trim())
      || (commandOverride === undefined && launchIsPlatformShell)) {
      diagnostics.push({
        code: "invalid_peon_command",
        message: "Peon requires a non-empty command: set peon.commandOverride or use a command-template launch.",
        path: "$.peon.commandOverride",
      });
    }
  }
}

function validatePatch(
  object: Record<string, unknown>,
  diagnostics: HarnessValidationDiagnostic[],
) {
  if ("name" in object) validateString(object.name, "$.name", diagnostics, "invalid_schema");
  validateSharedDefinitionFields(object, false, diagnostics);
}

function validateSharedDefinitionFields(
  object: Record<string, unknown>,
  complete: boolean,
  diagnostics: HarnessValidationDiagnostic[],
) {
  if (complete || "launch" in object) validateLaunch(object.launch, "$.launch", complete, diagnostics);
  validateNullableStringIfPresent(object.defaultModel, "$.defaultModel", diagnostics);
  validateResume(object.resume, "$.resume", true, diagnostics);
  validateModels(object.models, "$.models", diagnostics);
  validatePeon(object.peon, "$.peon", complete, diagnostics);
  validateCapacity(object.capacity, "$.capacity", true, diagnostics);
  validateVoice(object.voice, "$.voice", complete, diagnostics);
  validateMinVersion(object.minVersion, "$.minVersion", true, diagnostics);
  if (complete || ("labelResetCommands" in object && object.labelResetCommands !== null)) {
    validateStringArrayIfPresent(object.labelResetCommands, "$.labelResetCommands", diagnostics);
  }
}

function validateLaunch(
  value: unknown,
  path: string,
  complete: boolean,
  diagnostics: HarnessValidationDiagnostic[],
) {
  const object = expectObject(value, path, diagnostics);
  if (!object) return;
  rejectUnknown(object, path, new Set(["kind", "command", "args", "modelPrefix", "login"]), diagnostics);
  const kind = object.kind;
  if (kind === "platform-shell") {
    validatePlatformShellLaunch(object, path, complete, diagnostics);
    return;
  }
  const sparse = !complete && kind === undefined;
  if (kind !== "command-template" && !sparse) {
    diagnostics.push({
      code: "invalid_schema",
      message: typeof kind === "string" ? "Launch kind must be command-template or platform-shell." : "Expected a string.",
      path: `${path}.kind`,
    });
    return;
  }
  if (complete) {
    requireNestedField(object, "command", path, diagnostics);
    requireNestedField(object, "args", path, diagnostics);
  }
  validateCommandFields(object, path, diagnostics, {
    code: "invalid_command", message: "Launch command is required.",
  });
  validateNullableStringIfPresent(object.modelPrefix, `${path}.modelPrefix`, diagnostics);
  if (!("login" in object)) return;
  if (sparse) validateBoolean(object.login, `${path}.login`, diagnostics);
  else diagnostics.push({ code: "invalid_capability_combination", message: "Field login is not valid for command-template launch.", path: `${path}.login` });
}

function validatePlatformShellLaunch(object: Record<string, unknown>, path: string, complete: boolean, diagnostics: HarnessValidationDiagnostic[]) {
  if (complete) requireNestedField(object, "login", path, diagnostics);
  if ("login" in object) validateBoolean(object.login, `${path}.login`, diagnostics);
  for (const field of ["command", "args", "modelPrefix"]) {
    if (field in object) diagnostics.push({ code: "invalid_capability_combination", message: `Field ${field} is not valid for platform-shell launch.`, path: `${path}.${field}` });
  }
}

function validateResume(
  value: unknown,
  path: string,
  complete: boolean,
  diagnostics: HarnessValidationDiagnostic[],
) {
  if (value === undefined || value === null) return;
  const object = expectObject(value, path, diagnostics);
  if (!object) return;
  rejectUnknown(object, path, new Set(["exact", "latestCwd", "latestRepo"]), diagnostics);
  for (const field of ["exact", "latestCwd", "latestRepo"]) {
    if (field in object && object[field] !== null) validateCommandTemplate(object[field], `${path}.${field}`, complete, diagnostics);
  }
}

function validateCommandFields(
  object: Record<string, unknown>,
  path: string,
  diagnostics: HarnessValidationDiagnostic[],
  emptyCommand: { code: string; message: string },
) {
  if ("command" in object) {
    validateString(object.command, `${path}.command`, diagnostics, "invalid_schema");
    if (typeof object.command === "string") {
      if (!object.command.trim()) diagnostics.push({ ...emptyCommand, path: `${path}.command` });
      validateTemplate(object.command, `${path}.command`, diagnostics);
    }
  }
  if ("args" in object) validateStringArrayIfPresent(object.args, `${path}.args`, diagnostics);
}

function validateCommandTemplate(value: unknown, path: string, complete: boolean, diagnostics: HarnessValidationDiagnostic[]) {
  const object = expectObject(value, path, diagnostics);
  if (!object) return;
  rejectUnknown(object, path, new Set(["command", "args"]), diagnostics);
  if (complete) {
    requireNestedField(object, "command", path, diagnostics);
    requireNestedField(object, "args", path, diagnostics);
  }
  validateCommandFields(object, path, diagnostics, {
    code: "invalid_resume_command", message: "Resume command is required.",
  });
}

function validateModels(value: unknown, path: string, diagnostics: HarnessValidationDiagnostic[]) {
  if (value === undefined || value === null) return;
  const object = expectObject(value, path, diagnostics);
  if (!object) return;
  rejectUnknown(object, path, new Set(["kind", "models", "command", "args"]), diagnostics);
  if (typeof object.kind !== "string") {
    diagnostics.push({ code: "invalid_schema", message: "Expected a string.", path: `${path}.kind` });
    return;
  }
  if (!["static", "command", "codex-app-server", "http"].includes(object.kind)) {
    diagnostics.push({ code: "invalid_schema", message: "Model kind must be static, command, codex-app-server, or http.", path: `${path}.kind` });
    return;
  }
  let forbiddenFields: readonly string[];
  if (object.kind === "static") {
    requireNestedField(object, "models", path, diagnostics);
    if ("models" in object) validateStringArrayIfPresent(object.models, `${path}.models`, diagnostics);
    forbiddenFields = ["command", "args"];
  } else if (object.kind === "command") {
    requireNestedField(object, "command", path, diagnostics);
    requireNestedField(object, "args", path, diagnostics);
    validateCommandFields(object, path, diagnostics, {
      code: "invalid_model_command", message: "Model command is required.",
    });
    forbiddenFields = ["models"];
  } else {
    forbiddenFields = ["models", "command", "args"];
  }
  for (const field of forbiddenFields) {
    if (field in object) diagnostics.push({ code: "invalid_capability_combination", message: `Field ${field} is not valid for ${object.kind} models.`, path: `${path}.${field}` });
  }
}

function validatePeon(value: unknown, path: string, complete: boolean, diagnostics: HarnessValidationDiagnostic[]) {
  if (value === undefined || value === null) return;
  const object = expectObject(value, path, diagnostics);
  if (!object) return;
  rejectUnknown(object, path, new Set(["commandOverride", "args", "modelArgTemplate", "supportsModel", "timeoutSecs", "promptTransport", "reasoningEffortArgs"]), diagnostics);
  for (const field of ["commandOverride", "modelArgTemplate"]) {
    if (field in object) validateNullableStringIfPresent(object[field], `${path}.${field}`, diagnostics);
  }
  if (complete) {
    requireNestedField(object, "args", path, diagnostics);
    requireNestedField(object, "supportsModel", path, diagnostics);
    requireNestedField(object, "timeoutSecs", path, diagnostics);
  }
  if ("args" in object) validateStringArrayIfPresent(object.args, `${path}.args`, diagnostics);
  if ("reasoningEffortArgs" in object) validateStringArrayIfPresent(object.reasoningEffortArgs, `${path}.reasoningEffortArgs`, diagnostics);
  if ("supportsModel" in object) validateBoolean(object.supportsModel, `${path}.supportsModel`, diagnostics);
  if ("timeoutSecs" in object) validateNonNegativeInteger(object.timeoutSecs, `${path}.timeoutSecs`, diagnostics);
  if ("promptTransport" in object && object.promptTransport !== "stdin" && object.promptTransport !== "argument") {
    diagnostics.push({ code: "invalid_schema", message: "promptTransport must be stdin or argument.", path: `${path}.promptTransport` });
  }
  if (typeof object.modelArgTemplate === "string") validateTemplate(object.modelArgTemplate, `${path}.modelArgTemplate`, diagnostics);
  if (Array.isArray(object.reasoningEffortArgs)) {
    object.reasoningEffortArgs.forEach((arg, index) => {
      if (typeof arg === "string") validateTemplate(arg, `${path}.reasoningEffortArgs[${index}]`, diagnostics);
    });
  }
}

function validateCapacity(value: unknown, path: string, complete: boolean, diagnostics: HarnessValidationDiagnostic[]) {
  if (value === undefined || value === null) return;
  const object = expectObject(value, path, diagnostics);
  if (!object) return;
  rejectUnknown(object, path, new Set(["kind", "limitPatterns"]), diagnostics);
  if (typeof object.kind !== "string") {
    diagnostics.push({ code: "invalid_schema", message: "Expected a string.", path: `${path}.kind` });
  } else if (object.kind !== "terminal-patterns") {
    diagnostics.push({ code: "invalid_schema", message: "Capacity kind must be terminal-patterns.", path: `${path}.kind` });
  }
  if (complete || "limitPatterns" in object) {
    if (complete) requireNestedField(object, "limitPatterns", path, diagnostics);
    if ("limitPatterns" in object) validateStringArrayIfPresent(object.limitPatterns, `${path}.limitPatterns`, diagnostics);
  }
}

function validateVoice(value: unknown, path: string, complete: boolean, diagnostics: HarnessValidationDiagnostic[]) {
  if (value === undefined || value === null) return;
  const object = expectObject(value, path, diagnostics);
  if (!object) return;
  const fields = ["nativeVoice", "requiresMicrophonePermission", "orkworksDictation", "orkworksVoiceCommands"];
  rejectUnknown(object, path, new Set(fields), diagnostics);
  for (const field of fields) {
    if (complete && !(field in object)) requireNestedField(object, field, path, diagnostics);
    if (field in object) validateBoolean(object[field], `${path}.${field}`, diagnostics);
  }
}

function validateMinVersion(value: unknown, path: string, complete: boolean, diagnostics: HarnessValidationDiagnostic[]) {
  if (value === undefined || value === null) return;
  const object = expectObject(value, path, diagnostics);
  if (!object) return;
  rejectUnknown(object, path, new Set(["min"]), diagnostics);
  if (complete || "min" in object) {
    if (complete) requireNestedField(object, "min", path, diagnostics);
    if ("min" in object) {
      const min = object.min;
      if (!Array.isArray(min) || min.length !== 3 || !min.every((part) => Number.isInteger(part) && (part as number) >= 0)) {
        diagnostics.push({ code: "invalid_schema", message: "min must be an array of three non-negative integers.", path: `${path}.min` });
      }
    }
  }
}

function validateTemplate(value: string, path: string, diagnostics: HarnessValidationDiagnostic[]) {
  let cursor = 0;
  while (cursor < value.length) {
    const open = value.indexOf("{", cursor);
    const close = value.indexOf("}", cursor);
    if (close !== -1 && (open === -1 || close < open)) {
      diagnostics.push({ code: "invalid_placeholder", message: "Command templates use only {model}, {effort}, {cwd}, {repoRoot}, or {harnessSessionId}.", path });
      return;
    }
    if (open === -1) return;
    const end = value.indexOf("}", open + 1);
    if (end === -1 || !PLACEHOLDERS.has(value.slice(open, end + 1))) {
      diagnostics.push({ code: "invalid_placeholder", message: "Command templates use only {model}, {effort}, {cwd}, {repoRoot}, or {harnessSessionId}.", path });
      return;
    }
    cursor = end + 1;
  }
}

function validateId(value: unknown, path: string, diagnostics: HarnessValidationDiagnostic[]) {
  if (typeof value !== "string" || !/^[a-z0-9]+(?:-[a-z0-9]+)*$/.test(value)) {
    diagnostics.push({ code: "invalid_id", message: "Harness ID must be lowercase kebab-case.", path });
  }
}

function validateString(value: unknown, path: string, diagnostics: HarnessValidationDiagnostic[], code: string) {
  if (typeof value !== "string") diagnostics.push({ code, message: "Expected a string.", path });
}

function validateBoolean(value: unknown, path: string, diagnostics: HarnessValidationDiagnostic[]) {
  if (typeof value !== "boolean") diagnostics.push({ code: "invalid_schema", message: "Expected a boolean.", path });
}

function validateBooleanIfPresent(value: unknown, path: string, diagnostics: HarnessValidationDiagnostic[]) {
  if (value !== undefined) validateBoolean(value, path, diagnostics);
}

function validateNullableStringIfPresent(value: unknown, path: string, diagnostics: HarnessValidationDiagnostic[]) {
  if (value !== undefined && value !== null && typeof value !== "string") diagnostics.push({ code: "invalid_schema", message: "Expected a string or null.", path });
}

function validateStringArrayIfPresent(value: unknown, path: string, diagnostics: HarnessValidationDiagnostic[]) {
  if (!Array.isArray(value) || !value.every((item) => typeof item === "string")) diagnostics.push({ code: "invalid_schema", message: "Expected an array of strings.", path });
}

function validateNonNegativeInteger(value: unknown, path: string, diagnostics: HarnessValidationDiagnostic[]) {
  if (!Number.isInteger(value) || (value as number) < 0) diagnostics.push({ code: "invalid_schema", message: "Expected a non-negative integer.", path });
}

function expectObject(value: unknown, path: string, diagnostics: HarnessValidationDiagnostic[]): Record<string, unknown> | null {
  if (!value || typeof value !== "object" || Array.isArray(value)) {
    diagnostics.push({ code: "invalid_schema", message: "Expected a JSON object.", path });
    return null;
  }
  return value as Record<string, unknown>;
}

function requireField(object: Record<string, unknown>, field: string, diagnostics: HarnessValidationDiagnostic[]) {
  if (!(field in object)) diagnostics.push({ code: "missing_field", message: `Required field ${field} is missing.`, path: `$.${field}` });
}

function requireNestedField(object: Record<string, unknown>, field: string, path: string, diagnostics: HarnessValidationDiagnostic[]) {
  if (!(field in object)) diagnostics.push({ code: "missing_field", message: `Required field ${field} is missing.`, path: `${path}.${field}` });
}

function rejectUnknown(object: Record<string, unknown>, path: string, allowed: Set<string>, diagnostics: HarnessValidationDiagnostic[]) {
  for (const field of Object.keys(object)) {
    if (!allowed.has(field)) diagnostics.push({ code: "unknown_field", message: `Unknown custom definition field ${field}.`, path: `${path}.${field}` });
  }
}

function lineAndColumn(text: string, offset: number): { line: number; column: number } {
  const before = text.slice(0, offset);
  return { line: before.split("\n").length, column: before.length - before.lastIndexOf("\n") };
}

interface JsonDuplicateScanState {
  readonly text: string;
  cursor: number;
}

function skipJsonWhitespace(state: JsonDuplicateScanState) {
  while (/\s/.test(state.text[state.cursor] ?? "")) state.cursor += 1;
}

function scanJsonStringEnd(state: JsonDuplicateScanState): number {
  state.cursor += 1;
  while (state.cursor < state.text.length) {
    const ch = state.text[state.cursor];
    if (ch === '"') return ++state.cursor;
    state.cursor += ch === "\\" ? 2 : 1;
  }
  return state.cursor;
}

function skipJsonComma(state: JsonDuplicateScanState) {
  skipJsonWhitespace(state);
  if (state.text[state.cursor] === ",") state.cursor += 1;
  skipJsonWhitespace(state);
}

function scanJsonObjectForDuplicateKey(state: JsonDuplicateScanState): { key: string; offset: number } | null {
  const keys = new Set<string>();
  state.cursor += 1;
  skipJsonWhitespace(state);
  while (state.cursor < state.text.length && state.text[state.cursor] !== "}") {
    const offset = state.cursor;
    const end = scanJsonStringEnd(state);
    const key: string = JSON.parse(state.text.slice(offset, end));
    if (keys.has(key)) return { key, offset };
    keys.add(key);
    skipJsonWhitespace(state);
    state.cursor += 1;
    const nested = scanJsonValueForDuplicateKey(state);
    if (nested) return nested;
    skipJsonComma(state);
  }
  state.cursor += 1;
  return null;
}

function scanJsonArrayForDuplicateKey(state: JsonDuplicateScanState): { key: string; offset: number } | null {
  state.cursor += 1;
  skipJsonWhitespace(state);
  while (state.cursor < state.text.length && state.text[state.cursor] !== "]") {
    const nested = scanJsonValueForDuplicateKey(state);
    if (nested) return nested;
    skipJsonComma(state);
  }
  state.cursor += 1;
  return null;
}

function scanJsonValueForDuplicateKey(state: JsonDuplicateScanState): { key: string; offset: number } | null {
  skipJsonWhitespace(state);
  const ch = state.text[state.cursor];
  if (ch === "{") return scanJsonObjectForDuplicateKey(state);
  if (ch === "[") return scanJsonArrayForDuplicateKey(state);
  if (ch === '"') {
    scanJsonStringEnd(state);
    return null;
  }
  while (state.cursor < state.text.length && !/[\s,\]}]/.test(state.text[state.cursor] ?? "")) state.cursor += 1;
  return null;
}

// JSON.parse has already validated the document. This walk finds duplicate keys
// that parsing loses, retaining the second key's source location.
function findDuplicateJsonKey(text: string): { key: string; offset: number } | null {
  return scanJsonValueForDuplicateKey({ text, cursor: 0 });
}

export interface TerminalColorLaunchOptions {
  terminalColorMode: ResolvedTheme;
  terminalColorReplyVersion?: 1;
}

export interface ContinuationLineage {
  lineageId: string;
  predecessorSessionId: string;
  continuationIndex: number;
  handoverDigest: string;
}

export interface CreateSessionOptions extends Partial<TerminalColorLaunchOptions> {
  transfer?: { root: string; branch: string; workspace: string; closedToken: string; backgroundJobsStopped: true };
  reasoningEffort?: string;
  initialImages?: Array<{name: string; mimeType: string; dataBase64: string}>;
  imageWorkspacePath?: string;
  expectedWorkspacePath?: string;
  worktreeMode?: "current" | "new";
  baseRef?: string;
  harnessId?: string;
  model?: string;
  initialPrompt?: string;
  continuationLineage?: ContinuationLineage;
}

export type IntegrationRegistration = "unsupported" | "absent" | "installed" | "drifted" | "error";
export type IntegrationOwnership = "none" | "ork_works" | "ambiguous";
export type IntegrationActivation = "active" | "needs_trust" | "disabled" | "unknown" | "not_applicable";
export type IntegrationCoverage = "full" | "limited" | "none";

export interface IntegrationDiagnostic {
  code: string;
  message: string;
  action?: string;
}

export interface IntegrationConfirmation {
  toolName: string;
  workspaceLabel: string;
  coverageSummary: string;
  relativePaths: string[];
  executableCodeWarning: boolean;
}

export interface IntegrationStatus {
  harnessId: string;
  enabled: boolean;
  toolDetected: boolean;
  registration: IntegrationRegistration;
  ownership: IntegrationOwnership;
  activation: IntegrationActivation;
  coverage: IntegrationCoverage;
  diagnostics: IntegrationDiagnostic[];
  confirmation: IntegrationConfirmation | null;
  /** Number of active harness rows currently consuming this shared adapter. */
  activeConsumerCount?: number;
}

export type IntegrationStatusResult =
  | { ok: true; status: IntegrationStatus }
  | { ok: false; error: string };
