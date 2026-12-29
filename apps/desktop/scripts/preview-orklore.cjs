// A separate development profile, never the desktop app's session or preload.
const { app, BrowserWindow } = require("electron");
const { mkdirSync } = require("node:fs");
const { join } = require("node:path");

const profile = join(app.getPath("appData"), "OrkWorks OrkLore Demo");
mkdirSync(profile, { recursive: true, mode: 0o700 });
app.setPath("userData", profile);
app.setPath("sessionData", profile);
if (!app.requestSingleInstanceLock()) {
  app.quit();
} else {
  let window;
  app.on("second-instance", () => window?.focus());
  app.on("window-all-closed", () => app.quit());
  app.whenReady().then(async () => {
    window = new BrowserWindow({
      width: 720, height: 660,
      webPreferences: { sandbox: true, contextIsolation: true, nodeIntegration: false },
    });
    window.webContents.setWindowOpenHandler(() => ({ action: "deny" }));
    window.webContents.on("will-navigate", event => event.preventDefault());
    window.on("close", () => window.webContents.session.flushStorageData());
    await window.loadFile(join(__dirname, "../tests/fixtures/orklorePreview.html"), {
      query: { restartDemo: "1" },
    });
  }).catch(error => { console.error(error); app.exit(1); });
}
