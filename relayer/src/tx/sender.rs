//! Transaction sender with retry logic and stuck transaction handling

use super::gas::GasEstimator;
use super::nonce::NonceManager;
use crate::chain::{ChainManager, GasPrice};
use crate::config::{RelayerConfig, WalletConfig};
use crate::coordination::PendingTransaction;
use crate::error::{RelayerError, RelayerResult};
use crate::state::StateManager;

/// Submission interface used by the coordination engine (mockable in tests).
pub trait TxSubmitter: Send + Sync {
    fn submit_resolve<'a>(
        &'a self,
        pending_tx: &'a PendingTransaction,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = RelayerResult<H256>> + Send + 'a>>;

    fn submit_execute<'a>(
        &'a self,
        pending_tx: &'a PendingTransaction,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = RelayerResult<H256>> + Send + 'a>>;

    fn submit_expire_group<'a>(
        &'a self,
        chain_id: u64,
        group_id: &'a [u8; 32],
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = RelayerResult<H256>> + Send + 'a>>;
}

use ethers::prelude::*;
use ethers::signers::{LocalWallet, Signer};
use ethers::types::transaction::eip2718::TypedTransaction;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::timeout;
use tracing::{error, info, warn};

/// ABI-encode `resolve_dependency(bytes32)`.
pub fn encode_resolve_dependency(tx_id: &[u8; 32]) -> Vec<u8> {
    encode_calldata(
        &crate::events::selector("resolve_dependency(bytes32)"),
        tx_id,
    )
}

/// ABI-encode `mark_transaction_executed(bytes32)`.
pub fn encode_mark_transaction_executed(tx_id: &[u8; 32]) -> Vec<u8> {
    encode_calldata(
        &crate::events::selector("mark_transaction_executed(bytes32)"),
        tx_id,
    )
}

/// ABI-encode `expire_swap_group(bytes32)`.
pub fn encode_expire_swap_group(group_id: &[u8; 32]) -> Vec<u8> {
    encode_calldata(
        &crate::events::selector("expire_swap_group(bytes32)"),
        group_id,
    )
}

fn encode_calldata(selector: &[u8; 4], arg: &[u8; 32]) -> Vec<u8> {
    let mut data = selector.to_vec();
    data.extend_from_slice(arg);
    data
}

/// Transaction sender with comprehensive retry and error handling
pub struct TransactionSender {
    /// Chain manager
    chain_manager: Arc<ChainManager>,
    /// State manager
    state_manager: Arc<StateManager>,
    /// Nonce manager
    nonce_manager: Arc<NonceManager>,
    /// Gas estimator
    gas_estimator: GasEstimator,
    /// Wallet for signing
    wallet: LocalWallet,
    /// Configuration
    config: RelayerConfig,
}

impl TxSubmitter for TransactionSender {
    fn submit_resolve<'a>(
        &'a self,
        pending_tx: &'a PendingTransaction,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = RelayerResult<H256>> + Send + 'a>> {
        Box::pin(async move { self.submit_resolve(pending_tx).await })
    }

    fn submit_execute<'a>(
        &'a self,
        pending_tx: &'a PendingTransaction,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = RelayerResult<H256>> + Send + 'a>> {
        Box::pin(async move { self.submit_execute(pending_tx).await })
    }

    fn submit_expire_group<'a>(
        &'a self,
        chain_id: u64,
        group_id: &'a [u8; 32],
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = RelayerResult<H256>> + Send + 'a>> {
        Box::pin(async move { self.submit_expire_group(chain_id, group_id).await })
    }
}

impl TransactionSender {
    /// Create a new transaction sender
    pub async fn new(
        chain_manager: Arc<ChainManager>,
        state_manager: Arc<StateManager>,
        config: RelayerConfig,
        wallet_config: &WalletConfig,
    ) -> RelayerResult<Self> {
        // Load wallet from environment or keystore
        let wallet = Self::load_wallet(wallet_config)?;
        let wallet_address = wallet.address();

        info!(
            "Transaction sender initialized with wallet: {:?}",
            wallet_address
        );

        let nonce_manager = Arc::new(NonceManager::new(wallet_address));

        // Initialize nonces for all chains
        for chain_id in chain_manager.connected_chains() {
            if let Ok(provider) = chain_manager.get_provider(chain_id) {
                if let Err(e) = nonce_manager.init_chain(chain_id, &provider).await {
                    warn!("Failed to init nonce for chain {}: {}", chain_id, e);
                }
            }
        }

        Ok(Self {
            chain_manager,
            state_manager,
            nonce_manager,
            gas_estimator: GasEstimator::new(),
            wallet,
            config,
        })
    }

