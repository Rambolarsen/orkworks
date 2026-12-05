// Runs in the synthetic Electron fixture via function serialization. Keep
// records bounded and scalar: never record terminal text, IDs or request URLs.
export function observeReplayGrid(fixture) {
  const original = fixture.runtime();
  const originalRelease = original.releaseWebgl;
  const started = performance.now();
  const events = [];
  let droppedEvents = 0;
  const snapshot = stage => {
    const handle = fixture.runtime();
    const terminal = handle?.terminal;
    return {
      stage, elapsedMs: Math.round(performance.now() - started),
      sameRuntime: handle === original,
      cols: terminal?.cols ?? null, rows: terminal?.rows ?? null,
      firstLineMatches: terminal?.buffer.active.getLine(0)?.translateToString(true) === 'recorded replay',
      recordedReplayGrid: handle?.recordedReplayGrid ?? null,
      socketState: handle?.ws.readyState ?? null,
      disposed: handle?.disposed ?? null, unavailable: handle?.unavailable ?? null,
      visible: handle?.wrapper.style.visibility === 'visible' && handle?.wrapper.style.display !== 'none',
      hostConnected: handle?.terminalHost.isConnected ?? false,
      releaseOwned: typeof handle?.releaseWebgl === 'function',
      releaseChanged: !!handle && handle.releaseWebgl !== originalRelease,
      promotionHeld: typeof fixture.promote === 'function',
    };
  };
  const mark = stage => {
    if (events.length === 16) { events.shift(); droppedEvents++; }
    events.push(snapshot(stage));
  };
  const subscription = original.terminal.onResize(() => mark('resize'));
  mark('before-hold');
  return {
    mark,
    report: () => ({ events, droppedEvents, final: snapshot('timeout') }),
    dispose: () => subscription.dispose(),
  };
}
