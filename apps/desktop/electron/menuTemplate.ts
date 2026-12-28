import type { MenuItemConstructorOptions } from "electron";
import type { AppSettings } from "./settingsMemory";

export interface MenuCommand {
  action:
    | "new-session"
    | "focus"
    | "reset-layout"
    | "jump-to-session"
    | "jump-to-next-attention-session"
    | "getting-started"
    | "open-settings"
    | "check-for-updates";
  panelId?: string;
}

export interface BuildMenuTemplateOptions {
  appName: string;
  platform: NodeJS.Platform;
  settings: AppSettings;
  sendCommand: (command: MenuCommand) => void;
  openExternal: (url: string) => void;
  isHotkeyCaptureActive?: () => boolean;
}

export function buildMenuTemplate(options: BuildMenuTemplateOptions): MenuItemConstructorOptions[] {
  const isCapturing = options.isHotkeyCaptureActive?.() ?? false;
  const panelIds = ["sessions", "detail", "terminal", "recommendations"] as const;
  const panelTitles: Record<(typeof panelIds)[number], string> = {
    sessions: "Sessions",
    detail: "Detail",
    terminal: "Terminal",
    recommendations: "Recommendations",
  };
  const panelAccelerators: Record<(typeof panelIds)[number], string> = {
    sessions: options.settings.hotkeys.toggleSessionsPanel,
    detail: options.settings.hotkeys.toggleDetailPanel,
    terminal: options.settings.hotkeys.toggleTerminalPanel,
    recommendations: options.settings.hotkeys.toggleRecommendationsPanel,
  };

  const acceleratorUnlessCapturing = (accelerator: string | null): string | undefined =>
    isCapturing ? undefined : (accelerator ?? undefined);
  const nativeRole = (role: NonNullable<MenuItemConstructorOptions["role"]>, label: string): MenuItemConstructorOptions =>
    isCapturing ? { label, enabled: false } : { role };
  const sendIfNotCapturing = (command: MenuCommand) => {
    if (isCapturing) return;
    options.sendCommand(command);
  };

  const panelItems: MenuItemConstructorOptions[] = panelIds.map((id) => ({
    id,
    label: panelTitles[id],
    accelerator: acceleratorUnlessCapturing(panelAccelerators[id]),
    enabled: !isCapturing,
    click: () => sendIfNotCapturing({ action: "focus", panelId: id }),
  }));

  const resetLayoutItem: MenuItemConstructorOptions = {
    id: "reset-layout",
    label: "Reset Layout",
    click: () => sendIfNotCapturing({ action: "reset-layout" }),
  };
  const resetLayoutAccelerator = acceleratorUnlessCapturing(options.settings.hotkeys.resetLayout);
  if (resetLayoutAccelerator) {
    resetLayoutItem.accelerator = resetLayoutAccelerator;
  }

  return [
    {
      label: options.appName,
      submenu: [
        nativeRole("about", `About ${options.appName}`),
        { type: "separator" },
        nativeRole("services", "Services"),
        { type: "separator" },
        nativeRole("hide", `Hide ${options.appName}`),
        nativeRole("hideOthers", "Hide Others"),
        nativeRole("unhide", "Show All"),
        { type: "separator" },
        nativeRole("quit", `Quit ${options.appName}`),
      ],
    },
    {
      label: "File",
      submenu: [
        {
          id: "new-session",
          label: "New Session",
          accelerator: acceleratorUnlessCapturing(options.settings.hotkeys.newSession),
          click: () => sendIfNotCapturing({ action: "new-session" }),
        },
        { type: "separator" },
        nativeRole("close", "Close"),
      ],
    },
    {
      label: "Edit",
      submenu: [
        nativeRole("undo", "Undo"),
        nativeRole("redo", "Redo"),
        { type: "separator" },
        nativeRole("cut", "Cut"),
        nativeRole("copy", "Copy"),
        nativeRole("paste", "Paste"),
        nativeRole("selectAll", "Select All"),
      ],
    },
    {
      label: "View",
      submenu: [
        ...panelItems,
        { id: "jump-to-session", label: "Jump to Session", enabled: !isCapturing,
          accelerator: acceleratorUnlessCapturing(options.settings.hotkeys.jumpToSession),
          click: () => sendIfNotCapturing({ action: "jump-to-session" }) },
        { id: "jump-to-next-attention-session", label: "Jump to Next Attention Session", enabled: !isCapturing,
          accelerator: acceleratorUnlessCapturing(options.settings.hotkeys.jumpToNextAttentionSession),
          click: () => sendIfNotCapturing({ action: "jump-to-next-attention-session" }) },
        { id: "review", label: "Review", enabled: !isCapturing,
          accelerator: acceleratorUnlessCapturing(options.settings.hotkeys.openReview),
          click: () => sendIfNotCapturing({ action: "focus", panelId: "review" }) },
        { id: "changes", label: "Changes", enabled: !isCapturing,
          accelerator: acceleratorUnlessCapturing(options.settings.hotkeys.openChanges),
          click: () => sendIfNotCapturing({ action: "focus", panelId: "changes" }) },
        { id: "actions", label: "Actions", enabled: !isCapturing,
          accelerator: acceleratorUnlessCapturing(options.settings.hotkeys.toggleActionsPanel),
          click: () => sendIfNotCapturing({ action: "focus", panelId: "actions" }) },
        { id: "next-action", label: "Next Action", enabled: !isCapturing,
          accelerator: acceleratorUnlessCapturing(options.settings.hotkeys.nextAction),
          click: () => sendIfNotCapturing({ action: "focus", panelId: "next-action" }) },
        { type: "separator" },
        resetLayoutItem,
        { type: "separator" },
        nativeRole("reload", "Reload"),
        nativeRole("forceReload", "Force Reload"),
        nativeRole("toggleDevTools", "Toggle Developer Tools"),
        { type: "separator" },
        nativeRole("resetZoom", "Actual Size"),
        nativeRole("zoomIn", "Zoom In"),
        nativeRole("zoomOut", "Zoom Out"),
        { type: "separator" },
        nativeRole("togglefullscreen", "Toggle Full Screen"),
      ],
    },
    {
      label: "Window",
      submenu: [
        nativeRole("minimize", "Minimize"),
        nativeRole("zoom", "Zoom"),
        ...(options.platform === "darwin"
          ? [{ type: "separator" as const }, nativeRole("front", "Bring All to Front")]
          : [nativeRole("close", "Close")]),
      ],
    },
    {
      ...(isCapturing ? { label: "Help" } : { role: "help" as const }),
      submenu: [
        {
          id: "getting-started",
          label: "Getting Started",
          enabled: !isCapturing,
          click: () => sendIfNotCapturing({ action: "getting-started" }),
        },
        { type: "separator" },
        {
          id: "check-for-updates",
          label: "Check for updates",
          enabled: !isCapturing,
          click: () => sendIfNotCapturing({ action: "check-for-updates" }),
        },
        { type: "separator" },
        {
          id: "open-settings",
          label: "Settings…",
          accelerator: acceleratorUnlessCapturing("CmdOrCtrl+,"),
          click: () => sendIfNotCapturing({ action: "open-settings" }),
        },
        { type: "separator" },
        {
          id: "learn-more",
          label: "Learn More",
          enabled: !isCapturing,
          click: () => {
            if (!isCapturing) options.openExternal("https://rambolarsen.github.io/orkworks/");
          },
        },
      ],
    },
  ];
}

export function findMenuItem(
  template: MenuItemConstructorOptions[],
  id: string,
): MenuItemConstructorOptions | undefined {
  for (const item of template) {
    if (item.id === id) return item;
    if (Array.isArray(item.submenu)) {
      const found = findMenuItem(item.submenu, id);
      if (found) return found;
    }
  }
  return undefined;
}
