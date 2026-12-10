import test from "node:test";
import assert from "node:assert/strict";
import { parseRetentionPreview } from "../src/retentionPreviewApi.ts";

const shared = { days: 30, recoverability: "unverified", diagnostics: "unavailable", legacyReports: "unavailable" };
const row = { id: "brain-snapshot-12345678-1234-4234-8234-123456789abc", completedAt: "2026-10-01T00:00:00Z", classification: "eligible", reason: "obsolete", estimatedLogicalBytes: 100 };
const available = { ...shared, outcome: "available", reason: null, counts: { eligible: 1, protected: 0, tooYoung: 0 }, rows: [row], danglingReferences: 0 };

test("retention preview projects only typed bounded results and fixed reasons", () => {
  assert.deepEqual(parseRetentionPreview(available, 30), available);
  for (const malformed of [
    { ...available, days: 90 }, { ...available, counts: { eligible: 0, protected: 0, tooYoung: 0 } },
    { ...available, rows: [{ ...row, id: "private path" }] },
    { ...available, rows: [{ ...row, reason: "untrusted prose" }] },
    { ...available, rows: [{ ...row, completedAt: "some text" }] },
    { ...available, rows: [row, row], counts: { eligible: 2, protected: 0, tooYoung: 0 } },
    { ...available, rows: [{ ...row, estimatedLogicalBytes: 8 * 1024 * 1024 + 1 }] },
    { ...available, rows: [{ ...row, classification: "protected" }] },
  ]) assert.throws(() => parseRetentionPreview(malformed, 30), /Invalid retention preview/);
});

test("off and unavailable are not a successful zero-count preview", () => {
  const unavailable = { ...shared, outcome: "unavailable", reason: "capture_unavailable", counts: null, rows: [], danglingReferences: null };
  const off = { ...unavailable, days: 0, outcome: "off", reason: null };
  assert.deepEqual(parseRetentionPreview(unavailable, 30), unavailable);
  assert.deepEqual(parseRetentionPreview(off, 0), off);
  assert.throws(() => parseRetentionPreview({ ...unavailable, counts: {eligible:0,protected:0,tooYoung:0} },30), /Invalid retention preview/);
});
