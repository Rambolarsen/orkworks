import assert from 'node:assert/strict';
import test from 'node:test';
import { observeReplayGrid } from './fixtures/replayGridDiagnostics.mjs';

function makeFixture() {
  let onResize;
  let firstLine = 'private terminal text';
  const handle = {
    terminal: {
      cols: 80, rows: 24,
      buffer: { active: { getLine: () => ({ translateToString: () => firstLine }) } },
      onResize: listener => { onResize = listener; return { dispose: () => { onResize = undefined; } }; },
    },
    ws: { readyState: 1 }, wrapper: { style: { visibility: 'visible', display: '' } },
    terminalHost: { isConnected: true }, recordedReplayGrid: false,
    disposed: false, unavailable: false, releaseWebgl: () => {},
  };
  const fixture = { runtime: () => handle };
  return { fixture, handle, resize: () => onResize?.(), line: text => { firstLine = text; } };
}

test('replay diagnostics distinguish grid, line, replay and promotion state without terminal text', () => {
  const { fixture, handle, resize, line } = makeFixture();
  const trace = observeReplayGrid(fixture);
  fixture.promote = () => {};
  handle.releaseWebgl = () => {};
  trace.mark('promotion-held');
  handle.ws.readyState = 3;
  handle.unavailable = true;
  trace.mark('replay-fetch');
  handle.recordedReplayGrid = true;
  handle.terminal.cols = 40;
  handle.terminal.rows = 12;
  resize();
  line('recorded replay');
  handle.terminal.cols = 80;
  resize();
  const { events, final } = trace.report();
  assert.deepEqual(events.map(e => e.stage), ['before-hold', 'promotion-held', 'replay-fetch', 'resize', 'resize']);
  assert.equal(events[0].promotionHeld, false);
  assert.equal(events[1].promotionHeld, true);
  assert.equal(events[1].releaseChanged, true);
  assert.equal(events[2].socketState, 3);
  assert.equal(events[2].recordedReplayGrid, false);
  assert.deepEqual([events[3].cols, events[3].rows], [40, 12]);
  assert.equal(events[3].recordedReplayGrid, true);
  assert.equal(events[3].firstLineMatches, false);
  assert.deepEqual([final.cols, final.rows], [80, 12]);
  assert.equal(final.firstLineMatches, true);
  assert.equal(final.sameRuntime, true);
  assert.equal(JSON.stringify(trace.report()).includes('private terminal text'), false);
  assert.equal(JSON.stringify(trace.report()).includes('recorded replay'), false);
  trace.dispose();
  resize();
  assert.equal(trace.report().events.length, 5);
});

test('replay diagnostics retain bounded recent events and report runtime replacement', () => {
  const { fixture, handle, resize } = makeFixture();
  const trace = observeReplayGrid(fixture);
  for (let i = 0; i < 40; i++) {
    handle.terminal.cols = i + 40;
    resize();
  }
  fixture.runtime = () => undefined;
  const { events, final, droppedEvents } = trace.report();
  assert.equal(events.length, 16);
  assert.equal(droppedEvents, 25);
  assert.equal(events.at(-1).cols, 79);
  assert.equal(final.sameRuntime, false);
  assert.equal(final.cols, null);
  assert.equal(final.firstLineMatches, false);
  trace.dispose();
});
