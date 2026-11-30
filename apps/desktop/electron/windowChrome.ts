import type { BrowserWindow, BrowserWindowConstructorOptions, Menu } from "electron";

const WINDOWS_TITLE_BAR_HEIGHT = 38;

export function getWindowChromeOptions(platform: NodeJS.Platform): BrowserWindowConstructorOptions {
  if (platform === "win32") {
    return {
      titleBarStyle: "hidden",
      autoHideMenuBar: true,
      // Match the app's dark tokens, independently of the OS theme.
      titleBarOverlay: { color: "#0c0d10", symbolColor: "#eceef1", height: WINDOWS_TITLE_BAR_HEIGHT },
    };
  }
  return platform === "darwin" ? { titleBarStyle: "hiddenInset" } : {};
}

export function installWindowsApplicationMenu(
  window: BrowserWindow,
  getMenu: () => Pick<Menu, "popup"> | null,
  isCapturingHotkey: () => boolean,
): void {
  const WM_SYSCOMMAND = 0x0112;
  const SC_KEYMENU = 0xf100;
  let openingOrOpen = false;

  // Electron's frameless windows register accelerators but have no menu bar
  // for bare Alt to reveal. Reuse the application menu as a window popup.
  window.hookWindowMessage(WM_SYSCOMMAND, (command, detail) => {
    if ((command.readUInt16LE(0) & 0xfff0) !== SC_KEYMENU
      || detail.readUInt32LE(0) !== 0 || openingOrOpen || isCapturingHotkey()) return;

    openingOrOpen = true;
    setImmediate(() => {
      if (window.isDestroyed() || !window.isFocused() || isCapturingHotkey()) {
        openingOrOpen = false;
        return;
      }
      const menu = getMenu();
      if (!menu) {
        openingOrOpen = false;
        return;
      }
      menu.popup({
        window,
        x: 16,
        y: Math.round(WINDOWS_TITLE_BAR_HEIGHT * window.webContents.getZoomFactor()),
        callback: () => { openingOrOpen = false; },
      });
    });
  });
}
