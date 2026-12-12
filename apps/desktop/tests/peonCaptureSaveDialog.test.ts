import assert from "node:assert/strict";
import test from "node:test";
import type { BrowserWindow } from "electron";
import { choosePeonCaptureSavePath } from "../electron/peonCaptureSaveDialog.ts";

test("the native Save chooser is window-bound and returns only a confirmed path", async () => {
  const window = {} as BrowserWindow;
  const destination = "/synthetic/capture.json";
  for (const canceled of [true, false]) {
    const path = await choosePeonCaptureSavePath(window, {
      async showSaveDialog(owner, options) {
        assert.equal(owner, window);
        assert.equal(options.title, "Export exact capture");
        assert.equal(options.buttonLabel, "Export");
        assert.deepEqual(options.filters, [{ name: "JSON", extensions: ["json"] }]);
        assert.match(options.message ?? "", /interrupted save can leave a temporary copy/);
        assert.equal(options.defaultPath, undefined);
        return { canceled, filePath: destination };
      },
    });
    assert.equal(path, canceled ? null : destination);
  }
});
