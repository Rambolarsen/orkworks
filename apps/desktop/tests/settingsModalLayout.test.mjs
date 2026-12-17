import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const TOLERANCE_PX = 2;

function assertApprox(actual, expected, label) {
  assert.ok(
    Math.abs(actual - expected) <= TOLERANCE_PX,
    `${label}: expected ${expected}±${TOLERANCE_PX}, got ${actual}`,
  );
}

if (process.versions.electron) {
  const { app, BrowserWindow } = await import("electron");
  app.disableHardwareAcceleration();
  app.whenReady().then(async () => {
    const win = new BrowserWindow({
      width: 1000,
      height: 720,
      useContentSize: true,
      enableLargerThanScreen: true,
      show: false,
    });
    try {
      const css = readFileSync(new URL("../src/styles/tokens.css", import.meta.url), "utf8")
        + readFileSync(new URL("../src/App.css", import.meta.url), "utf8");
      const html = `<!doctype html><html><head><style>${css}</style></head><body>
        <dialog open class="modal-backdrop settings-backdrop">
          <section class="settings-modal">
            <header class="settings-modal-header">
              <div>
                <h2>Settings</h2>
                <p>Each section saves or applies its own changes.</p>
              </div>
              <button class="settings-icon-button" type="button" aria-label="Close settings">×</button>
            </header>
            <div class="settings-body">
              <nav class="settings-nav" aria-label="Settings sections">
                <button type="button" class="settings-nav-button settings-nav-button--active">Coding tools</button>
                <button type="button" class="settings-nav-button">Model providers</button>
                <button type="button" class="settings-nav-button">Recommendations</button>
                <button type="button" class="settings-nav-button">Appearance</button>
                <button type="button" class="settings-nav-button">Hotkeys</button>
                <button type="button" class="settings-nav-button">Session retention</button>
                <button type="button" class="settings-nav-button">Notifications</button>
                <button type="button" class="settings-nav-button">Updates</button>
                <button type="button" class="settings-nav-button">Debug &amp; diagnostics</button>
              </nav>
              <div class="settings-content">
                <div class="settings-section">
                  <div style="height: 1600px; min-width: 0;">Tall settings content</div>
                </div>
              </div>
            </div>
          </section>
        </dialog>
      </body></html>`;
      await win.loadURL("data:text/html;charset=utf-8," + encodeURIComponent(html));

      async function measureAt(width, height) {
        win.setContentSize(width, height);
        return await win.webContents.executeJavaScript(`new Promise((resolve, reject) => {
          const deadline = Date.now() + 3000;
          let timer = null;
          let settled = false;
          function cleanup() {
            window.removeEventListener("resize", check);
            if (timer !== null) clearTimeout(timer);
          }
          function check() {
            if (settled) return;
            if (window.innerWidth === ${width} && window.innerHeight === ${height}) {
              settled = true;
              cleanup();
              requestAnimationFrame(() => requestAnimationFrame(() => {
                const modal = document.querySelector(".settings-modal");
                const body = document.querySelector(".settings-body");
                const nav = document.querySelector(".settings-nav");
                const content = document.querySelector(".settings-content");
                const modalRect = modal.getBoundingClientRect();
                const navRect = nav.getBoundingClientRect();
                const contentRect = content.getBoundingClientRect();
                resolve({
                  viewportWidth: window.innerWidth,
                  viewportHeight: window.innerHeight,
                  modalTop: modalRect.top,
                  modalBottom: modalRect.bottom,
                  modalWidth: modalRect.width,
                  modalHeight: modalRect.height,
                  modalClientWidth: modal.clientWidth,
                  bodyDirection: getComputedStyle(body).flexDirection,
                  navDirection: getComputedStyle(nav).flexDirection,
                  navWidth: navRect.width,
                  navHeight: navRect.height,
                  contentWidth: contentRect.width,
                  contentClientWidth: content.clientWidth,
                  contentScrollWidth: content.scrollWidth,
                  contentClientHeight: content.clientHeight,
                  contentScrollHeight: content.scrollHeight,
                });
              }));
              return;
            }
            if (Date.now() > deadline) {
              settled = true;
              cleanup();
              reject(new Error("Viewport did not reach ${width}x${height}; actual " + window.innerWidth + "x" + window.innerHeight));
              return;
            }
            if (timer !== null) clearTimeout(timer);
            timer = setTimeout(check, 20);
          }
          window.addEventListener("resize", check);
          check();
        })`);
      }

      const narrow = await measureAt(560, 500);
      assert.equal(narrow.viewportWidth, 560);
      assert.equal(narrow.viewportHeight, 500);
      assert.equal(narrow.bodyDirection, "column", "narrow viewport stacks settings body vertically");
      assert.equal(narrow.navDirection, "row", "narrow viewport renders nav as horizontal strip");
      assertApprox(narrow.modalTop, 48, "narrow modal top");
      assertApprox(narrow.modalWidth, 536, "narrow modal width (100vw - 24px)");
      assertApprox(narrow.modalHeight, 436, "narrow modal height (100vh - 64px)");
      assert.ok(narrow.modalBottom <= 500 + TOLERANCE_PX, "narrow modal stays within viewport");
      assertApprox(narrow.navWidth, narrow.modalClientWidth, "narrow nav spans modal width without overflow");
      assert.ok(narrow.contentScrollHeight > narrow.contentClientHeight, "narrow content scrolls vertically");
      assert.ok(narrow.contentScrollWidth <= narrow.contentClientWidth + 1, "narrow content does not overflow horizontally");

      const medium = await measureAt(1000, 720);
      assert.equal(medium.viewportWidth, 1000);
      assert.equal(medium.viewportHeight, 720);
      assert.equal(medium.bodyDirection, "row", "medium viewport renders sidebar beside content");
      assert.equal(medium.navDirection, "column", "medium viewport renders vertical nav");
      assertApprox(medium.modalTop, 48, "medium modal top");
      assertApprox(medium.modalWidth, 720, "medium modal width (72vw)");
      assertApprox(medium.modalHeight, 547.2, "medium modal height (76vh)");
      assertApprox(medium.navWidth, 168, "medium nav width clamps at 168px floor");
      assert.ok(medium.contentScrollHeight > medium.contentClientHeight, "medium content scrolls vertically");
      assert.ok(medium.contentScrollWidth <= medium.contentClientWidth + 1, "medium content does not overflow horizontally");

      const wide = await measureAt(1440, 900);
      assert.equal(wide.viewportWidth, 1440);
      assert.equal(wide.viewportHeight, 900);
      assert.equal(wide.bodyDirection, "row", "wide viewport renders sidebar beside content");
      assert.equal(wide.navDirection, "column", "wide viewport renders vertical nav");
      assertApprox(wide.modalTop, 48, "wide modal top");
      assertApprox(wide.modalWidth, 960, "wide modal width caps at 960px");
      assertApprox(wide.modalHeight, 684, "wide modal height (76vh)");
      assert.ok(wide.modalWidth > medium.modalWidth, "modal grows wider on larger windows");
      assert.ok(wide.modalHeight > medium.modalHeight, "modal grows taller on larger windows");
      assert.ok(wide.navWidth > medium.navWidth && wide.navWidth <= 220 + TOLERANCE_PX, "sidebar scales proportionally up to 220px");
      assert.ok(wide.modalBottom <= 900 + TOLERANCE_PX, "wide modal stays within viewport");
      assert.ok(wide.contentScrollHeight > wide.contentClientHeight, "wide content scrolls vertically");
      assert.ok(wide.contentScrollWidth <= wide.contentClientWidth + 1, "wide content does not overflow horizontally");

      const short = await measureAt(1000, 480);
      assert.equal(short.viewportWidth, 1000);
      assert.equal(short.viewportHeight, 480);
      assertApprox(short.modalTop, 48, "short viewport modal top");
      assertApprox(short.modalHeight, 408, "short viewport modal height clamps to 100vh - 72px");
      assert.ok(short.modalBottom <= 480 + TOLERANCE_PX, "short viewport modal stays within viewport");
      assert.ok(short.contentScrollHeight > short.contentClientHeight, "short viewport content scrolls vertically");

      console.log("Settings modal responsive layout checks passed");
    } finally {
      win.destroy();
    }
    app.quit();
  }).catch((error) => {
    console.error(error);
    app.exit(1);
  });
} else {
  const { default: test } = await import("node:test");
  const { spawnSync } = await import("node:child_process");
  const { createRequire } = await import("node:module");
  test("Settings modal scales across narrow, medium, wide, and short viewports", () => {
    const electron = createRequire(import.meta.url)("electron");
    const env = { ...process.env };
    delete env.ELECTRON_RUN_AS_NODE;
    const args = [fileURLToPath(import.meta.url)];
    // This child loads only the local test fixture; Linux CI restricts sandbox namespaces.
    if (process.platform === "linux") args.unshift("--no-sandbox");
    const headlessLinux = process.platform === "linux" && !env.DISPLAY;
    if (headlessLinux) args.unshift("-a", "-s", "-screen 0 1600x1000x24", electron);
    const result = spawnSync(headlessLinux ? "xvfb-run" : electron, args, {
      env,
      encoding: "utf8",
      timeout: 30000,
      windowsHide: true,
    });
    assert.ifError(result.error);
    assert.equal(result.status, 0, result.stdout + result.stderr);
  });
}
