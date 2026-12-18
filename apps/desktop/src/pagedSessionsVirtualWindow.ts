export const DEFAULT_PAGED_ROW_HEIGHT = 48;
export const DEFAULT_PAGED_OVERSCAN = 4;

export interface VirtualWindowInput {
  totalCount: number;
  scrollTop: number;
  viewportHeight: number;
  rowHeight?: number;
  overscan?: number;
}

export interface VirtualWindow {
  startIndex: number;
  endIndex: number;
  topSpacerPx: number;
  bottomSpacerPx: number;
  totalHeightPx: number;
}

export interface ScrollOffsetInput {
  index: number;
  totalCount: number;
  scrollTop: number;
  viewportHeight: number;
  rowHeight?: number;
}

export function sanitizeVirtualRowHeight(value: number | undefined): number {
  return typeof value === "number" && Number.isFinite(value) && value >= 1
    ? value
    : DEFAULT_PAGED_ROW_HEIGHT;
}

function sanitizeOverscan(value: number | undefined): number {
  return typeof value === "number" && Number.isFinite(value) && value >= 0
    ? Math.floor(value)
    : DEFAULT_PAGED_OVERSCAN;
}

function sanitizeNonNegative(value: number): number {
  return Number.isFinite(value) && value > 0 ? value : 0;
}

export function sanitizeVirtualViewportHeight(value: number, rowHeight: number): number {
  return Number.isFinite(value) && value >= rowHeight ? value : rowHeight;
}

export function computeVirtualWindow(input: VirtualWindowInput): VirtualWindow {
  const totalCount = Number.isFinite(input.totalCount) && input.totalCount > 0
    ? Math.floor(input.totalCount)
    : 0;
  if (totalCount === 0) {
    return { startIndex: 0, endIndex: 0, topSpacerPx: 0, bottomSpacerPx: 0, totalHeightPx: 0 };
  }

  const rowHeight = sanitizeVirtualRowHeight(input.rowHeight);
  const overscan = sanitizeOverscan(input.overscan);
  const viewportHeight = sanitizeVirtualViewportHeight(input.viewportHeight, rowHeight);
  const totalHeightPx = totalCount * rowHeight;
  const maxScrollTop = Math.max(0, totalHeightPx - viewportHeight);
  const clampedScrollTop = Math.min(sanitizeNonNegative(input.scrollTop), maxScrollTop);

  const firstVisible = Math.floor(clampedScrollTop / rowHeight);
  const lastVisibleExclusive = Math.ceil((clampedScrollTop + viewportHeight) / rowHeight);
  const startIndex = Math.max(0, firstVisible - overscan);
  const endIndex = Math.min(totalCount, lastVisibleExclusive + overscan);

  return {
    startIndex,
    endIndex,
    topSpacerPx: startIndex * rowHeight,
    bottomSpacerPx: (totalCount - endIndex) * rowHeight,
    totalHeightPx,
  };
}

export function scrollOffsetForRowIndex(input: ScrollOffsetInput): number {
  const totalCount = Number.isFinite(input.totalCount) && input.totalCount > 0
    ? Math.floor(input.totalCount)
    : 0;
  if (totalCount === 0) return 0;

  const rowHeight = sanitizeVirtualRowHeight(input.rowHeight);
  const viewportHeight = sanitizeVirtualViewportHeight(input.viewportHeight, rowHeight);
  const maxScrollTop = Math.max(0, totalCount * rowHeight - viewportHeight);
  const clampedIndex = Math.max(0, Math.min(totalCount - 1, Math.floor(Number.isFinite(input.index) ? input.index : 0)));
  const currentScrollTop = Math.min(sanitizeNonNegative(input.scrollTop), maxScrollTop);
  const rowTop = clampedIndex * rowHeight;
  const rowBottom = rowTop + rowHeight;

  if (rowTop < currentScrollTop) return Math.min(rowTop, maxScrollTop);
  if (rowBottom > currentScrollTop + viewportHeight) return Math.min(Math.max(0, rowBottom - viewportHeight), maxScrollTop);
  return currentScrollTop;
}
