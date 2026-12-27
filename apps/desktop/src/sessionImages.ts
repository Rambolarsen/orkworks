export const IMAGE_ACCEPT = "image/png,image/jpeg,image/webp";
export interface SessionImage { name: string; mimeType: string; dataBase64: string }
export interface DraftImage extends SessionImage { id: string; previewUrl: string; bytes: number; pixels: number }
const MiB = 1024 * 1024;
export const IMAGE_LIMITS = { count: 8, fileMiB: 5, totalMiB: 20 } as const;

export function formatImageBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < MiB) return `${Number((bytes / 1024).toFixed(1))} KiB`;
  return `${Number((bytes / MiB).toFixed(1))} MiB`;
}

export function validateImageSelection(count: number, bytes: number, files: readonly { name: string; size: number }[]): void {
  if (count + files.length > IMAGE_LIMITS.count) throw new Error("Attach at most eight images.");
  let total = bytes;
  for (const file of files) {
    if (!file.size) throw new Error(`${file.name}: image is empty.`);
    if (new TextEncoder().encode(file.name).length > 255) throw new Error(`${file.name}: image name is too long.`);
    if (file.size > IMAGE_LIMITS.fileMiB * MiB) throw new Error(`${file.name}: maximum image size is ${IMAGE_LIMITS.fileMiB} MiB.`);
    total += file.size;
  }
  if (total > IMAGE_LIMITS.totalMiB * MiB) throw new Error(`Images must total at most ${IMAGE_LIMITS.totalMiB} MiB.`);
}
export function validateImageDimensions(width: number, height: number, existingPixels: number): number {
  if (!Number.isSafeInteger(width) || !Number.isSafeInteger(height) || width <= 0 || height <= 0) throw new Error("Invalid image dimensions.");
  const pixels = width * height;
  if (pixels > 16_000_000) throw new Error("Each image must be at most 16 megapixels.");
  if (pixels + existingPixels > 40_000_000) throw new Error("Images must total at most 40 megapixels.");
  return pixels;
}
export function imageType(bytes: Uint8Array): string {
  if (bytes.length >= 8 && [137,80,78,71,13,10,26,10].every((v,i) => bytes[i] === v)) return "image/png";
  if (bytes[0] === 255 && bytes[1] === 216 && bytes[2] === 255) return "image/jpeg";
  if (new TextDecoder().decode(bytes.subarray(0,4)) === "RIFF" && new TextDecoder().decode(bytes.subarray(8,12)) === "WEBP") return "image/webp";
  throw new Error("Use a PNG, JPEG, or WebP image.");
}

function invalidDimensions(): never {
  throw new Error("Cannot read image dimensions.");
}

const jpegFrameMarkers = new Set([
  0xc0, 0xc1, 0xc2, 0xc3, 0xc5, 0xc6, 0xc7,
  0xc9, 0xca, 0xcb, 0xcd, 0xce, 0xcf,
]);

function jpegSegmentLength(view: DataView, offset: number, minimum: number): number {
  if (offset + 2 > view.byteLength) return invalidDimensions();
  const length = view.getUint16(offset);
  if (length < minimum || offset + length > view.byteLength) return invalidDimensions();
  return length;
}

function jpegDimensions(bytes: Uint8Array, view: DataView) {
  let offset = 2;
  while (offset + 3 < bytes.length && bytes[offset++] === 0xff) {
    while (bytes[offset] === 0xff) offset++;
    const marker = bytes[offset++];
    if (marker === 0xd9 || marker === 0xda) break; // End of image or start of scan.
    if (marker === 0x01 || (marker >= 0xd0 && marker <= 0xd7)) continue;

    const frame = jpegFrameMarkers.has(marker);
    const length = jpegSegmentLength(view, offset, frame ? 8 : 2);
    if (frame) return { width: view.getUint16(offset + 5), height: view.getUint16(offset + 3) };
    offset += length;
  }
  return invalidDimensions();
}

function webpDimensions(bytes: Uint8Array, view: DataView, chunk: string) {
  if (bytes.length < 30) return invalidDimensions();
  if (chunk === "VP8X") {
    const little24 = (offset: number) => view.getUint16(offset, true) + bytes[offset + 2] * 65536;
    return { width: little24(24) + 1, height: little24(27) + 1 };
  }
  if (chunk === "VP8L" && bytes[20] === 0x2f) {
    // Two consecutive 14-bit fields store width and height minus one.
    const packed = view.getUint32(21, true);
    return { width: (packed & 0x3fff) + 1, height: ((packed >>> 14) & 0x3fff) + 1 };
  }
  if (chunk === "VP8 " && bytes[23] === 0x9d && bytes[24] === 0x01 && bytes[25] === 0x2a) {
    return { width: view.getUint16(26, true) & 0x3fff, height: view.getUint16(28, true) & 0x3fff };
  }
  return invalidDimensions();
}

// Read bounded container headers before asking Chromium to allocate pixels.
export function imageDimensions(bytes: Uint8Array, mimeType: string): { width: number; height: number } {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  if (mimeType === "image/jpeg") return jpegDimensions(bytes, view);

  const chunk = new TextDecoder().decode(bytes.subarray(12, 16));
  if (mimeType === "image/webp") return webpDimensions(bytes, view, chunk);
  if (mimeType === "image/png" && bytes.length >= 24 && chunk === "IHDR") {
    return { width: view.getUint32(16), height: view.getUint32(20) };
  }
  return invalidDimensions();
}

export function releaseImages(images: readonly DraftImage[]): void { for (const image of images) URL.revokeObjectURL(image.previewUrl); }
export async function prepareImageBatch(existing: readonly DraftImage[], files: readonly File[]): Promise<DraftImage[]> {
  validateImageSelection(existing.length, existing.reduce((n,i) => n + i.bytes, 0), files);
  const added: DraftImage[] = [];
  let totalPixels = existing.reduce((n,i) => n + i.pixels, 0);
  try {
    for (const file of files) {
      try {
        const bytes = new Uint8Array(await file.arrayBuffer());
        const mimeType = imageType(bytes);
        const {width, height} = imageDimensions(bytes, mimeType);
        const pixels = validateImageDimensions(width, height, totalPixels);
        const scale = Math.min(1, 512 / Math.max(width, height));
        const bitmap = await createImageBitmap(new Blob([bytes], {type: mimeType}), {resizeWidth: Math.max(1, Math.round(width * scale)), resizeHeight: Math.max(1, Math.round(height * scale))});
        let preview: Blob;
        try {
          const canvas = document.createElement("canvas"); canvas.width = bitmap.width; canvas.height = bitmap.height;
          const context = canvas.getContext("2d");
          if (!context) throw new Error("Image preview is unavailable.");
          context.drawImage(bitmap, 0, 0);
          preview = await new Promise<Blob>((resolve,reject) => canvas.toBlob((blob) => blob ? resolve(blob) : reject(new Error("Cannot preview image.")), "image/png"));
          canvas.width = 0; canvas.height = 0;
        } finally { bitmap.close(); }
        let binary = "";
        for (let offset = 0; offset < bytes.length; offset += 8192) binary += String.fromCharCode(...bytes.subarray(offset, offset + 8192));
        added.push({id: crypto.randomUUID(), name: file.name, mimeType, dataBase64: btoa(binary), previewUrl: URL.createObjectURL(preview), bytes: bytes.length, pixels});
        totalPixels += pixels;
      } catch (error) {
        throw new Error(`${file.name}: ${error instanceof Error ? error.message : "Cannot read image."}`);
      }
    }
    return added;
  } catch (error) { releaseImages(added); throw error; }
}
