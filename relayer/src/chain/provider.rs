//! Chain provider with multi-RPC support and automatic failover

use crate::config::{ChainConfig, GasPriceStrategy};
use crate::error::{RelayerError, RelayerResult};

use ethers::abi::{decode, ParamType};
use ethers::prelude::*;
use ethers::providers::{Http, Provider, Ws};
use ethers::types::transaction::eip2718::TypedTransaction;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::sync::RwLock;
use tracing::{debug, error, info, warn};
use url::Url;

/// Reduce an RPC URL to scheme, host and port for logging.
///
/// Providers such as Alchemy and Infura put the API key in the path, and other
/// endpoints use the query string or userinfo, so all of those are dropped.
fn redact_url(raw: &str) -> String {
    match Url::parse(raw) {
        Ok(url) => {
            let host = url.host_str().unwrap_or("");
            let port = url.port().map(|p| format!(":{p}")).unwrap_or_default();
            let dropped = !url.username().is_empty()
                || url.password().is_some()
                || url.path() != "/"
                || url.query().is_some()
                || url.fragment().is_some();
            let suffix = if dropped { "/<redacted>" } else { "" };
            format!("{}://{}{}{}", url.scheme(), host, port, suffix)
        }
        Err(_) => "<unparseable url>".to_string(),
    }
}

/// Multi-provider wrapper with automatic failover
pub struct ChainProvider {
    /// Chain configuration
    config: ChainConfig,
    /// HTTP providers (multiple for failover)
    http_providers: Vec<Provider<Http>>,
    /// Current active provider index
    current_provider: AtomicUsize,
    /// WebSocket provider (optional, for event streaming)
    ws_provider: RwLock<Option<Provider<Ws>>>,
    /// Last known block number
    last_block: RwLock<u64>,
}

impl ChainProvider {
    /// Create a new chain provider
    pub async fn new(config: ChainConfig) -> RelayerResult<Self> {
        let mut http_providers = Vec::new();

        // Initialize HTTP providers
        for url in &config.rpc_urls {
            match Provider::<Http>::try_from(url.as_str()) {
                Ok(provider) => {
                    let provider = provider.interval(Duration::from_millis(100));
                    http_providers.push(provider);
                    debug!(
                        "Added HTTP provider for chain {}: {}",
                        config.chain_id,
                        redact_url(url)
                    );
                }
                Err(e) => {
                    warn!("Failed to create provider for {}: {}", redact_url(url), e);
                }
            }
        }

        if http_providers.is_empty() {
            return Err(RelayerError::ChainConnection {
                chain_id: config.chain_id,
                message: "No valid RPC providers".to_string(),
            });
        }

        // Try to initialize WebSocket provider
        let ws_provider = if let Some(ref ws_url) = config.ws_url {
            match Provider::<Ws>::connect(ws_url).await {
                Ok(provider) => {
                    info!("WebSocket connected for chain {}", config.chain_id);
                    Some(provider)
                }
                Err(e) => {
                    warn!(
                        "WebSocket connection failed for chain {}: {}",
                        config.chain_id, e
                    );
                    None
                }
            }
        } else {
            None
        };

        // Get initial block number
        let initial_block = http_providers[0]
            .get_block_number()
            .await
            .map(|b| b.as_u64())
            .unwrap_or(0);

        Ok(Self {
            config,
            http_providers,
            current_provider: AtomicUsize::new(0),
            ws_provider: RwLock::new(ws_provider),
            last_block: RwLock::new(initial_block),
        })
    }

    /// Get the active HTTP provider
    pub fn http(&self) -> &Provider<Http> {
        let idx = self.current_provider.load(Ordering::Relaxed);
        &self.http_providers[idx % self.http_providers.len()]
    }

    /// Get WebSocket provider if available
    #[allow(dead_code)] // WS listen path is scaffolded; polling is used today.
    pub async fn ws(&self) -> Option<Provider<Ws>> {
        self.ws_provider.read().await.clone()
    }

    /// Switch to next available provider
    pub fn failover(&self) {
        let current = self.current_provider.load(Ordering::Relaxed);
        let next = (current + 1) % self.http_providers.len();
        self.current_provider.store(next, Ordering::Relaxed);
        warn!(
            "Chain {} failover to provider {}",
            self.config.chain_id, next
        );
    }

