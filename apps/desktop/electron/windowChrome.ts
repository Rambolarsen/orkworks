import type { BrowserWindow, BrowserWindowConstructorOptions, Menu } from "electron";
import type { WindowChromeColors } from "./appearance.ts";

const WINDOWS_TITLE_BAR_HEIGHT = 38;

const DEFAULT_TITLEBAR_OVERLAY = { color: "#0c0d10", symbolColor: "#eceef1", height: WINDOWS_TITLE_BAR_HEIGHT - 1 };

export function getWindowChromeOptions(
  platform: NodeJS.Platform,
  colors?: WindowChromeColors,
): BrowserWindowConstructorOptions {
  const background = colors ? { backgroundColor: colors.backgroundColor } : {};
  if (platform === "win32") {
    return {
      ...background,
      accentColor: colors?.borderColor,
      titleBarStyle: "hidden",
      autoHideMenuBar: true,
      // The renderer uses the final pixel of the header for its full-width divider.
      titleBarOverlay: colors
        ? { ...DEFAULT_TITLEBAR_OVERLAY, color: colors.titleBarColor, symbolColor: colors.symbolColor }
        : DEFAULT_TITLEBAR_OVERLAY,
    };
  }
  return platform === "darwin" ? { ...background, titleBarStyle: "hiddenInset" } : { ...background };
}

export interface WindowChromeTarget {
  setBackgroundColor(backgroundColor: string): void;
  setIcon(iconPath: string): void;
  setAccentColor?(color: string): void;
  setTitleBarOverlay?(options: { color: string; symbolColor: string; height: number }): void;
}

export function applyWindowChrome(
  target: WindowChromeTarget,
  platform: NodeJS.Platform,
  colors: WindowChromeColors,
  iconPath: string,
): void {
  target.setBackgroundColor(colors.backgroundColor);
  if (platform === "win32" || platform === "linux") {
    target.setIcon(iconPath);
  }
  if (platform === "win32") {
    target.setAccentColor?.(colors.borderColor);
    target.setTitleBarOverlay?.({
      color: colors.titleBarColor,
      symbolColor: colors.symbolColor,
      height: DEFAULT_TITLEBAR_OVERLAY.height,
    });
  }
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
        // The renderer keeps the header at least as tall as the native controls and divider.
        y: Math.round(WINDOWS_TITLE_BAR_HEIGHT * Math.max(1, window.webContents.getZoomFactor())),
        callback: () => { openingOrOpen = false; },
      });
    });
  });
}
