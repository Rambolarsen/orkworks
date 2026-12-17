import {
  parseTaskmasterModels,
  taskmasterAdviceRequest,
  taskmasterRequest,
  TaskmasterHttpError,
  type AdviceResource,
} from './taskmasterSettings.ts';

export type TaskmasterAcceptOptions = {
  sessionId?: string;
  prompt?: string;
  packetRevision?: number;
  evidenceFingerprint?: string;
  idempotencyKey?: string;
};

export type TaskmasterIpcDependencies = {
  handle(name: string, handler: (event: unknown, ...args: unknown[]) => Promise<unknown>): void;
  withReady<T>(operation: (port: number, token: string, signal: AbortSignal) => Promise<T>): Promise<T>;
  workspaceIdentity(): string | null;
  getGeneration(): number;
  getReadiness(): Promise<number>;
  getToken(): string;
  setKnowledgeUpdatesEnabled(enabled: boolean): void;
  getKnowledgeUpdateStatus(): unknown;
  refreshKnowledge(): void;
  enqueueSettingsWrite<T>(operation: () => Promise<T>): Promise<T>;
  fetcher?: (url: string, init?: RequestInit) => Promise<Response>;
};

const HEX_SHA256_PATTERN = /^[0-9a-f]{64}$/i;
// Reject whitespace and ASCII control characters without duplicating \t\n\v\f\r between \s and \x00-\x1f.
const INVALID_IDEMPOTENCY_KEY_CHAR_PATTERN = /[\s\x00-\x08\x0e-\x1f\x7f]/;
const BRAIN_CONCEPT_ID_PATTERN = /^[a-z0-9-]+$/;

function normalizeBrainFocusRequest(value: unknown): { snapshotId: string; conceptId: string } {
  if (!value || typeof value !== 'object' || Array.isArray(value)) {
    throw new Error('Invalid Brain analysis focus request');
  }
  const input = value as Record<string, unknown>;
  const { snapshotId, conceptId } = input;
  if (
    typeof snapshotId !== 'string'
    || snapshotId.length === 0
    || snapshotId.length > 128
    || snapshotId.trim() !== snapshotId
    || INVALID_IDEMPOTENCY_KEY_CHAR_PATTERN.test(snapshotId)
  ) {
    throw new Error('Invalid Brain analysis focus snapshot');
  }
  if (
    typeof conceptId !== 'string'
    || conceptId.length === 0
    || conceptId.length > 64
    || !BRAIN_CONCEPT_ID_PATTERN.test(conceptId)
  ) {
    throw new Error('Invalid Brain analysis focus concept');
  }
  return { snapshotId, conceptId };
}

function parseOptionalNonEmptyString(value: unknown, errorMessage: string): string | undefined {
  if (value === undefined) return undefined;
  if (typeof value !== 'string' || !value) throw new Error(errorMessage);
  return value;
}

function parseOptionalString(value: unknown, errorMessage: string): string | undefined {
  if (value === undefined) return undefined;
  if (typeof value !== 'string') throw new Error(errorMessage);
  return value;
}

function parseOptionalPositiveInt(value: unknown, errorMessage: string): number | undefined {
  if (value === undefined) return undefined;
  if (!Number.isInteger(value) || (value as number) <= 0) throw new Error(errorMessage);
  return value as number;
}

function parseOptionalEvidenceFingerprint(value: unknown): string | undefined {
  if (value === undefined) return undefined;
  if (typeof value !== 'string' || !HEX_SHA256_PATTERN.test(value)) {
    throw new Error('Invalid completion packet evidence fingerprint.');
  }
  return value;
}

function parseOptionalIdempotencyKey(value: unknown): string | undefined {
  if (value === undefined) return undefined;
  if (
    typeof value !== 'string'
    || value.length === 0
    || value.length > 128
    || INVALID_IDEMPOTENCY_KEY_CHAR_PATTERN.test(value)
  ) {
    throw new Error('Invalid completion packet idempotency key.');
  }
  return value;
}

