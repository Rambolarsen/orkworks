import type { Session } from "electron";

/**
 * Electron downloads spelling dictionaries from Google unless no language is
 * selected. Disabling spellcheck on the window or session does not stop that.
 * macOS uses its own spellchecker and downloads nothing.
 */
export function disableSpellcheckDownloads(
  session: Pick<Session, "setSpellCheckerLanguages">,
  platform: NodeJS.Platform = process.platform,
): void {
  if (platform !== "darwin") session.setSpellCheckerLanguages([]);
}
