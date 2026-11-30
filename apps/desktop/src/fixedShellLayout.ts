import type { ShellPreferences } from "./orkworksWindow";

export const SHELL_SEPARATOR_WIDTH = 6;
const clamp = (value: number, min: number, max: number) => Math.max(min, Math.min(max, value));

/** Width is measured in CSS pixels, so Electron zoom naturally uses the same breakpoints. */
export function computeShellLayout(width: number, preferences: ShellPreferences, inspectorOpen: boolean) {
  const mode = width < 860 ? "compact" : width < 1180 ? "medium" : "wide";
  const sessionsVisible = mode !== "compact" && preferences.sessionsVisible;
  const panelSpace = width - 560;
  const sessionsBudget = panelSpace - SHELL_SEPARATOR_WIDTH;
  const inspectorBudget = panelSpace - SHELL_SEPARATOR_WIDTH * (sessionsVisible ? 2 : 1);
  let sessionsWidth = sessionsVisible ? clamp(preferences.sessionsWidth, 200, Math.min(320, sessionsBudget)) : 0;
  let inspectorWidth = inspectorOpen && mode === "wide" ? clamp(preferences.inspectorWidth, 280, 420) : 0;
  const inspectorOverlay = inspectorWidth > 0 && !preferences.inspectorPinned;
  const inspectorPinned = inspectorWidth > 0 && !inspectorOverlay;
  if (inspectorPinned) {
    // Even at 1180px, a 320px Sessions panel leaves 288px for the inspector.
    inspectorWidth = Math.min(inspectorWidth, inspectorBudget - sessionsWidth);
    if (sessionsVisible) sessionsWidth = clamp(sessionsWidth, 200, inspectorBudget - inspectorWidth);
  }
  const reservedInspectorSpace = inspectorPinned ? inspectorWidth + SHELL_SEPARATOR_WIDTH : 0;
  const sessionsMaximum = Math.min(320, sessionsBudget - reservedInspectorSpace);
  const inspectorMaximum = inspectorOverlay ? 420 : Math.min(420, inspectorBudget - sessionsWidth);
  return { inspectorOverlay, mode, sessionsVisible, sessionsWidth, inspectorWidth, sessionsMaximum, inspectorMaximum,
    inspectorPage: inspectorOpen && inspectorWidth === 0 };
}
