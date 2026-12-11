import assert from "node:assert/strict";
import test from "node:test";
import { parseHarnessDraft, type HarnessEditorMode } from "../src/harnessTypes.ts";

const complete = {
  id: "tool", name: "Tool", launch: { kind: "command-template", command: "tool", args: [] }, labelResetCommands: [],
};
const modes = ["create", "custom", "override"] as const;

function diagnostics(mode: HarnessEditorMode, fields: Record<string, unknown>) {
  return parseHarnessDraft(JSON.stringify(mode === "override" ? fields : { ...complete, ...fields }), mode).diagnostics;
}

function missing(path: string) {
  return { code: "missing_field", message: `Required field ${path.split(".").at(-1)} is missing.`, path };
}

function schema(path: string, message: string) {
  return { code: "invalid_schema", message, path };
}

test("complete definitions require their fields; sparse overrides may omit them", () => {
  for (const mode of ["create", "custom"] as const) {
    assert.deepEqual(parseHarnessDraft("{}", mode).diagnostics, [
      missing("$.id"), missing("$.name"), missing("$.launch"),
      { code: "invalid_id", message: "Harness ID must be lowercase kebab-case.", path: "$.id" },
      schema("$.name", "Expected a string."), schema("$.launch", "Expected a JSON object."),
      schema("$.labelResetCommands", "Expected an array of strings."),
    ]);
  }
  assert.deepEqual(parseHarnessDraft("{}", "override").diagnostics, []);
});

test("shared options accept null and diagnose malformed values in field order in every mode", () => {
  const fields = ["resume", "models", "peon", "capacity", "voice", "minVersion"];
  for (const mode of modes) {
    assert.deepEqual(diagnostics(mode, { defaultModel: null, ...Object.fromEntries(fields.map(field => [field, null])) }), []);
    assert.deepEqual(diagnostics(mode, {
      defaultModel: false, ...Object.fromEntries(fields.map(field => [field, false])), labelResetCommands: false,
    }), [
      schema("$.defaultModel", "Expected a string or null."),
      ...fields.map(field => schema(`$.${field}`, "Expected a JSON object.")),
      schema("$.labelResetCommands", "Expected an array of strings."),
    ]);
  }
});

test("only launch, Peon and voice accept partial nested override objects", () => {
  const fields = {
    launch: { kind: "command-template" }, resume: { exact: {} }, peon: {},
    capacity: { kind: "terminal-patterns" }, voice: {}, minVersion: {},
  };
  for (const mode of ["create", "custom"] as const) {
    assert.deepEqual(diagnostics(mode, fields), [
      missing("$.launch.command"), missing("$.launch.args"), missing("$.resume.exact.command"), missing("$.resume.exact.args"),
      missing("$.peon.args"), missing("$.peon.supportsModel"), missing("$.peon.timeoutSecs"),
      missing("$.capacity.limitPatterns"), missing("$.voice.nativeVoice"), missing("$.voice.requiresMicrophonePermission"),
      missing("$.voice.orkworksDictation"), missing("$.voice.orkworksVoiceCommands"), missing("$.minVersion.min"),
    ]);
  }
  assert.deepEqual(diagnostics("override", fields), [
    missing("$.resume.exact.command"), missing("$.resume.exact.args"), missing("$.capacity.limitPatterns"), missing("$.minVersion.min"),
  ]);
});

test("complete-only name, retired and Peon diagnostics and reset nullability stay distinct", () => {
  const fields = {
    name: " ", launch: { kind: "platform-shell", login: true },
    peon: { args: [], supportsModel: false, timeoutSecs: 1 }, labelResetCommands: null,
  };
  for (const mode of ["create", "custom"] as const) {
    assert.deepEqual(diagnostics(mode, { ...fields, retired: "no" }), [
      { code: "invalid_name", message: "Harness name is required.", path: "$.name" },
      schema("$.retired", "Expected a boolean."), schema("$.labelResetCommands", "Expected an array of strings."),
      { code: "invalid_peon_command", message: "Peon requires a non-empty command: set peon.commandOverride or use a command-template launch.", path: "$.peon.commandOverride" },
    ]);
  }
  assert.deepEqual(diagnostics("override", fields), []);
  assert.deepEqual(diagnostics("override", { ...fields, retired: "no" }), [
    { code: "unknown_field", message: "Unknown override field retired.", path: "$.retired" },
  ]);
});