export function normalizeRecommendationAcceptOptions(value: unknown): TaskmasterAcceptOptions {
  if (!value || typeof value !== 'object' || Array.isArray(value)) {
    throw new Error('Invalid recommendation handoff.');
  }
  const input = value as Record<string, unknown>;
  const sessionId = parseOptionalNonEmptyString(input.sessionId, 'Invalid recommendation handoff session.');
  const prompt = parseOptionalString(input.prompt, 'Invalid recommendation handoff prompt.');
  const packetRevision = parseOptionalPositiveInt(input.packetRevision, 'Invalid completion packet revision.');
  const evidenceFingerprint = parseOptionalEvidenceFingerprint(input.evidenceFingerprint);
  const idempotencyKey = parseOptionalIdempotencyKey(input.idempotencyKey);
  return {
    ...(sessionId === undefined ? {} : { sessionId }),
    ...(prompt === undefined ? {} : { prompt }),
    ...(packetRevision === undefined ? {} : { packetRevision }),
    ...(evidenceFingerprint === undefined ? {} : { evidenceFingerprint }),
    ...(idempotencyKey === undefined ? {} : { idempotencyKey }),
  };
}

/** Single main-process IPC owner for Taskmaster Brain analysis, advice (protocol v3), settings, and models. */
export function installTaskmasterIpc(deps: TaskmasterIpcDependencies): void {
  const id = (value: unknown): string => {
    if (typeof value !== 'string' || !value || value.length > 512) throw new Error('Invalid recommendation ID');
    return value;
  };
  const createWorkspaceGuard = (expectedWorkspace: unknown) => () => {
    if (typeof expectedWorkspace !== 'string' || !expectedWorkspace || expectedWorkspace !== deps.workspaceIdentity()) {
      throw new Error('Workspace changed; reload Recommendations');
    }
  };
  const adviceRequest = async (
    expectedWorkspace: unknown,
    resource: AdviceResource,
    payload?: unknown,
    recordId?: string,
    expectedBackend?: unknown,
  ) => {
    const current = createWorkspaceGuard(expectedWorkspace);
    current();
    return deps.withReady(async (port, token, signal) => {
      current();
      // An equality selector only: the supplied URL never becomes a fetch target.
      if (expectedBackend !== undefined && expectedBackend !== `http://127.0.0.1:${port}`) {
        throw new Error('Workspace changed; reload Recommendations');
      }
      let value: Record<string, unknown>;
      try {
        value = await taskmasterAdviceRequest(port, token, resource, {
          payload,
          recommendationId: recordId,
          fetcher: deps.fetcher,
          requestSignal: signal,
          assertCurrent: current,
        });
      } catch (error) {
        if (!(error instanceof TaskmasterHttpError)) throw error;
        // Custom Error properties do not survive ipcRenderer.invoke. Carry only
        // a fixed HTTP status, never a provider/model error message.
        value = { protocolVersion: 3, requestError: { status: error.status } };
      }
      current();
      return value;
    });
  };
  const backendAdviceRequest = (workspace: unknown, expectedBackend: unknown, resource: AdviceResource, recordId?: string) => {
    if (typeof expectedBackend !== 'string') throw new Error('Workspace changed; reload Recommendations');
    return adviceRequest(workspace, resource, undefined, recordId, expectedBackend);
  };
  const brainAnalysisRequest = async (
    expectedWorkspace: unknown,
    resource: 'brain-analysis' | 'run-brain-analysis' | 'cancel-brain-analysis',
  ) => {
    const current = createWorkspaceGuard(expectedWorkspace);
    current();
    return deps.withReady(async (port, token, signal) => {
      current();
      const value = await taskmasterRequest(port, token, resource, undefined, {
        fetcher: deps.fetcher,
        assertCurrent: current,
        requestSignal: signal,
      });
      current();
      return value;
    });
  };

  async function readTaskmasterSettings(payload?: unknown): Promise<Record<string, unknown>> {
    const generation = deps.getGeneration();
    const port = await deps.getReadiness();
    if (generation !== deps.getGeneration()) throw new Error('Workspace changed; reopen Recommendations settings');
    const result = await taskmasterRequest(port, deps.getToken(), 'settings', payload, { fetcher: deps.fetcher });
    if (generation !== deps.getGeneration()) throw new Error('Workspace changed; reopen Recommendations settings');
    const settings = result.settings as { automaticKnowledgeUpdates?: boolean } | undefined;
    deps.setKnowledgeUpdatesEnabled(settings?.automaticKnowledgeUpdates !== false);
    return { ...result, knowledgeUpdate: deps.getKnowledgeUpdateStatus() };
  }

  async function refreshTaskmasterModels(provider: unknown, ollamaBaseUrl?: unknown): Promise<{ id: string; displayName: string }[]> {
    if (provider !== 'codex' && provider !== 'ollama') {
      throw new Error('Taskmaster model refresh is unavailable for this provider');
    }
    if (ollamaBaseUrl !== undefined && typeof ollamaBaseUrl !== 'string') throw new Error('Invalid Ollama URL');
    const generation = deps.getGeneration();
    const port = await deps.getReadiness();
    if (generation !== deps.getGeneration()) throw new Error('Workspace changed; retry model discovery');
    const result = await taskmasterRequest(port, deps.getToken(), 'models', {
      provider,
      ...(ollamaBaseUrl === undefined ? {} : { ollamaBaseUrl }),
    }, { fetcher: deps.fetcher });
    if (generation !== deps.getGeneration()) throw new Error('Workspace changed; retry model discovery');
    return parseTaskmasterModels(result);
  }

  for (const [channel, resource] of [
    ['get-brain-analysis', 'brain-analysis'],
    ['run-brain-analysis', 'run-brain-analysis'],
    ['cancel-brain-analysis', 'cancel-brain-analysis'],
  ] as const) {
    deps.handle(channel, (_event, workspace) => brainAnalysisRequest(workspace, resource));
  }

  deps.handle('focus-brain-analysis', async (_event, workspace, request) => {
    const payload = normalizeBrainFocusRequest(request);
    const current = createWorkspaceGuard(workspace);
    current();
    return deps.withReady(async (port, token, signal) => {
      current();
      const value = await taskmasterRequest(port, token, 'focus-brain-analysis', payload, {
        fetcher: deps.fetcher,
        assertCurrent: current,
        requestSignal: signal,
      });
      current();
      return value;
    });
  });

  deps.handle('preview-brain-retention', async (_event, workspace, days) => {
    if (typeof days !== 'number' || !Number.isInteger(days) || days < 0 || days > 999) {
      throw new Error('Invalid retention preview threshold');
    }
    const generation = deps.getGeneration();
    const current = () => {
      if (typeof workspace !== 'string' || !workspace || workspace !== deps.workspaceIdentity() || generation !== deps.getGeneration()) {
        throw new Error('Workspace changed; retry retention preview');
      }
    };
    current();
    return deps.withReady(async (port, token, signal) => {
      current();
      const value = await taskmasterRequest(port, token, 'brain-retention-preview', { days }, {
        fetcher: deps.fetcher,
        assertCurrent: current,
        requestSignal: signal,
      });
      current();
      return value;
    });
  });

  deps.handle('get-advice-recommendations', (_event, workspace, expectedBackend) =>
    backendAdviceRequest(workspace, expectedBackend, 'recommendations'));
  deps.handle('get-advice-recommendation-inbox', (_event, workspace, expectedBackend, view) => {
    if (view !== 'to-review' && view !== 'in-progress' && view !== 'needs-attention' && view !== 'history') {
      throw new Error('Invalid inbox view');
    }
    return backendAdviceRequest(workspace, expectedBackend, `inbox-${view}`);
  });
  deps.handle('get-advice-recommendation', (_event, workspace, expectedBackend, recordId) =>
    backendAdviceRequest(workspace, expectedBackend, 'recommendation', id(recordId)));
  deps.handle('dismiss-advice-recommendation', (_event, workspace, recordId, reason) => {
    if (reason !== undefined && (typeof reason !== 'string' || [...reason].length > 500)) {
      throw new Error('Invalid dismissal reason');
    }
    return adviceRequest(workspace, 'dismiss-recommendation', reason === undefined ? {} : { reason }, id(recordId));
  });
  deps.handle('accept-advice-recommendation', (_event, workspace, recordId, options) =>
    adviceRequest(workspace, 'accept-recommendation', normalizeRecommendationAcceptOptions(options), id(recordId)));

  deps.handle('get-taskmaster-settings', () => readTaskmasterSettings());
  deps.handle('save-taskmaster-settings', (_event, payload) => deps.enqueueSettingsWrite(async () => {
    const saved = await readTaskmasterSettings(payload);
    deps.refreshKnowledge();
    return saved;
  }));
  deps.handle('refresh-taskmaster-models', (_event, provider, ollamaBaseUrl) =>
    refreshTaskmasterModels(provider, ollamaBaseUrl));
}