    fn load_wallet(config: &WalletConfig) -> RelayerResult<LocalWallet> {
        if let Some(path) = &config.keystore_path {
            let password_env = config
                .keystore_password_env
                .as_deref()
                .unwrap_or("RELAYER_KEYSTORE_PASSWORD");
            let password = std::env::var(password_env)
                .map_err(|_| RelayerError::Wallet("Missing keystore password".into()))?;
            return LocalWallet::decrypt_keystore(path, password)
                .map_err(|_| RelayerError::Wallet("Failed to decrypt keystore".into()));
        }

        let key_env = config
            .private_key_env
            .as_deref()
            .unwrap_or("RELAYER_PRIVATE_KEY");
        let key = std::env::var(key_env)
            .map_err(|_| RelayerError::Wallet("Missing private key".into()))?;
        key.parse()
            .map_err(|_| RelayerError::Wallet("Invalid private key".into()))
    }

    /// Submit a resolve_dependency transaction to the chain the leg is buffered on.
    pub async fn submit_resolve(&self, pending_tx: &PendingTransaction) -> RelayerResult<H256> {
        let chain_id = pending_tx.origin_chain;
        let data = encode_resolve_dependency(&pending_tx.tx_id);
        self.submit_calldata(chain_id, &pending_tx.tx_id, data)
            .await
    }

    /// Submit a mark_transaction_executed(bytes32) call.
    pub async fn submit_execute(&self, pending_tx: &PendingTransaction) -> RelayerResult<H256> {
        let chain_id = pending_tx.origin_chain;
        let data = encode_mark_transaction_executed(&pending_tx.tx_id);
        self.submit_calldata(chain_id, &pending_tx.tx_id, data)
            .await
    }

    /// Submit an expire_swap_group(bytes32) call.
    pub async fn submit_expire_group(
        &self,
        chain_id: u64,
        group_id: &[u8; 32],
    ) -> RelayerResult<H256> {
        let data = encode_expire_swap_group(group_id);
        self.submit_calldata(chain_id, group_id, data).await
    }

    async fn submit_calldata(
        &self,
        chain_id: u64,
        record_id: &[u8; 32],
        data: Vec<u8>,
    ) -> RelayerResult<H256> {
        let provider = self.chain_manager.get_provider(chain_id)?;

        let nonce = self.nonce_manager.get_nonce(chain_id).await?;
        let gas_limit = self.gas_estimator.estimate_resolve_gas(&provider).await?;
        let gas_price = self.gas_estimator.get_gas_price(&provider).await?;
        let tx = build_call_tx(&provider, data, nonce, gas_limit, &gas_price)?;

        let tx_hash = self.send_with_retry(chain_id, tx, nonce).await?;

        self.nonce_manager
            .mark_pending(chain_id, nonce, &format!("{:?}", tx_hash))
            .await?;
        self.state_manager
            .record_submission(record_id, chain_id, &format!("{:?}", tx_hash))
            .await?;
        crate::metrics::record_tx_submitted(chain_id);

        Ok(tx_hash)
    }

    /// Send transaction with retry logic
    async fn send_with_retry(
        &self,
        chain_id: u64,
        tx: TypedTransaction,
        nonce: u64,
    ) -> RelayerResult<H256> {
        let provider = self.chain_manager.get_provider(chain_id)?;
        let wallet = self.wallet.clone().with_chain_id(chain_id);

        let mut attempts = 0;
        let max_attempts = self.config.max_retries;
        let mut last_error = None;

        while attempts < max_attempts {
            attempts += 1;

            // Sign transaction
            let signed_tx = match wallet.sign_transaction(&tx).await {
                Ok(sig) => tx.rlp_signed(&sig),
                Err(e) => {
                    error!("Failed to sign transaction: {}", e);
                    last_error = Some(RelayerError::Wallet(e.to_string()));
                    continue;
                }
            };

            // Send with timeout
            let send_timeout = Duration::from_secs(30);
            let result = timeout(
                send_timeout,
                provider.http().send_raw_transaction(signed_tx),
            )
            .await;

            match result {
                Ok(Ok(pending_tx)) => {
                    let tx_hash = pending_tx.tx_hash();
                    info!(
                        "Transaction sent: {:?} (attempt {}/{})",
                        tx_hash, attempts, max_attempts
                    );
                    return Ok(tx_hash);
                }
                Ok(Err(e)) => {
                    let error_msg = e.to_string();

                    // Check for specific error types
                    if error_msg.contains("nonce too low") {
                        warn!("Nonce too low, syncing and retrying");
                        self.nonce_manager.sync(chain_id, &provider).await?;
                        // Get new nonce and rebuild tx
                        // For simplicity, we'll just fail here
                        return Err(RelayerError::Nonce {
                            chain_id,
                            message: "Nonce too low".to_string(),
                        });
                    } else if error_msg.contains("replacement transaction underpriced") {
                        warn!("Transaction underpriced, increasing gas");
                        // Would rebuild tx with higher gas
                    } else if error_msg.contains("insufficient funds") {
                        return Err(RelayerError::InsufficientBalance {
                            chain_id,
                            have: "unknown".to_string(),
                            need: "unknown".to_string(),
                        });
                    }

                    last_error = Some(RelayerError::Transaction(error_msg));
                }
                Err(_) => {
                    warn!("Transaction send timeout (attempt {})", attempts);
                    last_error = Some(RelayerError::Timeout {
                        operation: "send transaction".to_string(),
                    });
                }
            }

            // Wait before retry
            if attempts < max_attempts {
                tokio::time::sleep(Duration::from_millis(self.config.retry_delay_ms)).await;
            }
        }

        // Release nonce on failure
        self.nonce_manager.release_nonce(chain_id, nonce).await?;

        Err(last_error.unwrap_or(RelayerError::Transaction("Unknown error".to_string())))
    }