    /// Get current block number with failover
    pub async fn get_block_number(&self) -> RelayerResult<u64> {
        for _ in 0..self.http_providers.len() {
            match self.http().get_block_number().await {
                Ok(block) => {
                    let block_num = block.as_u64();
                    *self.last_block.write().await = block_num;
                    return Ok(block_num);
                }
                Err(e) => {
                    warn!(
                        "Failed to get block number from chain {}: {}",
                        self.config.chain_id, e
                    );
                    self.failover();
                }
            }
        }

        Err(RelayerError::ChainConnection {
            chain_id: self.config.chain_id,
            message: "All providers failed".to_string(),
        })
    }

    /// Get block with transaction receipts
    #[allow(dead_code)] // Scaffolded for reorg/finality checks.
    pub async fn get_block(&self, block_number: u64) -> RelayerResult<Option<Block<H256>>> {
        self.http()
            .get_block(block_number)
            .await
            .map_err(|e| RelayerError::ChainConnection {
                chain_id: self.config.chain_id,
                message: e.to_string(),
            })
    }

    /// Get transaction receipt
    #[allow(dead_code)] // Scaffolded for finality tracking.
    pub async fn get_transaction_receipt(
        &self,
        tx_hash: H256,
    ) -> RelayerResult<Option<TransactionReceipt>> {
        self.http()
            .get_transaction_receipt(tx_hash)
            .await
            .map_err(|e| RelayerError::ChainConnection {
                chain_id: self.config.chain_id,
                message: e.to_string(),
            })
    }

    /// Retry the entire poll on the same endpoint for both head and logs.
    pub async fn poll_logs(
        &self,
        address: Address,
        checkpoint: Option<u64>,
    ) -> RelayerResult<Option<(u64, Vec<Log>)>> {
        for _ in 0..self.http_providers.len() {
            match super::listener::poll_batch(self.http(), &self.config, address, checkpoint).await
            {
                Ok(logs) => return Ok(logs),
                Err(e) => {
                    warn!(
                        "Failed to get logs from chain {}: {}",
                        self.config.chain_id, e
                    );
                    self.failover();
                }
            }
        }

        Err(RelayerError::ChainConnection {
            chain_id: self.config.chain_id,
            message: "All providers failed to get logs".to_string(),
        })
    }

    /// Estimate gas for a transaction
    #[allow(dead_code)] // Scaffolded; sender uses fixed gas estimate.
    pub async fn estimate_gas(&self, tx: &TypedTransaction) -> RelayerResult<U256> {
        self.http()
            .estimate_gas(tx, None)
            .await
            .map_err(|e| RelayerError::GasEstimation(e.to_string()))
    }

    /// Get current gas price based on chain strategy
    pub async fn get_gas_price(&self) -> RelayerResult<GasPrice> {
        match self.config.gas_price_strategy {
            GasPriceStrategy::Legacy => {
                let price = self
                    .http()
                    .get_gas_price()
                    .await
                    .map_err(|e| RelayerError::GasEstimation(e.to_string()))?;
                Ok(GasPrice::Legacy(price))
            }
            GasPriceStrategy::Eip1559 | GasPriceStrategy::Optimism => {
                let (max_fee, priority_fee) = self.estimate_eip1559_fees().await?;
                Ok(GasPrice::Eip1559 {
                    max_fee_per_gas: max_fee,
                    max_priority_fee_per_gas: priority_fee,
                })
            }
            GasPriceStrategy::Arbitrum => {
                // Arbitrum uses L1 + L2 gas model
                let price = self
                    .http()
                    .get_gas_price()
                    .await
                    .map_err(|e| RelayerError::GasEstimation(e.to_string()))?;
                Ok(GasPrice::Legacy(price))
            }
        }
    }

    /// Estimate EIP-1559 fees
    async fn estimate_eip1559_fees(&self) -> RelayerResult<(U256, U256)> {
        let block = self
            .http()
            .get_block(BlockNumber::Latest)
            .await
            .map_err(|e| RelayerError::GasEstimation(e.to_string()))?
            .ok_or_else(|| RelayerError::GasEstimation("No latest block".to_string()))?;

        let base_fee = block
            .base_fee_per_gas
            .ok_or_else(|| RelayerError::GasEstimation("No base fee in block".to_string()))?;

        // Priority fee estimation (can be improved with fee history)
        let priority_fee = U256::from(2_000_000_000u64); // 2 gwei default

        // Max fee = 2 * base_fee + priority_fee (buffer for block variability)
        let max_fee = base_fee * 2 + priority_fee;

        // Cap at configured max
        let max_gwei = U256::from(self.config.max_gas_price_gwei) * U256::from(1_000_000_000u64);
        let max_fee = std::cmp::min(max_fee, max_gwei);

        Ok((max_fee, priority_fee))
    }

