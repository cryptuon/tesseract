import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import test from 'node:test';
import api, { API_URL, resolveApiUrl } from '../src/lib/api.ts';
import { NETWORKS, getNetworkByChainId } from '../src/lib/constants.ts';

test('uses the relayer locally and the nginx proxy in production', () => {
  assert.equal(resolveApiUrl(undefined, true), 'http://localhost:8080');
  assert.equal(resolveApiUrl('', false), '/api');
  assert.equal(resolveApiUrl('https://example.org/relay/', false), 'https://example.org/relay');
  assert.equal(resolveApiUrl('/custom/', true), '/custom');
  assert.equal(API_URL, '/api');
});

test('preserves readiness details on 503 and rejects other failed requests', async (t) => {
  const body = { ready: false, database: true, chains: false, details: [{ chain_id: 1, healthy: false }] };
  const requests = [];
  t.mock.method(globalThis, 'fetch', async (url) => {
    requests.push(url);
    return Response.json(body, { status: 503 });
  });
  assert.deepEqual(await api.ready(), body);
  await assert.rejects(api.stats(), /503/);
  assert.deepEqual(requests, ['/api/ready', '/api/stats']);
});

test('looks up known chains and allows the dashboard to fall back for unknown chains', () => {
  assert.equal(getNetworkByChainId(42161)?.name, 'Arbitrum');
  assert.equal(getNetworkByChainId(84532)?.testnet, true);
  assert.equal(getNetworkByChainId(999999), undefined);
});

test('each production and demo chain has a unique dashboard entry', async () => {
  const ids = new Set(NETWORKS.map(({ chainId }) => chainId));
  assert.equal(ids.size, NETWORKS.length);
  for (const file of ['../../relayer/config/production.toml', '../relayer-config/demo.toml']) {
    const config = await readFile(new URL(file, import.meta.url), 'utf8');
    const matches = [...config.matchAll(/^chain_id\s*=\s*(\d+)/gm)];
    assert.ok(matches.length, file);
    for (const [, id] of matches) {
      assert.ok(ids.has(Number(id)), 'Missing chain ' + id + ' in ' + file);
    }
  }
});