    /// Speed up a stuck transaction
    #[allow(dead_code)] // Scaffolded stuck-tx handling; not yet wired.
    pub async fn speed_up(
        &self,
        chain_id: u64,
        nonce: u64,
        original_tx: &TypedTransaction,
    ) -> RelayerResult<H256> {
        let provider = self.chain_manager.get_provider(chain_id)?;

        // Get current gas price and increase by 25%
        let current_gas = self.gas_estimator.get_gas_price(&provider).await?;
        let new_gas = self.gas_estimator.speed_up_gas_price(&current_gas, 125);

        // Rebuild tx with higher gas
        let new_tx = self.rebuild_tx_with_gas(original_tx, &new_gas)?;

        info!("Speeding up stuck transaction with nonce {}", nonce);
        self.send_with_retry(chain_id, new_tx, nonce).await
    }

    /// Rebuild transaction with new gas price
    #[allow(dead_code)] // Scaffolded stuck-tx handling; not yet wired.
    fn rebuild_tx_with_gas(
        &self,
        tx: &TypedTransaction,
        gas_price: &GasPrice,
    ) -> RelayerResult<TypedTransaction> {
        // Extract common fields
        let to = tx.to().cloned();
        let data = tx.data().cloned();
        let nonce = tx.nonce().cloned();
        let gas = tx.gas().cloned();

        match gas_price {
            GasPrice::Legacy(price) => {
                let mut new_tx = TransactionRequest::new();
                if let Some(NameOrAddress::Address(addr)) = to {
                    new_tx = new_tx.to(addr);
                }
                if let Some(data) = data {
                    new_tx = new_tx.data(data);
                }
                if let Some(nonce) = nonce {
                    new_tx = new_tx.nonce(nonce);
                }
                if let Some(gas) = gas {
                    new_tx = new_tx.gas(gas);
                }
                new_tx = new_tx.gas_price(*price);
                Ok(TypedTransaction::Legacy(new_tx))
            }
            GasPrice::Eip1559 {
                max_fee_per_gas,
                max_priority_fee_per_gas,
            } => {
                let mut new_tx = Eip1559TransactionRequest::new();
                if let Some(NameOrAddress::Address(addr)) = to {
                    new_tx = new_tx.to(addr);
                }
                if let Some(data) = data {
                    new_tx = new_tx.data(data);
                }
                if let Some(nonce) = nonce {
                    new_tx = new_tx.nonce(nonce);
                }
                if let Some(gas) = gas {
                    new_tx = new_tx.gas(gas);
                }
                new_tx = new_tx
                    .max_fee_per_gas(*max_fee_per_gas)
                    .max_priority_fee_per_gas(*max_priority_fee_per_gas);
                Ok(TypedTransaction::Eip1559(new_tx))
            }
        }
    }

    /// Get wallet balance on a chain
    #[allow(dead_code)] // Scaffolded balance monitoring; not yet wired.
    pub async fn get_balance(&self, chain_id: u64) -> RelayerResult<U256> {
        let provider = self.chain_manager.get_provider(chain_id)?;
        provider
            .http()
            .get_balance(self.wallet.address(), None)
            .await
            .map_err(|e| RelayerError::ChainConnection {
                chain_id,
                message: e.to_string(),
            })
    }

    /// Get wallet address
    #[allow(dead_code)] // Scaffolded; not yet wired.
    pub fn wallet_address(&self) -> Address {
        self.wallet.address()
    }
}

