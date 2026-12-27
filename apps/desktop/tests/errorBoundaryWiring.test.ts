import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const mainSource = readFileSync(new URL("../src/main.tsx", import.meta.url), "utf8");
const electronMainSource = readFileSync(new URL("../electron/main.ts", import.meta.url), "utf8");
const recoveryDocumentSource = readFileSync(new URL("../electron/rendererRecoveryDocument.ts", import.meta.url), "utf8");
const boundarySource = readFileSync(
  new URL("../src/components/ErrorBoundary.tsx", import.meta.url),
  "utf8",
);

test("main.tsx wraps App in ErrorBoundary so a render exception doesn't blank the whole window", () => {
  assert.match(mainSource, /<ErrorBoundary>\s*<App\s*\/>\s*<\/ErrorBoundary>/);
});

test("ErrorBoundary implements getDerivedStateFromError and componentDidCatch", () => {
  assert.match(boundarySource, /static getDerivedStateFromError/);
  assert.match(boundarySource, /componentDidCatch/);
});

test("React overrides default caught error logging with a fixed event", () => {
  assert.match(mainSource, /createRoot\([^;]*onCaughtError:\s*\(\) => console\.error\("\[ErrorBoundary\] caught render exception"\)/);
  const handler = boundarySource.slice(boundarySource.indexOf("componentDidCatch("), boundarySource.indexOf("componentWillUnmount("));
  assert.match(handler, /formatBoundaryError\(error, errorInfo\)/);
  assert.doesNotMatch(handler, /console\./);
  assert.match(boundarySource, /clipboard\.writeText\(boundaryErrorText\(caught\)\)/);
});

test("ErrorBoundary formats the caught error via the shared pure formatter", () => {
  assert.match(boundarySource, /formatBoundaryError/);
});

test("Electron main registers renderer load, process, and console diagnostics", () => {
  assert.match(electronMainSource, /webContents\.on\("did-fail-load"/);
  assert.match(electronMainSource, /webContents\.on\("render-process-gone"/);
  assert.match(electronMainSource, /webContents\.on\("console-message"/);
  assert.match(electronMainSource, /rendererOrigin/);
  assert.match(electronMainSource, /sanitizeRendererDiagnosticMessage/);
});

test("Electron console diagnostics never log the renderer message payload", () => {
  const start = electronMainSource.indexOf('webContents.on("console-message"');
  const end = electronMainSource.indexOf("\n  });", start);
  const handler = electronMainSource.slice(start, end);

  assert.notEqual(start, -1);
  assert.notEqual(end, -1);
  assert.match(handler, /rendererConsoleDiagnostic\(rendererConsoleLevel\(severity\), sourceId, lineNumber\)/);
  assert.doesNotMatch(handler, /\bmessage\s*:/);
  assert.doesNotMatch(handler, /sanitizeRendererDiagnosticMessage\([^)]*message/);
});

test("Electron console diagnostics use the event-object API", () => {
  const start = electronMainSource.indexOf('webContents.on("console-message"');
  const end = electronMainSource.indexOf("\n  });", start);
  const handler = electronMainSource.slice(start, end);

  assert.match(handler, /\(\{\s*level:\s*severity,\s*sourceId,\s*lineNumber\s*\}\)/);
  assert.match(handler, /rendererConsoleLevel\(severity\)/);
  assert.doesNotMatch(handler, /details\.level|details\.sourceId|details\.lineNumber/);
  assert.doesNotMatch(handler, /_event, level, _message, line, sourceId/);
});

test("Electron main preserves the app URL for its local recovery retry", () => {
  assert.match(electronMainSource, /const originalUrl = process\.env\.VITE_DEV_SERVER_URL/);
  assert.match(electronMainSource, /pathToFileURL\(path\.join\(__dirname, "\.\.", "dist", "index\.html"\)\)/);
  assert.match(electronMainSource, /configureExternalLinks\(mainWindow\.webContents, shell\.openExternal, process\.env\.VITE_DEV_SERVER_URL, originalUrl\)/);
  assert.match(electronMainSource, /const recoveryUrl = recoveryDocumentUrl\(originalUrl\)/);
  assert.equal((recoveryDocumentSource.match(/<button/g) ?? []).length, 1);
  assert.match(recoveryDocumentSource, /location\.replace\(originalUrl\)/);
  assert.match(recoveryDocumentSource, /JSON\.stringify\(originalUrl\)/);
  assert.doesNotMatch(recoveryDocumentSource, /location\.reload\(\)/);
  assert.doesNotMatch(recoveryDocumentSource, /<script[^>]+src=|<link[^>]+href=/);
  assert.match(electronMainSource, /loadRecoveryDocument/);
});

test("Electron main resets recovery state around original-document navigation", () => {
  assert.match(electronMainSource, /createRecoveryDocumentGuard\(originalUrl\)/);
  assert.match(electronMainSource, /webContents\.on\("did-start-navigation"/);
  assert.match(electronMainSource, /webContents\.on\("did-finish-load"/);
  assert.match(electronMainSource, /beginOriginalDocumentNavigation/);
  assert.match(electronMainSource, /finishOriginalDocumentLoad/);
});
