import { app, BrowserWindow, session } from "electron";
import { disableSpellcheckDownloads } from "../../electron/spellcheck.ts";

app.setPath("userData", process.env.ORKWORKS_SPELLCHECK_PROFILE);
app.whenReady().then(async () => {
  const current = session.defaultSession;
  current.setSpellCheckerDictionaryDownloadURL(process.env.ORKWORKS_SPELLCHECK_URL);
  if (process.env.ORKWORKS_SPELLCHECK_MODE === "disabled") disableSpellcheckDownloads(current);
  const window = new BrowserWindow({ show: false });
  await window.loadURL("data:text/html,<textarea>helo</textarea>");
  setTimeout(() => app.quit(), 3_000);
}).catch((error) => {
  console.error(error);
  app.exit(1);
});
