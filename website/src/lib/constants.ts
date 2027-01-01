// Networks the relayer is configured for (relayer/config/production.toml, website/relayer-config/demo.toml).

export interface NetworkInfo {
  chainId: number;
  name: string;
  shortName: string;
  iconColor: string;
  testnet: boolean;
}

export const NETWORKS: NetworkInfo[] = [
  { chainId: 1, name: 'Ethereum', shortName: 'ETH', iconColor: '#627EEA', testnet: false },
  { chainId: 137, name: 'Polygon', shortName: 'MATIC', iconColor: '#8247E5', testnet: false },
  { chainId: 42161, name: 'Arbitrum', shortName: 'ARB', iconColor: '#28A0F0', testnet: false },
  { chainId: 10, name: 'Optimism', shortName: 'OP', iconColor: '#FF0420', testnet: false },
  { chainId: 8453, name: 'Base', shortName: 'BASE', iconColor: '#0052FF', testnet: false },
  { chainId: 43114, name: 'Avalanche C-Chain', shortName: 'AVAX', iconColor: '#E84142', testnet: false },
  { chainId: 11155111, name: 'Sepolia Testnet', shortName: 'SEP', iconColor: '#627EEA', testnet: true },
  { chainId: 80002, name: 'Polygon Amoy', shortName: 'AMOY', iconColor: '#8247E5', testnet: true },
  { chainId: 421614, name: 'Arbitrum Sepolia', shortName: 'ARB-S', iconColor: '#28A0F0', testnet: true },
  { chainId: 11155420, name: 'Optimism Sepolia', shortName: 'OP-S', iconColor: '#FF0420', testnet: true },
  { chainId: 84532, name: 'Base Sepolia', shortName: 'BASE-S', iconColor: '#0052FF', testnet: true },
];

export function getNetworkByChainId(chainId: number): NetworkInfo | undefined {
  return NETWORKS.find((network) => network.chainId === chainId);
}
