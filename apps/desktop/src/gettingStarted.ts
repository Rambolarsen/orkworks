const completionKey = "orkworks-workspace-opened";

export function hasOpenedWorkspace(): boolean {
  try {
    return localStorage.getItem(completionKey) === "1";
  } catch {
    return false;
  }
}

export function rememberWorkspaceOpened(): void {
  try {
    localStorage.setItem(completionKey, "1");
  } catch {
    // Workspace access still works if the renderer cannot save preferences.
  }
}
