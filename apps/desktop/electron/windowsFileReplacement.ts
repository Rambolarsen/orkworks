import { execFileSync } from "node:child_process";
import { win32 } from "node:path";

// File.Replace uses ReplaceFileW. Keep paths out of the command parser and
// let callers handle publication failures. Backup deletion is best effort.
const command = [
  "$ErrorActionPreference = 'Stop'",
  "[System.IO.File]::Replace($env:ORKWORKS_TEMPORARY, $env:ORKWORKS_TARGET, $env:ORKWORKS_BACKUP, $true)",
  "try { [System.IO.File]::Delete($env:ORKWORKS_BACKUP) } catch {}",
].join("; ");

export function replaceWindowsFile(temporary: string, target: string, kind: "settings" | "knowledge"): void {
  const root = process.env.SystemRoot || process.env.WINDIR;
  if (!root || !/^[a-z]:[\\/]/i.test(root)) throw new Error("Missing absolute Windows directory");
  const system = win32.join(root, "System32");
  const powershell = win32.join(system, "WindowsPowerShell", "v1.0", "powershell.exe");
  const env: NodeJS.ProcessEnv = Object.create(null);
  env.SystemRoot = root;
  env.WINDIR = root;
  env.PATH = system;
  if (process.env.TEMP) env.TEMP = process.env.TEMP;
  if (process.env.TMP) env.TMP = process.env.TMP;
  env.ORKWORKS_TEMPORARY = temporary;
  env.ORKWORKS_TARGET = target;
  env.ORKWORKS_BACKUP = temporary + ".bak";
  execFileSync(powershell, ["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", command], {
    env,
    stdio: "ignore",
    ...(kind === "knowledge" ? { windowsHide: true, timeout: 5_000 } : {}),
  });
}