    /// Health check
    pub async fn health_check(&self) -> bool {
        match self.get_block_number().await {
            Ok(_) => true,
            Err(e) => {
                error!(
                    "Health check failed for chain {}: {}",
                    self.config.chain_id, e
                );
                false
            }
        }
    }

    /// Get chain ID
    pub fn chain_id(&self) -> u64 {
        self.config.chain_id
    }

    /// Read whether a reveal exists for a buffered tx.
    pub async fn get_reveal(&self, tx_id: &[u8; 32]) -> RelayerResult<bool> {
        let contract_address: Address = self
            .config
            .contract_address
            .parse()
            .map_err(|e| RelayerError::Config(format!("Invalid contract address: {}", e)))?;

        // reveals(bytes32) public mapping getter
        let selector = ethers::utils::keccak256(b"reveals(bytes32)");
        let mut data = selector[..4].to_vec();
        data.extend_from_slice(tx_id);
        let tx =
            TypedTransaction::Legacy(TransactionRequest::new().to(contract_address).data(data));
        let raw = self
            .http()
            .call(&tx, None)
            .await
            .map_err(|e| RelayerError::Contract(format!("reveals call failed: {}", e)))?;
        let tokens = decode(&[ParamType::Bool], &raw)
            .map_err(|e| RelayerError::Contract(format!("failed to decode reveals: {}", e)))?;
        match tokens.into_iter().next() {
            Some(ethers::abi::Token::Bool(v)) => Ok(v),
            _ => Err(RelayerError::Contract(
                "unexpected reveals return".to_string(),
            )),
        }
    }

    /// Read swap_group_count(bytes32) from the contract.
    pub async fn get_swap_group_count(&self, group_id: &[u8; 32]) -> RelayerResult<u64> {
        let contract_address: Address = self
            .config
            .contract_address
            .parse()
            .map_err(|e| RelayerError::Config(format!("Invalid contract address: {}", e)))?;

        let selector = ethers::utils::keccak256(b"swap_group_count(bytes32)");
        let mut data = selector[..4].to_vec();
        data.extend_from_slice(group_id);
        let tx =
            TypedTransaction::Legacy(TransactionRequest::new().to(contract_address).data(data));
        let raw =
            self.http().call(&tx, None).await.map_err(|e| {
                RelayerError::Contract(format!("swap_group_count call failed: {}", e))
            })?;
        let tokens = decode(&[ParamType::Uint(256)], &raw).map_err(|e| {
            RelayerError::Contract(format!("failed to decode swap_group_count: {}", e))
        })?;
        match tokens.into_iter().next() {
            Some(ethers::abi::Token::Uint(v)) => Ok(v.as_u64()),
            _ => Err(RelayerError::Contract(
                "unexpected swap_group_count return".to_string(),
            )),
        }
    }
    /// Read a buffered transaction from the TesseractBuffer contract.
    ///
    /// This mirrors the Vyper `get_transaction(bytes32)` return layout and exposes
    /// only the fields the coordinator needs for dependency/swap-group tracking.
    pub async fn get_buffered_transaction(
        &self,
        tx_id: &[u8; 32],
    ) -> RelayerResult<BufferedTransactionInfo> {
        let contract_address: Address = self
            .config
            .contract_address
            .parse()
            .map_err(|e| RelayerError::Config(format!("Invalid contract address: {}", e)))?;

        let selector = ethers::utils::keccak256(b"get_transaction(bytes32)");
        let mut data = selector[..4].to_vec();
        data.extend_from_slice(tx_id);

        let tx =
            TypedTransaction::Legacy(TransactionRequest::new().to(contract_address).data(data));

        let raw =
            self.http().call(&tx, None).await.map_err(|e| {
                RelayerError::Contract(format!("get_transaction call failed: {}", e))
            })?;

        BufferedTransactionInfo::decode(&raw)
    }

    /// Get contract address
    pub fn contract_address(&self) -> &str {
        &self.config.contract_address
    }

    /// Get coordinator address
    pub fn coordinator_address(&self) -> &str {
        &self.config.coordinator_address
    }

    /// Get confirmation blocks
    #[allow(dead_code)] // Scaffolded configuration accessor.
    pub fn confirmation_blocks(&self) -> u64 {
        self.config.confirmation_blocks
    }

    /// Reconnect WebSocket
    #[allow(dead_code)] // Scaffolded for WS listener recovery.
    pub async fn reconnect_ws(&self) -> RelayerResult<()> {
        if let Some(ref ws_url) = self.config.ws_url {
            match Provider::<Ws>::connect(ws_url).await {
                Ok(provider) => {
                    *self.ws_provider.write().await = Some(provider);
                    info!("WebSocket reconnected for chain {}", self.config.chain_id);
                    Ok(())
                }
                Err(e) => Err(RelayerError::ChainConnection {
                    chain_id: self.config.chain_id,
                    message: format!("WebSocket reconnection failed: {}", e),
                }),
            }
        } else {
            Ok(())
        }
    }
}

