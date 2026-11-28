import test from "node:test";
import assert from "node:assert/strict";
import {
  collectDesktopBuildMetadata,
  prepareStartupBugReportDiagnostics,
  readSidecarStartupDiagnostics,
  sanitizeSidecarStartupDiagnostics,
} from "../electron/startupBugReportContext.ts";
import { buildStartupBugReportDraft } from "../src/startupBugReport.ts";

test("collectDesktopBuildMetadata validates version/platform fields and marks missing packaged version metadata as null", () => {
  assert.deepEqual(
    collectDesktopBuildMetadata({
      version: "0.3.0-nightly.20261128.123456.1",
      packaged: true,
      platform: "darwin",
      arch: "arm64",
      osRelease: "24.6.0",
    }),
    {
      version: "0.3.0-nightly.20261128.123456.1",
      packaged: true,
      platform: "darwin",
      arch: "arm64",
      osRelease: "24.6.0",
    },
  );

  // Packaged build with missing, empty, or unsafe version metadata
  for (const badVersion of [undefined, null, "", "   ", "/Users/alice/orkworks", "Bearer sk-secret"]) {
    assert.deepEqual(
      collectDesktopBuildMetadata({
        version: badVersion,
        packaged: true,
        platform: "darwin",
        arch: "arm64",
        osRelease: "24.6.0",
      }),
      {
        version: null,
        packaged: true,
        platform: "darwin",
        arch: "arm64",
        osRelease: "24.6.0",
      },
    );
  }

  assert.deepEqual(
    collectDesktopBuildMetadata({
      version: "0.3.0",
      packaged: false,
      platform: "custom-os",
      arch: "mips",
      osRelease: "24.6.0 /Users/secret/path",
    }),
    {
      version: "0.3.0",
      packaged: false,
      platform: null,
      arch: null,
      osRelease: null,
    },
  );
});

test("sanitizeSidecarStartupDiagnostics keeps only allowlisted tool/version/failure fields", () => {
  const sanitized = sanitizeSidecarStartupDiagnostics({
    codingToolId: "codex",
    codingToolName: "Injected /Users/alice/secret Bearer sk-12345",
    codingToolVersion: "0.114.2",
    startupFailure: {
      code: "codex_help_timeout",
      operation: "launch",
      occurredAt: "2026-11-28T12:00:00.000Z",
      message: "Authorization: Bearer sk-live-secret",
    },
    cwd: "/Users/alice/private-repo",
    initialPrompt: "Rotate production token sk-live-999",
  });
  assert.deepEqual(sanitized, {
    codingToolId: "codex",
    codingToolName: "Codex",
    codingToolVersion: "0.114.2",
    startupFailure: {
      code: "codex_help_timeout",
      operation: "launch",
      occurredAt: "2026-11-28T12:00:00.000Z",
    },
  });

  // Unparseable / noisy tool version and unknown custom tool ID are rejected/masked
  const custom = sanitizeSidecarStartupDiagnostics({
    codingToolId: "corp-internal-tool",
    codingToolName: "Corp Secret /private/bin",
    codingToolVersion: "0.114.2-secret /Users/alice",
    startupFailure: { code: "unknown_code", operation: "launch", occurredAt: "2026-11-28T12:00:00.000Z" },
  });
  assert.deepEqual(custom, {
    codingToolId: "custom",
    codingToolName: "Custom coding tool",
    codingToolVersion: null,
    startupFailure: null,
  });
});

test("readSidecarStartupDiagnostics bounds body reads and prepareStartupBugReportDiagnostics degrades cleanly on sidecar error", async () => {
  const desktop = collectDesktopBuildMetadata({
    version: "",
    packaged: true,
    platform: "darwin",
    arch: "arm64",
    osRelease: "24.6.0",
  });

  const oversized = await readSidecarStartupDiagnostics(
    "http://127.0.0.1:41234",
    "sess-1",
    "secret-token",
    async () => new Response("x".repeat(5000), { status: 200 }),
  );
  assert.equal(oversized, null);

  let traversalFetched = false;
  const traversal = await readSidecarStartupDiagnostics(
    "http://127.0.0.1:41234",
    "../workspace",
    "secret-token",
    async () => {
      traversalFetched = true;
      return new Response("{}", { status: 200 });
    },
  );
  assert.equal(traversal, null);
  assert.equal(traversalFetched, false);

  let prepareCalledSidecar = false;
  const invalidIdResult = await prepareStartupBugReportDiagnostics({
    desktop,
    sessionId: "../workspace",
    readSidecar: async () => {
      prepareCalledSidecar = true;
      return null;
    },
  });
  assert.equal(prepareCalledSidecar, false);
  assert.equal(invalidIdResult.codingToolId, null);

  const fallback = await prepareStartupBugReportDiagnostics({
    desktop,
    sessionId: "sess-1",
    readSidecar: async () => {
      throw new Error("sidecar unavailable");
    },
  });
  assert.deepEqual(fallback, {
    desktop,
    codingToolId: null,
    codingToolName: null,
    codingToolVersion: null,
    startupFailure: null,
  });
});

