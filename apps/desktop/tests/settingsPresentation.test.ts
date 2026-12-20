import test from "node:test";
import assert from "node:assert/strict";

import {
  appliedPeonLabel,
  boundRetentionDays,
  optimisticTheme,
  parseRetentionDays,
  peonFeedback,
  providerVerifyIdleLabel,
  verifyElapsedSuffix,
  toolSelectionFeedback,
  updateChannelLabel,
  updateStatusText,
} from "../src/settingsPresentation.ts";
import type { UpdateStatus } from "../src/orkworksWindow";

test("optimisticTheme keeps explicit modes and falls back to the current resolved theme for system", () => {
  assert.equal(optimisticTheme("light", "dark"), "light");
  assert.equal(optimisticTheme("dark", "light"), "dark");
  assert.equal(optimisticTheme("system", "dark"), "dark");
  assert.equal(optimisticTheme("system", "light"), "light");
});

test("peonFeedback prefers applied, then dirty, then saved, then idle", () => {
  assert.equal(peonFeedback({ applyMatches: true, dirty: true, saveStatus: "Saved" }), "Applied; save to persist");
  assert.equal(peonFeedback({ applyMatches: false, dirty: true, saveStatus: "Saved" }), "Unsaved Peon selection — Apply before Save.");
  assert.equal(peonFeedback({ applyMatches: false, dirty: false, saveStatus: "Saved" }), "Saved");
  assert.equal(peonFeedback({ applyMatches: false, dirty: false, saveStatus: null }), "No unsaved Peon selection changes.");
  assert.equal(peonFeedback({ applyMatches: false, dirty: false, saveStatus: "Saving Peon selection…" }), "No unsaved Peon selection changes.");
});

test("toolSelectionFeedback reports an in-flight save before the dirty state", () => {
  assert.equal(toolSelectionFeedback("tool", true), "Saving selection and checking integration…");
  assert.equal(toolSelectionFeedback("modal", true), "Saving coding tool selection…");
  assert.equal(toolSelectionFeedback(undefined, true), "Unsaved coding tool selection — Save to persist.");
  assert.equal(toolSelectionFeedback(undefined, false), "Coding tool selection saved.");
});

test("appliedPeonLabel joins only the parts that are present", () => {
  const base = { provider: "codex", model: null, ollamaBaseUrl: null, appliedAt: null, connectionRevision: 1 };
  assert.equal(appliedPeonLabel(null), "No staged configuration applied.");
  assert.equal(appliedPeonLabel({ ...base, provider: null }), "No staged configuration applied.");
  assert.equal(appliedPeonLabel(base), "codex · Codex default");
  assert.equal(appliedPeonLabel({ ...base, model: "m", reasoningEffort: "high" }), "codex · m · high");
  assert.equal(
    appliedPeonLabel({ ...base, provider: "ollama", model: "m", ollamaBaseUrl: "http://x" }),
    "ollama · m · http://x",
  );
  assert.equal(appliedPeonLabel({ ...base, model: "", reasoningEffort: "" }), "codex · ");
});

test("updateStatusText and updateChannelLabel keep their wording for every state", () => {
  const candidate = { identity: { version: "1", tag: "v1" } } as never;
  const progress = { percent: 1, transferred: 1, total: 2 };
  const cases: Array<[UpdateStatus | null, string]> = [
    [null, "Loading update status..."],
    [{ state: "unavailable", reason: "development", sequence: 1 }, "Updates are unavailable in development builds."],
    [{ state: "unavailable", reason: "unsupported-platform", sequence: 1 }, "Updates are unavailable on this platform."],
    [{ state: "unavailable", reason: "unsupported-version", sequence: 1 }, "Updates are unavailable for this version."],
    [{ state: "never-checked", channel: "latest", currentVersion: "1", sequence: 1 }, "Updates have not been checked yet."],
    [{ state: "checking", channel: "latest", currentVersion: "1", sequence: 1 }, "Checking for updates..."],
    [{ state: "up-to-date", channel: "latest", currentVersion: "1", checkedAt: "t", sequence: 1 }, "OrkWorks is up-to-date."],
    [{ state: "available", currentVersion: "1", candidate, sequence: 1 }, "An update is available."],
    [{ state: "downloading", currentVersion: "1", candidate, progress, sequence: 1 }, "Downloading update..."],
    [{ state: "downloaded", currentVersion: "1", candidate, sequence: 1 }, "Update downloaded. Install the signed release manually."],
    [{ state: "installing", currentVersion: "1", candidate, sequence: 1 }, "Installing update..."],
    [{ state: "error", currentVersion: "1", operation: "download", message: "m", retryable: true, sequence: 1 }, "Update download failed."],
  ];
  for (const [status, expected] of cases) assert.equal(updateStatusText(status), expected);
  assert.equal(updateChannelLabel("latest"), "Stable");
  assert.equal(updateChannelLabel("nightly"), "Nightly");
  assert.equal(updateChannelLabel(null), "Unavailable");
});

test("retention day parsing treats blank/NaN specially and clamps to 0..999", () => {
  assert.equal(parseRetentionDays("12"), 12);
  assert.equal(parseRetentionDays("12abc"), 12);
  assert.equal(parseRetentionDays("abc"), null);
  assert.equal(parseRetentionDays(""), null);
  assert.equal(boundRetentionDays(-5), 0);
  assert.equal(boundRetentionDays(5000), 999);
  assert.equal(boundRetentionDays(7), 7);
  assert.equal(boundRetentionDays(null), 0);
});

test("provider verification labels cover idle states and the elapsed hint", () => {
  assert.equal(providerVerifyIdleLabel({ verified: true, failed: false }), "Provider verified.");
  assert.equal(providerVerifyIdleLabel({ verified: true, failed: true }), "");
  assert.equal(providerVerifyIdleLabel({ verified: false, failed: true }), "Provider not verified.");
  assert.equal(providerVerifyIdleLabel({ verified: false, failed: false }), "Choose a provider to verify it.");
  assert.equal(verifyElapsedSuffix(0), "");
  assert.equal(verifyElapsedSuffix(3), " 3s elapsed");
  assert.equal(verifyElapsedSuffix(15), " 15s elapsed — can take up to a minute");
});
