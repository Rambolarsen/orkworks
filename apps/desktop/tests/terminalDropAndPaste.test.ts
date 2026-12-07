import test from "node:test";
import assert from "node:assert/strict";
import {
  basenameFromPath,
  canDeliverLivePaste,
  classifyTerminalDrop,
  classifyTerminalPaste,
  encodeLiveImages,
  endLiveImageAttach,
  formatTerminalPaths,
  isLiveImageAttachBusy,
  tryBeginLiveImageAttach,
} from "../src/terminalDropAndPaste.ts";

// Valid 2x2 PNG bytes (PNG signature + IHDR).
const VALID_PNG_BYTES = new Uint8Array([
  137, 80, 78, 71, 13, 10, 26, 10,
  0, 0, 0, 13, 73, 72, 68, 82,
  0, 0, 0, 2, 0, 0, 0, 2, 8, 6, 0, 0, 0,
  114, 182, 13, 36,
]);

test("formatTerminalPaths handles POSIX quoting, metacharacters, non-ASCII, and control char rejection", () => {
  assert.equal(
    formatTerminalPaths(["/Users/alice/.orkworks/session-images/1111/live-a.png"], "darwin"),
    "/Users/alice/.orkworks/session-images/1111/live-a.png ",
  );

  assert.equal(
    formatTerminalPaths(
      [
        "/Users/alice/Desktop/Screenshot 2026 café.png",
        "/tmp/it's $(whoami) `id`.png",
      ],
      "darwin",
    ),
    "'/Users/alice/Desktop/Screenshot 2026 café.png' '/tmp/it'\\''s $(whoami) `id`.png' ",
  );

  assert.equal(formatTerminalPaths(["~/foo.png", "-flag.png"], "linux"), "'~/foo.png' '-flag.png' ");

  for (const bad of ["/tmp/a\nb.png", "/tmp/a\rb.png", "/tmp/a\x1bb.png", "/tmp/a\0b.png"]) {
    assert.throws(() => formatTerminalPaths([bad], "darwin"), /control characters/);
  }
});

test("formatTerminalPaths handles Windows quoting and rejects control chars and quotes", () => {
  assert.equal(formatTerminalPaths(["C:\\Users\\alice\\img.png"], "win32"), "C:\\Users\\alice\\img.png ");
  assert.equal(
    formatTerminalPaths(["C:\\Users\\alice\\My Screenshot%201.png", "C:\\tmp\\a.png"], "win32"),
    '"C:\\Users\\alice\\My Screenshot%201.png" C:\\tmp\\a.png ',
  );
  assert.throws(() => formatTerminalPaths(['C:\\tmp\\bad"name.png'], "win32"), /quote characters/);
  assert.throws(() => formatTerminalPaths(["C:\\tmp\\bad\r\nname.png"], "win32"), /control characters/);
});

test("classifyTerminalPaste preserves plain text, rich-app text+image, Finder file copy, and screenshots", () => {
  const screenshot = new File([VALID_PNG_BYTES], "image.png", { type: "image/png" });
  const localFile = new File([VALID_PNG_BYTES], "Screenshot 1.png", { type: "image/png" });
  const pathMap = new Map<File, string>([[localFile, "/Users/alice/Desktop/Screenshot 1.png"]]);
  const getPath = (file: File) => pathMap.get(file) ?? "";

  // 1. Plain text only -> passthrough.
  assert.deepEqual(
    classifyTerminalPaste({ items: [], getData: () => "hello world" }, getPath),
    { kind: "passthrough" },
  );

  // 2. Rich-app copy (e.g. Excel/Slack: text/plain + in-memory image preview) -> text wins!
  assert.deepEqual(
    classifyTerminalPaste(
      {
        items: [{ kind: "file", getAsFile: () => screenshot }],
        getData: (type) => (type === "text/plain" ? "cell1\tcell2" : ""),
      },
      getPath,
    ),
    { kind: "passthrough" },
  );

  // 3. Finder Cmd+C on local file (text/plain equals basename + local File) -> local-paths!
  assert.deepEqual(
    classifyTerminalPaste(
      {
        items: [{ kind: "file", getAsFile: () => localFile }],
        getData: (type) => (type === "text/plain" ? "Screenshot 1.png" : ""),
      },
      getPath,
    ),
    { kind: "local-paths", paths: ["/Users/alice/Desktop/Screenshot 1.png"] },
  );

  // 4. Screenshot clipboard (no text/plain + in-memory PNG) -> image-files!
  const shotResult = classifyTerminalPaste(
    {
      items: [{ kind: "file", getAsFile: () => screenshot }],
      getData: () => "",
    },
    getPath,
  );
  assert.equal(shotResult.kind, "image-files");
  if (shotResult.kind === "image-files") {
    assert.deepEqual(shotResult.files, [screenshot]);
  }
});

