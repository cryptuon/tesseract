// Client for the relayer HTTP API (relayer/src/api/mod.rs). Types mirror the Rust response structs.

export interface ChainHealth {
  chain_id: number;
  healthy: boolean;
}

export interface StatusResponse {
  version: string;
  uptime_seconds: number;
  connected_chains: number[];
  chain_status: ChainHealth[];
}

export interface StatsResponse {
  buffered: number;
  ready: number;
  submitted: number;
  finalized: number;
  failed: number;
}

export interface ReadinessResponse {
  ready: boolean;
  database: boolean;
  chains: boolean;
  details: ChainHealth[];
}

export interface HealthResponse {
  status: string;
  version: string;
}

export function resolveApiUrl(configured: string | undefined, dev: boolean): string {
  const base = configured?.trim() || (dev ? 'http://localhost:8080' : '/api');
  return base.replace(/\/+$/, '');
}

export const API_URL = resolveApiUrl(import.meta.env?.PUBLIC_API_URL, import.meta.env?.DEV ?? false);

async function get<T>(path: string, acceptStatus: number[] = []): Promise<T> {
  const response = await fetch(`${API_URL}${path}`, { headers: { Accept: 'application/json' } });
  if (!response.ok && !acceptStatus.includes(response.status)) {
    throw new Error(`Relayer API ${path} returned ${response.status}`);
  }
  return (await response.json()) as T;
}

export const api = {
  health: () => get<HealthResponse>('/health'),
  // /ready answers 503 with the same body while a chain or the database is down.
  ready: () => get<ReadinessResponse>('/ready', [503]),
  status: () => get<StatusResponse>('/status'),
  stats: () => get<StatsResponse>('/stats'),
  chains: () => get<{ chains: number[] }>('/chains'),
};

export default api;
