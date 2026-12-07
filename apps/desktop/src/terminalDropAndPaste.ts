import { imageDimensions, imageType, validateImageDimensions, validateImageSelection, type SessionImage } from "./sessionImages.ts";

export interface LivePasteClipboardLike {
  items?: Iterable<{ kind: string; getAsFile(): File | null }>;
  files?: Iterable<File>;
  getData(format: string): string;
}

export type TerminalPasteClassification =
  | { kind: "passthrough" }
  | { kind: "local-paths"; paths: string[] }
  | { kind: "image-files"; files: File[] };

export type TerminalDropClassification =
  | { kind: "local-paths"; paths: string[] }
  | { kind: "image-files"; files: File[] }
  | { kind: "error"; message: string };

const CONTROL_CHAR_PATTERN = /[\u0000-\u001f\u007f-\u009f]/;
const POSIX_SAFE_UNQUOTED = /^[A-Za-z0-9._/@:+-]+$/;
const WINDOWS_NEEDS_QUOTING = /[\s&|<>()^%!;`$'#@{}\[\],]/;
const SUPPORTED_IMAGE_MIMES = new Set(["image/png", "image/jpeg", "image/webp"]);
const inFlightLiveImageSessions = new Set<string>();

export function tryBeginLiveImageAttach(sessionId: string): boolean {
  if (!sessionId || inFlightLiveImageSessions.has(sessionId)) return false;
  inFlightLiveImageSessions.add(sessionId);
  return true;
}

export function endLiveImageAttach(sessionId: string): void {
  inFlightLiveImageSessions.delete(sessionId);
}

export function isLiveImageAttachBusy(sessionId: string): boolean {
  return inFlightLiveImageSessions.has(sessionId);
}

export function basenameFromPath(filePath: string): string {
  const trimmed = filePath.replace(/[\\/]+$/, "");
  if (!trimmed) return filePath;
  const slash = Math.max(trimmed.lastIndexOf("/"), trimmed.lastIndexOf("\\"));
  return slash >= 0 ? trimmed.slice(slash + 1) : trimmed;
}

export function formatTerminalPaths(paths: readonly string[], platform: string): string {
  if (!paths.length) {
    throw new Error("No file paths to insert.");
  }
  const isWindows = platform === "win32";
  const formatted = paths.map((rawPath) => {
    if (!rawPath || CONTROL_CHAR_PATTERN.test(rawPath)) {
      throw new Error("File path contains unsupported control characters.");
    }
    if (isWindows) {
      if (rawPath.includes('"')) {
        throw new Error("File path contains unsupported quote characters.");
      }
      return WINDOWS_NEEDS_QUOTING.test(rawPath) ? `"${rawPath}"` : rawPath;
    }
    if (POSIX_SAFE_UNQUOTED.test(rawPath) && !rawPath.startsWith("~") && !rawPath.startsWith("-")) {
      return rawPath;
    }
    return `'${rawPath.replaceAll("'", "'\\''")}'`;
  });
  return `${formatted.join(" ")} `;
}

function collectClipboardFiles(clipboardData: LivePasteClipboardLike): File[] {
  const fromItems: File[] = [];
  if (clipboardData.items) {
    for (const item of clipboardData.items) {
      if (item.kind !== "file") continue;
      const file = item.getAsFile();
      if (file) fromItems.push(file);
    }
  }
  if (fromItems.length > 0) return fromItems;
  return clipboardData.files ? Array.from(clipboardData.files) : [];
}

export function classifyTerminalPaste(
  clipboardData: LivePasteClipboardLike,
  getPathForFile: (file: File) => string,
): TerminalPasteClassification {
  const files = collectClipboardFiles(clipboardData);
  const plainText = clipboardData.getData("text/plain");
  if (!files.length) return { kind: "passthrough" };

  const resolvedPaths = files.map((file) => getPathForFile(file) || "");
  const allLocal = resolvedPaths.every((entry) => entry.length > 0);
  if (allLocal) {
    if (!plainText) {
      return { kind: "local-paths", paths: resolvedPaths };
    }
    const lines = plainText
      .split(/\r?\n/)
      .map((line) => line.trim())
      .filter((line) => line.length > 0);
    if (
      lines.length === resolvedPaths.length &&
      lines.every((line, index) => line === basenameFromPath(resolvedPaths[index]))
    ) {
      return { kind: "local-paths", paths: resolvedPaths };
    }
  }

  if (plainText.length > 0) {
    return { kind: "passthrough" };
  }
  return { kind: "image-files", files };
}

export function classifyTerminalDrop(
  files: readonly File[],
  getPathForFile: (file: File) => string,
): TerminalDropClassification {
  if (!files.length) {
    return { kind: "error", message: "Drop local files or PNG, JPEG, or WebP images." };
  }
  const resolvedPaths = files.map((file) => getPathForFile(file) || "");
  const localCount = resolvedPaths.filter((entry) => entry.length > 0).length;
  if (localCount === files.length) {
    return { kind: "local-paths", paths: resolvedPaths };
  }
  if (localCount === 0) {
    const unsupported = files.some((file) => file.type && !SUPPORTED_IMAGE_MIMES.has(file.type));
    if (unsupported) {
      return { kind: "error", message: "Drop local files or PNG, JPEG, or WebP images." };
    }
    return { kind: "image-files", files: Array.from(files) };
  }
  return {
    kind: "error",
    message: "Drop either local files or browser images together, not both at once.",
  };
}

function bytesToBase64(bytes: Uint8Array): string {
  let binary = "";
  for (let offset = 0; offset < bytes.length; offset += 8192) {
    binary += String.fromCharCode(...bytes.subarray(offset, offset + 8192));
  }
  return btoa(binary);
}

function fallbackImageName(mimeType: string, index: number): string {
  const ext = mimeType === "image/png" ? "png" : mimeType === "image/jpeg" ? "jpg" : "webp";
  return `clipboard-image-${index + 1}.${ext}`;
}

export interface LivePasteDeliveryFence {
  mounted: boolean;
  activeSessionId: string | null;
  capturedSessionId: string;
  activeWorkspaceIdentity: string | null;
  capturedWorkspaceIdentity: string;
  starting: boolean;
  sameHandle: boolean;
  disposed: boolean;
  ended: boolean;
  unavailable: boolean;
  disableStdin: boolean;
  wrapperConnected: boolean;
  wrapperVisible: boolean;
}

export function canDeliverLivePaste(fence: LivePasteDeliveryFence): boolean {
  return (
    fence.mounted
    && fence.activeSessionId === fence.capturedSessionId
    && fence.activeWorkspaceIdentity === fence.capturedWorkspaceIdentity
    && !fence.starting
    && fence.sameHandle
    && !fence.disposed
    && !fence.ended
    && !fence.unavailable
    && !fence.disableStdin
    && fence.wrapperConnected
    && fence.wrapperVisible
  );
}

export async function encodeLiveImages(
  files: readonly File[],
  options?: {
    verifyDecode?: (bytes: Uint8Array, mimeType: string) => Promise<void>;
  },
): Promise<SessionImage[]> {
  const normalizedMeta = files.map((file, index) => ({
    name: file.name || `clipboard-image-${index + 1}.png`,
    size: file.size,
  }));
  validateImageSelection(0, 0, normalizedMeta);

  const encoded: SessionImage[] = [];
  let totalPixels = 0;
  for (let index = 0; index < files.length; index += 1) {
    const file = files[index];
    const displayName = file.name || `clipboard-image-${index + 1}`;
    try {
      const bytes = new Uint8Array(await file.arrayBuffer());
      const mimeType = imageType(bytes);
      const { width, height } = imageDimensions(bytes, mimeType);
      const pixels = validateImageDimensions(width, height, totalPixels);
      if (options?.verifyDecode) {
        await options.verifyDecode(bytes, mimeType);
      } else if (typeof createImageBitmap === "function") {
        const bitmap = await createImageBitmap(new Blob([bytes], { type: mimeType }));
        bitmap.close();
      }
      encoded.push({
        name: file.name || fallbackImageName(mimeType, index),
        mimeType,
        dataBase64: bytesToBase64(bytes),
      });
      totalPixels += pixels;
    } catch (error) {
      throw new Error(`${displayName}: ${error instanceof Error ? error.message : "Cannot read image."}`);
    }
  }
  return encoded;
}
