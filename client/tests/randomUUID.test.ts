import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const { apiGetMock, apiPostMock } = vi.hoisted(() => ({
  apiGetMock: vi.fn(),
  apiPostMock: vi.fn(),
}));

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn() }));
vi.mock('@/utils/developerTasks', () => ({
  ROUTE_TEST_ENTRY: 'MaaPetit_RouteTest',
  isDeveloperTask: () => false,
}));
vi.mock('@/utils/backendApi', () => ({
  apiDelete: vi.fn(),
  apiGet: apiGetMock,
  apiPost: apiPostMock,
  apiPut: vi.fn(),
  getApiBase: () => '/api',
}));
vi.mock('@/services/wsService', () => ({
  onMaaCallback: vi.fn(() => () => {}),
}));
vi.mock('@/stores/appStore', () => ({
  useAppStore: {
    getState: () => ({
      devMode: false,
      // A profile saved by an older release can still contain these preferences.
      helpImproveSoftware: true,
      helpImproveRouteTelemetry: true,
      helpImproveCoastalSamples: true,
      projectInterface: {
        version: '0.2.2',
        telemetry: { sentry: { coastal_sample_endpoint: 'https://example.invalid/collect' } },
        task: [{ name: 'fishing_coastal', entry: 'MaaPetit_CoastalFishing' }],
      },
      setMaaInitialized: vi.fn(),
    }),
  },
}));

import { invoke } from '@tauri-apps/api/core';
import { formatUuidV4FromBytes, randomUUID } from '@/utils/randomUUID';
// Import real maaService via relative path (bypassing vitest.config.ts `@/services/maaService` stub).
import { maaService } from '../src/services/maaService';

const UUID_V4_RE = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;

describe('randomUUID non-secure context compatibility', () => {
  const originalCrypto = Object.getOwnPropertyDescriptor(globalThis, 'crypto');
  const originalDocument = Object.getOwnPropertyDescriptor(globalThis, 'document');

  beforeEach(() => {
    apiGetMock.mockReset();
    apiPostMock.mockReset();
  });

  afterEach(() => {
    if (originalCrypto) {
      Object.defineProperty(globalThis, 'crypto', originalCrypto);
    }
    if (originalDocument) {
      Object.defineProperty(globalThis, 'document', originalDocument);
    } else {
      delete (globalThis as Record<string, unknown>).document;
    }
  });

  it('delegates directly to native crypto.randomUUID when available', () => {
    const nativeMock = vi.fn(() => '12345678-1234-4123-8123-123456789abc');
    expect(randomUUID({ randomUUID: nativeMock })).toBe('12345678-1234-4123-8123-123456789abc');
    expect(nativeMock).toHaveBeenCalledTimes(1);
  });

  it('falls back to crypto.getRandomValues in LAN HTTP non-secure contexts', () => {
    const realGetRandomValues = globalThis.crypto.getRandomValues.bind(globalThis.crypto);
    const insecureCrypto = {
      randomUUID: undefined,
      getRandomValues: vi.fn(<T extends Uint8Array>(arr: T) => realGetRandomValues(arr)),
    };

    const id1 = randomUUID(insecureCrypto);
    const id2 = randomUUID(insecureCrypto);
    expect(id1).toMatch(UUID_V4_RE);
    expect(id2).toMatch(UUID_V4_RE);
    expect(id1).not.toBe(id2);
    expect(insecureCrypto.getRandomValues).toHaveBeenCalledTimes(2);
  });

  it('masks RFC 4122 version 4 and variant bits deterministically and handles missing crypto', () => {
    const seq = Uint8Array.from({ length: 16 }, (_, i) => i);
    expect(formatUuidV4FromBytes(seq)).toBe('00010203-0405-4607-8809-0a0b0c0d0e0f');

    const allOnes = new Uint8Array(16).fill(0xff);
    expect(formatUuidV4FromBytes(allOnes)).toBe('ffffffff-ffff-4fff-bfff-ffffffffffff');

    expect(randomUUID(undefined)).toMatch(UUID_V4_RE);
  });

  it('builds the desktop run plan without restoring legacy upload options', async () => {
    vi.stubGlobal('window', { __TAURI__: {} });
    vi.stubGlobal('document', { documentElement: { dataset: {} } });
    vi.mocked(invoke).mockResolvedValueOnce({ instances: {} }).mockResolvedValueOnce([42]);
    try {
      expect(await maaService.startTasks('group', [{ entry: 'daily', pipeline_override: '{}' }],
        [{ child_exec: 'local-agent' }])).toEqual([42]);
      const [, args] = vi.mocked(invoke).mock.calls.at(-1)!;
      const env = args!.piEnvs as Record<string,string>;
      expect(Object.keys(env).sort()).toEqual(['PI_MAAPETIT_DEV_MODE', 'PI_MAAPETIT_RUN_PLAN']);
      expect(JSON.parse(env.PI_MAAPETIT_RUN_PLAN)).toEqual({
        schema_version: 1, id: expect.stringMatching(UUID_V4_RE), instance: 'group', entries: ['daily'],
      });
    } finally { vi.unstubAllGlobals(); }
  });

  it('keeps the executor configuration on the desktop', async () => {
    await expect(maaService.startTasks('inst', [])).rejects.toThrow('面板任务列表');
    expect(apiPostMock).not.toHaveBeenCalled();
  });
});
