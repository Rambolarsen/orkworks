import assert from "node:assert/strict";
import test from "node:test";
import {
  computeVirtualWindow,
  DEFAULT_PAGED_OVERSCAN,
  DEFAULT_PAGED_ROW_HEIGHT,
  scrollOffsetForRowIndex,
} from "../src/pagedSessionsVirtualWindow.ts";

test("empty list produces a zero-height virtual window", () => {
  assert.deepEqual(
    computeVirtualWindow({ totalCount: 0, scrollTop: 120, viewportHeight: 400 }),
    { startIndex: 0, endIndex: 0, topSpacerPx: 0, bottomSpacerPx: 0, totalHeightPx: 0 },
  );
});

test("bounds rendered rows to viewport plus overscan and preserves exact total height invariant", () => {
  const win = computeVirtualWindow({
    totalCount: 205,
    scrollTop: 0,
    viewportHeight: 240,
    rowHeight: 48,
    overscan: 3,
  });
  // 240 / 48 = 5 visible rows [0..5), + 3 overscan -> [0..8)
  assert.deepEqual(win, {
    startIndex: 0,
    endIndex: 8,
    topSpacerPx: 0,
    bottomSpacerPx: (205 - 8) * 48,
    totalHeightPx: 205 * 48,
  });
  assert.equal(
    win.topSpacerPx + (win.endIndex - win.startIndex) * 48 + win.bottomSpacerPx,
    win.totalHeightPx,
  );
});

test("mid-list fractional scroll includes partially visible top and bottom rows plus symmetric overscan", () => {
  const win = computeVirtualWindow({
    totalCount: 200,
    scrollTop: 48 * 50 + 12,
    viewportHeight: 240,
    rowHeight: 48,
    overscan: 2,
  });
  // firstVisible = 50, lastVisibleExclusive = ceil((2412 + 240)/48) = ceil(55.25) = 56
  // with overscan 2 -> [48, 58)
  assert.deepEqual(win, {
    startIndex: 48,
    endIndex: 58,
    topSpacerPx: 48 * 48,
    bottomSpacerPx: (200 - 58) * 48,
    totalHeightPx: 200 * 48,
  });
});

test("clamps scrollTop past a newly shrunken list instead of rendering an empty slice", () => {
  const win = computeVirtualWindow({
    totalCount: 10,
    scrollTop: 9_000,
    viewportHeight: 240,
    rowHeight: 48,
    overscan: 1,
  });
  // maxScrollTop = 10*48 - 240 = 240 -> visible [5, 10), with overscan 1 -> [4, 10)
  assert.deepEqual(win, {
    startIndex: 4,
    endIndex: 10,
    topSpacerPx: 4 * 48,
    bottomSpacerPx: 0,
    totalHeightPx: 10 * 48,
  });
});

test("sanitizes invalid numeric inputs safely with defaults", () => {
  const win = computeVirtualWindow({
    totalCount: 50,
    scrollTop: Number.NaN,
    viewportHeight: -10,
    rowHeight: 0,
    overscan: -5,
  });
  assert.equal(win.startIndex, 0);
  assert.equal(win.endIndex, 1 + DEFAULT_PAGED_OVERSCAN);
  assert.equal(win.totalHeightPx, 50 * DEFAULT_PAGED_ROW_HEIGHT);
});

test("scrollOffsetForRowIndex keeps already-visible rows stable and scrolls minimal distance otherwise", () => {
  assert.equal(
    scrollOffsetForRowIndex({ index: 3, totalCount: 100, scrollTop: 48, viewportHeight: 240, rowHeight: 48 }),
    48,
  );
  // Row 0 is above scrollTop=96 -> scroll up to 0
  assert.equal(
    scrollOffsetForRowIndex({ index: 0, totalCount: 100, scrollTop: 96, viewportHeight: 240, rowHeight: 48 }),
    0,
  );
  // Row 10 bottom is 11*48 = 528; viewportHeight=240 -> scroll down to 528 - 240 = 288
  assert.equal(
    scrollOffsetForRowIndex({ index: 10, totalCount: 100, scrollTop: 48, viewportHeight: 240, rowHeight: 48 }),
    288,
  );
  // Empty list returns 0
  assert.equal(
    scrollOffsetForRowIndex({ index: 0, totalCount: 0, scrollTop: 100, viewportHeight: 240, rowHeight: 48 }),
    0,
  );
  // Clamps stale scrollTop past maxScrollTop when a list has shrunk
  assert.equal(
    scrollOffsetForRowIndex({ index: 9, totalCount: 10, scrollTop: 5_000, viewportHeight: 240, rowHeight: 48 }),
    240,
  );
});

test("supports zero overscan and lists shorter than the viewport without spacer drift", () => {
  assert.deepEqual(
    computeVirtualWindow({ totalCount: 100, scrollTop: 0, viewportHeight: 240, rowHeight: 48, overscan: 0 }),
    { startIndex: 0, endIndex: 5, topSpacerPx: 0, bottomSpacerPx: 95 * 48, totalHeightPx: 100 * 48 },
  );
  assert.deepEqual(
    computeVirtualWindow({ totalCount: 3, scrollTop: 50, viewportHeight: 240, rowHeight: 48, overscan: 2 }),
    { startIndex: 0, endIndex: 3, topSpacerPx: 0, bottomSpacerPx: 0, totalHeightPx: 3 * 48 },
  );
});