/// Gas price types
#[derive(Debug, Clone)]
pub enum GasPrice {
    Legacy(U256),
    Eip1559 {
        max_fee_per_gas: U256,
        max_priority_fee_per_gas: U256,
    },
}

/// Minimal on-chain view of a buffered transaction used by the coordinator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BufferedTransactionInfo {
    pub dependency_tx_id: [u8; 32],
    pub swap_group_id: [u8; 32],
    pub creation_block: u64,
    pub expiry: u64,
    pub commitment_hash: [u8; 32],
}

impl BufferedTransactionInfo {
    /// Decode the ABI-encoded return of `get_transaction(bytes32)`.
    ///
    /// The Vyper struct is returned as a tuple with the following field order:
    /// (origin_rollup, target_rollup, payload, dependency_tx_id, timestamp, state,
    ///  expiry, confirmations, commitment_hash, reveal_deadline, creator,
    ///  refund_recipient, swap_group_id, creation_block)
    pub fn decode(raw: &[u8]) -> RelayerResult<Self> {
        let tokens = decode(
            &[ParamType::Tuple(vec![
                ParamType::Address,        // origin_rollup
                ParamType::Address,        // target_rollup
                ParamType::Bytes,          // payload
                ParamType::FixedBytes(32), // dependency_tx_id
                ParamType::Uint(256),      // timestamp
                ParamType::Uint(8),        // state enum
                ParamType::Uint(256),      // expiry
                ParamType::Uint(256),      // confirmations
                ParamType::FixedBytes(32), // commitment_hash
                ParamType::Uint(256),      // reveal_deadline
                ParamType::Address,        // creator
                ParamType::Address,        // refund_recipient
                ParamType::FixedBytes(32), // swap_group_id
                ParamType::Uint(256),      // creation_block
            ])],
            raw,
        )
        .map_err(|e| RelayerError::Contract(format!("failed to decode get_transaction: {}", e)))?;

        let tuple = tokens
            .into_iter()
            .next()
            .ok_or_else(|| RelayerError::Contract("empty get_transaction result".to_string()))?;
        let fields = match tuple {
            ethers::abi::Token::Tuple(fields) => fields,
            _ => {
                return Err(RelayerError::Contract(
                    "unexpected get_transaction return type".to_string(),
                ))
            }
        };

        let dependency_tx_id = match fields.get(3) {
            Some(ethers::abi::Token::FixedBytes(b)) if b.len() == 32 => {
                let mut out = [0u8; 32];
                out.copy_from_slice(b);
                out
            }
            _ => {
                return Err(RelayerError::Contract(
                    "missing dependency_tx_id in get_transaction".to_string(),
                ))
            }
        };

        let expiry = match fields.get(6) {
            Some(ethers::abi::Token::Uint(v)) => v.as_u64(),
            _ => {
                return Err(RelayerError::Contract(
                    "missing expiry in get_transaction".to_string(),
                ))
            }
        };

        let commitment_hash = match fields.get(8) {
            Some(ethers::abi::Token::FixedBytes(b)) if b.len() == 32 => {
                let mut out = [0u8; 32];
                out.copy_from_slice(b);
                out
            }
            _ => {
                return Err(RelayerError::Contract(
                    "missing commitment_hash in get_transaction".to_string(),
                ))
            }
        };

        let swap_group_id = match fields.get(12) {
            Some(ethers::abi::Token::FixedBytes(b)) if b.len() == 32 => {
                let mut out = [0u8; 32];
                out.copy_from_slice(b);
                out
            }
            _ => {
                return Err(RelayerError::Contract(
                    "missing swap_group_id in get_transaction".to_string(),
                ))
            }
        };

        let creation_block = match fields.get(13) {
            Some(ethers::abi::Token::Uint(v)) => v.as_u64(),
            _ => {
                return Err(RelayerError::Contract(
                    "missing creation_block in get_transaction".to_string(),
                ))
            }
        };

        Ok(Self {
            dependency_tx_id,
            swap_group_id,
            creation_block,
            expiry,
            commitment_hash,
        })
    }
}

#[cfg(test)]
mod tests {

    mod url_logging {
        use super::super::ChainProvider;
        use crate::config::{ChainConfig, GasPriceStrategy, ReadTag};
        use std::io::Write;
        use std::sync::{Arc, Mutex};

