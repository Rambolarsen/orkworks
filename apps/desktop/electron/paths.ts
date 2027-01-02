import * as path from "path";
import * as crypto from "crypto";

export function getDevRepoRoot(electronDir: string): string {
  return path.resolve(electronDir, "..", "..", "..");
}

export function getDevSidecarPath(electronDir: string): string {
  return path.join(getDevRepoRoot(electronDir), "crates", "orkworksd", "target", "debug", "orkworksd");
}

export function getDevUserDataPath(electronDir: string, baseUserDataPath: string, devPort: string): string {
  const repoRoot = getDevRepoRoot(electronDir);
  const digest = crypto.createHash("sha256").update(`${repoRoot}:${devPort}`).digest("hex").slice(0, 12);
  return path.join(baseUserDataPath, `dev-${digest}`);
}

export const LEGACY_USER_DATA_DIR_NAME = "OrkWorks";

export interface PreservedUserDataPathOptions {
  appDataPath: string;
  currentUserDataPath: string;
  appName: string;
  hasUserDataDirSwitch: boolean;
  packageName?: string;
}

/**
 * Preserves the legacy `OrkWorks` Electron userData directory across the
 * Phase 2 `productName` / `app.setName("orkwork")` rename without clobbering
 * explicit `--user-data-dir` switches or custom test profiles.
 */
export function resolvePreservedUserDataPath(options: PreservedUserDataPathOptions): string | null {
  if (options.hasUserDataDirSwitch) return null;
  const current = path.resolve(options.currentUserDataPath);
  const legacy = path.resolve(path.join(options.appDataPath, LEGACY_USER_DATA_DIR_NAME));
  if (current === legacy) return null;
  const defaultNames = new Set([options.appName, "Electron"]);
  if (options.packageName) defaultNames.add(options.packageName);
  for (const name of defaultNames) {
    if (current === path.resolve(path.join(options.appDataPath, name))) {
      return legacy;
    }
  }
  return null;
}

export function getPackagedSidecarPath(resourcesPath: string, platform: NodeJS.Platform): string {
  const binaryName = platform === "win32" ? "orkworksd.exe" : "orkworksd";
  return path.join(resourcesPath, binaryName);
}
