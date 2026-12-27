import test from "node:test";
import assert from "node:assert/strict";
import { validateImageSelection, validateImageDimensions, imageDimensions, prepareImageBatch, formatImageBytes } from "../src/sessionImages.ts";

test("attachment usage formats bytes in readable binary units", () => {
  assert.equal(formatImageBytes(68), "68 B");
  assert.equal(formatImageBytes(1536), "1.5 KiB");
  assert.equal(formatImageBytes(2.5 * 1024 * 1024), "2.5 MiB");
  assert.equal(formatImageBytes(20 * 1024 * 1024), "20 MiB");
});

// Catches admitting oversized batches before file reads or image decoding.
test("selection rejects a whole batch when it would exceed count or byte limits", () => {
  assert.throws(() => validateImageSelection(7, 0, [{name:"one.png", size:1}, {name:"two.png", size:1}]), /eight/i);
  assert.throws(() => validateImageSelection(0, 0, [{name:"big.png", size:5 * 1024 * 1024 + 1}]), /5 MiB/);
  assert.throws(() => validateImageSelection(4, 20 * 1024 * 1024, [{name:"next.png", size:1}]), /20 MiB/);
  assert.doesNotThrow(() => validateImageSelection(7, 0, [{name:"last.png", size:1}]));
});

test("selection rejects empty files and unbounded names", () => {
  assert.throws(() => validateImageSelection(0, 0, [{name:"empty.png", size:0}]), /empty/i);
  assert.throws(() => validateImageSelection(0, 0, [{name:"é".repeat(128), size:1}]), /name/i);
});

// Catches decoding an image bomb or retaining multiple oversized surfaces.
test("dimensions reject oversized images and aggregate pixels", () => {
  assert.throws(() => validateImageDimensions(4001, 4000, 0), /16 megapixels/);
  assert.throws(() => validateImageDimensions(3000, 3000, 32_000_000), /40 megapixels/);
  assert.throws(() => validateImageDimensions(0, 1, 0), /dimensions/i);
  assert.equal(validateImageDimensions(4000, 4000, 24_000_000), 16_000_000);
});

test("image container dimensions are inspected before pixel allocation", () => {
  const png = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=","base64");
  assert.deepEqual(imageDimensions(png,"image/png"),{width:1,height:1});
  assert.throws(() => imageDimensions(png.subarray(0,23),"image/png"));
  const jpeg = new Uint8Array([255,216,255,192,0,11,8,0,30,0,40,1,1,17,0]);
  assert.deepEqual(imageDimensions(jpeg,"image/jpeg"),{width:40,height:30});
  const webp = new Uint8Array(30); webp.set(new TextEncoder().encode("VP8X"),12); webp[24]=39; webp[27]=29;
  assert.deepEqual(imageDimensions(webp,"image/webp"),{width:40,height:30});
});

test("WebP dimensions respect packed fields, scale bits and the supplied byte range", () => {
  const bytes = Buffer.alloc(40).subarray(4, 34);
  bytes.write("VP8X", 12);
  bytes.writeUIntLE(0x010203, 24, 3);
  bytes.writeUIntLE(0x040506, 27, 3);
  assert.deepEqual(imageDimensions(bytes, "image/webp"), { width: 0x010204, height: 0x040507 });

  bytes.write("VP8L", 12);
  bytes[20] = 0x2f;
  bytes.writeUInt32LE((1 << 28) | (8191 << 14) | 4095, 21);
  assert.deepEqual(imageDimensions(bytes, "image/webp"), { width: 4096, height: 8192 });
  bytes[20] = 0;
  assert.throws(() => imageDimensions(bytes, "image/webp"), /Cannot read image dimensions/);

  bytes.write("VP8 ", 12);
  bytes.set([0x9d, 0x01, 0x2a], 23);
  bytes.writeUInt16LE(0xc000 | 640, 26);
  bytes.writeUInt16LE(0x8000 | 480, 28);
  assert.deepEqual(imageDimensions(bytes, "image/webp"), { width: 640, height: 480 });
  assert.throws(() => imageDimensions(bytes.subarray(0, 29), "image/webp"), /Cannot read image dimensions/);
  bytes[25] = 0;
  assert.throws(() => imageDimensions(bytes, "image/webp"), /Cannot read image dimensions/);
});

test("JPEG skips metadata, fill bytes and standalone markers before a progressive frame", () => {
  const jpeg = Uint8Array.of(
    0xff, 0xd8, 0xff, 0xe1, 0, 4, 0xff, 0xc0,
    0xff, 0xff, 0xd0, 0xff, 0x01,
    0xff, 0xc2, 0, 11, 8, 1, 2, 3, 4, 1, 1, 17, 0,
  );
  assert.deepEqual(imageDimensions(jpeg, "image/jpeg"), { width: 0x0304, height: 0x0102 });
  for (let end = 0; end < jpeg.length; end++) {
    assert.throws(() => imageDimensions(jpeg.subarray(0, end), "image/jpeg"), /Cannot read image dimensions/);
  }
  for (const marker of [0xd9, 0xda]) {
    jpeg[3] = marker;
    assert.throws(() => imageDimensions(jpeg, "image/jpeg"), /Cannot read image dimensions/);
  }
});

test("atomic batch errors identify unsupported, oversized, and undecodable files", async () => {
  const png = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=", "base64");
  const oversized = Buffer.from(png); oversized.writeUInt32BE(4001,16); oversized.writeUInt32BE(4000,20);
  const previous = globalThis.createImageBitmap;
  globalThis.createImageBitmap = async () => { throw new Error("Cannot decode image."); };
  try {
    for (const [name,bytes,reason] of [
      ["wrong.gif", Buffer.from("GIF89a"), "PNG"],
      ["truncated.png", png.subarray(0,20), "dimensions"],
      ["huge.png", oversized, "16 megapixels"],
      ["broken.png", png, "Cannot decode"],
    ] as const) {
      await assert.rejects(() => prepareImageBatch([], [new File([bytes],name)]), (error: Error) => error.message.includes(name) && error.message.includes(reason));
    }
  } finally { globalThis.createImageBitmap = previous; }
});
