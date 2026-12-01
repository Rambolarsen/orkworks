export interface PollScheduler {
  set(callback: () => void, delayMs: number): unknown;
  clear(handle: unknown): void;
}

export const browserScheduler: PollScheduler = {
  set: (callback, delayMs) => window.setTimeout(callback, delayMs),
  clear: (handle) => window.clearTimeout(handle as number),
};

export function startSessionPolling(
  refresh: () => Promise<unknown>,
  delayMs = 2_000,
  scheduler: PollScheduler = browserScheduler,
  initialRefresh?: Promise<unknown>,
): () => void {
  let stopped = false;
  let timer: unknown;

  async function poll(pendingRefresh?: Promise<unknown>): Promise<void> {
    try {
      await (pendingRefresh ?? refresh());
    } catch {
      // Background refresh failures remain silent; retry on the next cycle.
    }
    if (!stopped) {
      timer = scheduler.set(() => void poll(), delayMs);
    }
  }

  void poll(initialRefresh);
  return () => {
    stopped = true;
    if (timer !== undefined) scheduler.clear(timer);
  };
}

export interface AbortablePoller {
  trigger(): void;
  stop(): void;
}

export function startAbortablePolling(
  refresh: (signal: AbortSignal) => Promise<unknown>,
  delayMs = 5_000,
  timeoutMs = 10_000,
  scheduler: PollScheduler = browserScheduler,
): AbortablePoller {
  let stopped = false;
  let inFlight = false;
  let rerunRequested = false;
  let nextTimer: unknown;
  let timeoutTimer: unknown;
  let activeController: AbortController | null = null;

  function clearNextTimer(): void {
    if (nextTimer !== undefined) {
      scheduler.clear(nextTimer);
      nextTimer = undefined;
    }
  }

  function clearTimeoutTimer(): void {
    if (timeoutTimer !== undefined) {
      scheduler.clear(timeoutTimer);
      timeoutTimer = undefined;
    }
  }

  async function run(): Promise<void> {
    if (stopped || inFlight) return;
    clearNextTimer();
    inFlight = true;
    rerunRequested = false;
    const controller = new AbortController();
    activeController = controller;
    if (timeoutMs > 0) {
      timeoutTimer = scheduler.set(() => controller.abort(), timeoutMs);
    }
    try {
      await refresh(controller.signal);
    } catch {
      // Background refresh failures remain silent; retry on the next cycle.
    } finally {
      clearTimeoutTimer();
      if (activeController === controller) {
        activeController = null;
      }
      inFlight = false;
    }
    if (stopped) return;
    if (rerunRequested) {
      rerunRequested = false;
      void run();
      return;
    }
    nextTimer = scheduler.set(() => {
      nextTimer = undefined;
      void run();
    }, delayMs);
  }

  void run();

  return {
    trigger() {
      if (stopped) return;
      if (inFlight) {
        rerunRequested = true;
        return;
      }
      clearNextTimer();
      void run();
    },
    stop() {
      stopped = true;
      rerunRequested = false;
      clearNextTimer();
      clearTimeoutTimer();
      activeController?.abort();
      activeController = null;
    },
  };
}
