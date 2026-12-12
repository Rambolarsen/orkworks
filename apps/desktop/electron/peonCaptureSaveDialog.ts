import type { BrowserWindow, SaveDialogOptions, SaveDialogReturnValue } from "electron";

export async function choosePeonCaptureSavePath(
  window: BrowserWindow,
  dialog: { showSaveDialog(owner: BrowserWindow, options: SaveDialogOptions): Promise<SaveDialogReturnValue> },
): Promise<string | null> {
  const result = await dialog.showSaveDialog(window, {
    title: "Export exact capture",
    message: "Choose an existing private folder. An interrupted save can leave a temporary copy of the sensitive capture there. You manage these files outside OrkWorks history deletion.",
    buttonLabel: "Export",
    filters: [{ name: "JSON", extensions: ["json"] }],
  });
  return result.canceled ? null : result.filePath ?? null;
}