test("buildStartupBugReportDraft excludes local paths, prompt text, and credential-like output", () => {
  const localPath = "/Users/alice/private-repos/payments-core/.env";
  const promptText = "Fix production webhook signing using secret key whsec_super_secret_42";
  const credentialOutput = "Authorization: Bearer sk-live-9876543210abcdef";

  const draft = buildStartupBugReportDraft({
    diagnostics: {
      desktop: {
        version: "0.3.0",
        packaged: true,
        platform: "darwin",
        arch: "arm64",
        osRelease: "24.6.0",
      },
      codingToolId: "codex",
      codingToolName: `Injected ${localPath} ${credentialOutput}`,
      codingToolVersion: "0.114.2",
      startupFailure: {
        code: "process_spawn_failed",
        operation: "launch",
        occurredAt: "2026-11-28T12:00:00.000Z",
        message: `${localPath} ${promptText} ${credentialOutput}`,
      },
      rawOutput: `${localPath}\n${promptText}\n${credentialOutput}`,
    },
    session: {
      id: "sess-secret-id",
      label: promptText,
      cwd: localPath,
      harnessId: "codex",
      initialPrompt: promptText,
      terminalOutcome: credentialOutput,
      startupFailure: {
        code: "process_spawn_failed",
        operation: "launch",
        occurredAt: "2026-11-28T12:00:00.000Z",
        stderr: credentialOutput,
      },
    },
    fallbackPlatform: "darwin",
  });

  assert.match(draft, /- Desktop build: 0\.3\.0 \(packaged\)/);
  assert.match(draft, /- Platform: macOS \(arm64, Darwin 24\.6\.0\)/);
  assert.match(draft, /- Coding tool: Codex/);
  assert.match(draft, /- Coding tool version: 0\.114\.2/);
  assert.match(draft, /- Category: process_spawn_failed/);
  assert.match(draft, /- Operation: launch/);
  assert.match(draft, /- Occurred at: 2026-11-28T12:00:00\.000Z/);
  assert.match(draft, /- Summary: Could not start the coding tool\. Check its configured executable and working directory, then retry\./);
  assert.match(draft, /## Reproduction steps/);
  assert.match(draft, /## Expected behavior/);

  for (const forbidden of [
    localPath,
    "/Users/alice",
    "payments-core",
    promptText,
    "whsec_super_secret_42",
    credentialOutput,
    "sk-live-9876543210abcdef",
    "Bearer",
    "sess-secret-id",
    "Injected",
  ]) {
    assert.equal(draft.includes(forbidden), false, `draft leaked forbidden text: ${forbidden}`);
  }
});

test("buildStartupBugReportDraft marks unavailable fields explicitly for a packaged build missing version metadata", () => {
  const draft = buildStartupBugReportDraft({
    diagnostics: {
      desktop: {
        version: null,
        packaged: true,
        platform: "darwin",
        arch: "arm64",
        osRelease: "24.6.0",
      },
      codingToolId: "codex",
      codingToolName: "Codex",
      codingToolVersion: null,
      startupFailure: {
        code: "codex_help_timeout",
        operation: "resume",
        occurredAt: "2026-11-28T12:15:00.000Z",
      },
    },
    session: {
      id: "ended-packaged",
      harnessId: "codex",
      startupFailure: {
        code: "codex_help_timeout",
        operation: "resume",
        occurredAt: "2026-11-28T12:15:00.000Z",
      },
    },
  });

  assert.match(draft, /- Desktop build: Unavailable \(packaged build — missing version metadata\)/);
  assert.match(draft, /- Platform: macOS \(arm64, Darwin 24\.6\.0\)/);
  assert.match(draft, /- Coding tool: Codex/);
  assert.match(draft, /- Coding tool version: Unavailable/);
  assert.match(draft, /- Category: codex_help_timeout/);
  assert.match(draft, /- Operation: resume/);
});

test("buildStartupBugReportDraft handles completely absent diagnostics and malformed startupFailure safely", () => {
  const draft = buildStartupBugReportDraft({
    diagnostics: null,
    session: {
      id: "fallback-only",
      harnessId: "custom-private-name",
      startupFailure: {
        code: "unrecognized_future_code",
        operation: "launch",
        occurredAt: "2026-11-28T12:15:00.000Z",
        message: "secret-leak",
      },
    },
    fallbackPlatform: "linux",
  });

  assert.match(draft, /- Desktop build: Unavailable/);
  assert.match(draft, /- Platform: Linux/);
  assert.match(draft, /- Coding tool: Custom coding tool/);
  assert.match(draft, /- Coding tool version: Unavailable/);
  assert.match(draft, /- Category: startup_internal_failed/);
  assert.match(draft, /- Operation: Unavailable/);
  assert.match(draft, /- Occurred at: Unavailable/);
  assert.match(draft, /- Summary: Session startup failed\. Check sidecar diagnostics before retrying\./);
  assert.equal(draft.includes("custom-private-name"), false);
  assert.equal(draft.includes("secret-leak"), false);
});