test("classifyTerminalDrop handles local files, non-local images, mixed drops, and URL-only drops", () => {
  const localPdf = new File([new Uint8Array([1, 2, 3])], "notes.pdf", { type: "application/pdf" });
  const localImg = new File([VALID_PNG_BYTES], "diagram.png", { type: "image/png" });
  const browserImg = new File([VALID_PNG_BYTES], "web.png", { type: "image/png" });
  const browserHtml = new File([new Uint8Array([60, 104])], "snippet.html", { type: "text/html" });
  const paths = new Map<File, string>([
    [localPdf, "/Users/alice/notes.pdf"],
    [localImg, "/Users/alice/diagram.png"],
  ]);
  const getPath = (file: File) => paths.get(file) ?? "";

  assert.deepEqual(classifyTerminalDrop([localPdf, localImg], getPath), {
    kind: "local-paths",
    paths: ["/Users/alice/notes.pdf", "/Users/alice/diagram.png"],
  });

  const nonLocalImg = classifyTerminalDrop([browserImg], getPath);
  assert.equal(nonLocalImg.kind, "image-files");

  const mixed = classifyTerminalDrop([localImg, browserImg], getPath);
  assert.equal(mixed.kind, "error");

  const unsupported = classifyTerminalDrop([browserHtml], getPath);
  assert.equal(unsupported.kind, "error");

  const empty = classifyTerminalDrop([], getPath);
  assert.equal(empty.kind, "error");

  assert.equal(basenameFromPath("C:\\Users\\alice\\photo.png"), "photo.png");
  assert.equal(basenameFromPath("/Users/alice/dir/"), "dir");
});

test("encodeLiveImages validates magic bytes, headers, dimensions, and encodes base64 without thumbnails", async () => {
  const shot = new File([VALID_PNG_BYTES], "", { type: "image/png" });
  let decodedCount = 0;
  const encoded = await encodeLiveImages([shot], {
    verifyDecode: async () => {
      decodedCount += 1;
    },
  });
  assert.equal(decodedCount, 1);
  assert.equal(encoded.length, 1);
  assert.equal(encoded[0].name, "clipboard-image-1.png");
  assert.equal(encoded[0].mimeType, "image/png");
  assert.deepEqual(new Uint8Array(Buffer.from(encoded[0].dataBase64, "base64")), VALID_PNG_BYTES);

  const corrupt = new File([new Uint8Array([1, 2, 3, 4])], "bad.png", { type: "image/png" });
  await assert.rejects(() => encodeLiveImages([corrupt]), /PNG, JPEG, or WebP/);
});

test("canDeliverLivePaste fences out unmounted, hidden, switched, and non-interactive terminals", () => {
  const base = {
    mounted: true,
    activeSessionId: "s-1",
    capturedSessionId: "s-1",
    activeWorkspaceIdentity: "/ws/a",
    capturedWorkspaceIdentity: "/ws/a",
    starting: false,
    sameHandle: true,
    disposed: false,
    ended: false,
    unavailable: false,
    disableStdin: false,
    wrapperConnected: true,
    wrapperVisible: true,
  };
  assert.equal(canDeliverLivePaste(base), true);
  assert.equal(canDeliverLivePaste({ ...base, mounted: false }), false);
  assert.equal(canDeliverLivePaste({ ...base, wrapperVisible: false }), false);
  assert.equal(canDeliverLivePaste({ ...base, wrapperConnected: false }), false);
  assert.equal(canDeliverLivePaste({ ...base, activeSessionId: null }), false);
  assert.equal(canDeliverLivePaste({ ...base, activeSessionId: "s-2" }), false);
  assert.equal(canDeliverLivePaste({ ...base, activeWorkspaceIdentity: "/ws/b" }), false);
  assert.equal(canDeliverLivePaste({ ...base, starting: true }), false);
  assert.equal(canDeliverLivePaste({ ...base, ended: true }), false);
  assert.equal(canDeliverLivePaste({ ...base, disableStdin: true }), false);
  assert.equal(canDeliverLivePaste({ ...base, sameHandle: false }), false);
});

test("tryBeginLiveImageAttach serializes per session without blocking other sessions", () => {
  assert.equal(tryBeginLiveImageAttach(""), false);
  assert.equal(tryBeginLiveImageAttach("session-a"), true);
  assert.equal(isLiveImageAttachBusy("session-a"), true);
  assert.equal(tryBeginLiveImageAttach("session-a"), false);
  assert.equal(tryBeginLiveImageAttach("session-b"), true);
  endLiveImageAttach("session-a");
  assert.equal(isLiveImageAttachBusy("session-a"), false);
  assert.equal(tryBeginLiveImageAttach("session-a"), true);
  endLiveImageAttach("session-a");
  endLiveImageAttach("session-b");
});
