import test from "node:test";
import assert from "node:assert/strict";

import { attachWebglAddon } from "../src/terminalWebgl.ts";

test("attachWebglAddon disposes the addon when WebGL context is lost", () => {
  let contextLossHandler: (() => void) | undefined;
  let loaded = false;
  let disposed = 0;

  const addon = {
    onContextLoss(handler: () => void) {
      contextLossHandler = handler;
      return { dispose() {} };
    },
    dispose() {
      disposed += 1;
    },
  };

  attachWebglAddon(
    {
      loadAddon(candidate) {
        assert.equal(candidate, addon);
        loaded = true;
      },
    },
    () => addon,
  );

  assert.equal(loaded, true);
  assert.equal(disposed, 0);
  assert.ok(contextLossHandler, "expected onContextLoss handler to be registered");

  contextLossHandler();
  assert.equal(disposed, 1);
});

test("attachWebglAddon tolerates addon construction or load failures", () => {
  assert.doesNotThrow(() => {
    attachWebglAddon(
      {
        loadAddon() {
          throw new Error("webgl unavailable");
        },
      },
      () => ({
        onContextLoss() {
          return { dispose() {} };
        },
        dispose() {},
      }),
    );
  });
});