/// Build a contract call transaction to the configured buffer contract.
pub fn build_call_tx(
    provider: &crate::chain::ChainProvider,
    data: Vec<u8>,
    nonce: u64,
    gas_limit: U256,
    gas_price: &GasPrice,
) -> RelayerResult<TypedTransaction> {
    let contract_address: Address = provider
        .contract_address()
        .parse()
        .map_err(|e| RelayerError::Config(format!("Invalid contract address: {}", e)))?;

    let mut tx = TransactionRequest::new()
        .to(contract_address)
        .data(data.clone())
        .nonce(nonce)
        .gas(gas_limit);

    let typed_tx = match gas_price {
        GasPrice::Legacy(price) => {
            tx = tx.gas_price(*price);
            TypedTransaction::Legacy(tx)
        }
        GasPrice::Eip1559 {
            max_fee_per_gas,
            max_priority_fee_per_gas,
        } => {
            let eip1559_tx = Eip1559TransactionRequest::new()
                .to(contract_address)
                .data(data)
                .nonce(nonce)
                .gas(gas_limit)
                .max_fee_per_gas(*max_fee_per_gas)
                .max_priority_fee_per_gas(*max_priority_fee_per_gas);
            TypedTransaction::Eip1559(eip1559_tx)
        }
    };

    Ok(typed_tx)
}

#[cfg(test)]
mod tests {
    use super::{
        encode_expire_swap_group, encode_mark_transaction_executed, encode_resolve_dependency,
    };

    use super::{TransactionSender, WalletConfig};
    use ethers::signers::{LocalWallet, Signer};

    #[test]
    fn configured_keystore_takes_precedence_and_fails_closed() {
        let config: WalletConfig = toml::from_str(
            r#"
            keystore_path = "tests/fixtures/wallet.json"
            keystore_password_env = "TESSERACT_TEST_PASSWORD"
            private_key_env = "TESSERACT_TEST_FALLBACK"
            "#,
        )
        .unwrap();
        std::env::set_var("TESSERACT_TEST_FALLBACK", "42".repeat(32));
        std::env::set_var("TESSERACT_TEST_PASSWORD", "fixture-password");
        let wallet = TransactionSender::load_wallet(&config);
        std::env::set_var("TESSERACT_TEST_PASSWORD", "wrong-password");
        let failed = TransactionSender::load_wallet(&config);
        std::env::remove_var("TESSERACT_TEST_PASSWORD");
        std::env::remove_var("TESSERACT_TEST_FALLBACK");

        assert_eq!(
            wallet.unwrap().address(),
            "6ee9a296f5d5f1a995814773cd75895fa64b5e9d"
                .parse::<ethers::types::Address>()
                .unwrap()
        );
        assert!(failed.is_err());
    }

    #[test]
    fn loads_private_key_from_configured_env() {
        let config: WalletConfig =
            toml::from_str(r#"private_key_env = "TESSERACT_TEST_KEY""#).unwrap();
        let key = "24".repeat(32);
        std::env::set_var("TESSERACT_TEST_KEY", &key);
        let wallet = TransactionSender::load_wallet(&config);
        std::env::remove_var("TESSERACT_TEST_KEY");

        assert_eq!(
            wallet.unwrap().address(),
            key.parse::<LocalWallet>().unwrap().address()
        );
    }

    #[test]
    fn resolve_dependency_calldata_matches_selector_and_tx_id() {
        let tx_id = [0x42u8; 32];
        let calldata = encode_resolve_dependency(&tx_id);

        let expected_selector = &ethers::utils::keccak256(b"resolve_dependency(bytes32)")[..4];
        assert_eq!(&calldata[..4], expected_selector);
        assert_eq!(&calldata[4..], &tx_id[..]);
        assert_eq!(calldata.len(), 36);
    }

    #[test]
    fn mark_transaction_executed_calldata_matches_selector_and_tx_id() {
        let tx_id = [0x11u8; 32];
        let calldata = encode_mark_transaction_executed(&tx_id);
        let expected_selector =
            &ethers::utils::keccak256(b"mark_transaction_executed(bytes32)")[..4];
        assert_eq!(&calldata[..4], expected_selector);
        assert_eq!(&calldata[4..], &tx_id[..]);
        assert_eq!(calldata.len(), 36);
    }

    #[test]
    fn expire_swap_group_calldata_matches_selector_and_group_id() {
        let group_id = [0x99u8; 32];
        let calldata = encode_expire_swap_group(&group_id);
        let expected_selector = &ethers::utils::keccak256(b"expire_swap_group(bytes32)")[..4];
        assert_eq!(&calldata[..4], expected_selector);
        assert_eq!(&calldata[4..], &group_id[..]);
        assert_eq!(calldata.len(), 36);
    }
}