        #[derive(Clone, Default)]
        struct Captured(Arc<Mutex<Vec<u8>>>);

        impl Write for Captured {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(buf);
                Ok(buf.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        #[tokio::test]
        async fn provider_logs_do_not_contain_rpc_secrets() {
            let captured = Captured::default();
            let writer = captured.clone();
            let subscriber = tracing_subscriber::fmt()
                .with_max_level(tracing::Level::TRACE)
                .with_ansi(false)
                .with_writer(move || writer.clone())
                .finish();
            let _guard = tracing::subscriber::set_default(subscriber);

            let config = ChainConfig {
                chain_id: 1,
                name: "test".to_string(),
                rpc_urls: vec![
                    "http://user:pw-SECRET1@127.0.0.1:1/v2/key-SECRET2?apikey=key-SECRET3"
                        .to_string(),
                    "no scheme key-SECRET4".to_string(),
                ],
                ws_url: Some("ws://127.0.0.1:1/v2/key-SECRET5".to_string()),
                contract_address: String::new(),
                coordinator_address: String::new(),
                start_block: 0,
                read_tag: ReadTag::default(),
                confirmation_blocks: 1,
                gas_price_strategy: GasPriceStrategy::Legacy,
                max_gas_price_gwei: 1,
                enabled: true,
            };
            let _ = ChainProvider::new(config).await;

            let logs = String::from_utf8(captured.0.lock().unwrap().clone()).unwrap();
            assert!(
                logs.contains("http://127.0.0.1:1/<redacted>"),
                "host should still be logged: {logs}"
            );
            assert!(!logs.contains("SECRET"), "secret leaked into logs: {logs}");
        }
    }
    use super::BufferedTransactionInfo;
    use ethers::abi::{encode, Token};
    use ethers::types::{Address, U256};

    #[test]
    fn decodes_buffered_transaction_info() {
        let dependency = [0x11u8; 32];
        let group = [0x22u8; 32];
        let payload = b"hello".to_vec();

        let encoded = encode(&[Token::Tuple(vec![
            Token::Address(Address::from_low_u64_be(1)),
            Token::Address(Address::from_low_u64_be(2)),
            Token::Bytes(payload),
            Token::FixedBytes(dependency.to_vec()),
            Token::Uint(U256::from(10u64)),
            Token::Uint(U256::from(1u64)),
            Token::Uint(U256::from(20u64)),
            Token::Uint(U256::from(0u64)),
            Token::FixedBytes(vec![0u8; 32]),
            Token::Uint(U256::from(0u64)),
            Token::Address(Address::from_low_u64_be(3)),
            Token::Address(Address::from_low_u64_be(4)),
            Token::FixedBytes(group.to_vec()),
            Token::Uint(U256::from(5u64)),
        ])]);

        let info = BufferedTransactionInfo::decode(&encoded).unwrap();
        assert_eq!(info.dependency_tx_id, dependency);
        assert_eq!(info.swap_group_id, group);
        assert_eq!(info.creation_block, 5);
        assert_eq!(info.expiry, 20);
        assert_eq!(info.commitment_hash, [0u8; 32]);
    }

    #[test]
    fn decodes_commitment_hash() {
        let commitment = [0xaau8; 32];
        let encoded = encode(&[Token::Tuple(vec![
            Token::Address(Address::from_low_u64_be(1)),
            Token::Address(Address::from_low_u64_be(2)),
            Token::Bytes(vec![]),
            Token::FixedBytes(vec![0u8; 32]),
            Token::Uint(U256::from(10u64)),
            Token::Uint(U256::from(1u64)),
            Token::Uint(U256::from(20u64)),
            Token::Uint(U256::from(0u64)),
            Token::FixedBytes(commitment.to_vec()),
            Token::Uint(U256::from(30u64)),
            Token::Address(Address::from_low_u64_be(3)),
            Token::Address(Address::from_low_u64_be(4)),
            Token::FixedBytes(vec![0u8; 32]),
            Token::Uint(U256::from(5u64)),
        ])]);
        let info = BufferedTransactionInfo::decode(&encoded).unwrap();
        assert_eq!(info.commitment_hash, commitment);
    }

    #[test]
    fn decodes_swap_group_count() {
        let encoded = encode(&[Token::Uint(U256::from(2u64))]);
        let tokens = ethers::abi::decode(&[ethers::abi::ParamType::Uint(256)], &encoded).unwrap();
        match tokens.into_iter().next() {
            Some(ethers::abi::Token::Uint(v)) => assert_eq!(v.as_u64(), 2),
            _ => panic!("bad decode"),
        }
    }
}
