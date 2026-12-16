//! Main coordination engine for cross-chain transaction orchestration

use super::dependency::{DependencyGraph, PendingTransaction, TransactionState};
use crate::chain::ChainManager;
use crate::config::RelayerConfig;
use crate::error::RelayerResult;
use crate::events::ContractEvent;
use crate::state::StateManager;
use crate::tx::TransactionSender;

use std::sync::Arc;
use tokio::sync::RwLock;
use tokio::time::{interval, Duration};
use tracing::{debug, error, info, warn};

/// Map a rollup/contract address to a configured chain ID.
pub fn resolve_chain_for_rollup(
    rollup: &ethers::types::Address,
    chains: &[(u64, String, String)],
) -> Option<u64> {
    let needle = format!("{:?}", rollup).to_lowercase();
    chains.iter().find_map(|(id, contract, coordinator)| {
        if contract.to_lowercase() == needle || coordinator.to_lowercase() == needle {
            Some(*id)
        } else {
            None
        }
    })
}

/// Cross-chain coordination engine
pub struct CoordinationEngine {
    /// Chain manager for multi-chain access
    chain_manager: Arc<ChainManager>,
    /// State manager for persistence
    state_manager: Arc<StateManager>,
    /// Dependency graph
    dependency_graph: Arc<DependencyGraph>,
    /// Transaction sender
    tx_sender: Arc<TransactionSender>,
    /// Configuration
    config: RelayerConfig,
    /// Shutdown flag
    shutdown: Arc<RwLock<bool>>,
}

impl CoordinationEngine {
    /// Create a new coordination engine
    pub async fn new(
        chain_manager: Arc<ChainManager>,
        state_manager: Arc<StateManager>,
        config: RelayerConfig,
    ) -> RelayerResult<Self> {
        let dependency_graph = Arc::new(DependencyGraph::new());
        let tx_sender = Arc::new(
            TransactionSender::new(chain_manager.clone(), state_manager.clone(), config.clone())
                .await?,
        );

        // Load pending transactions from database
        let pending = state_manager.get_pending_transactions().await?;
        for tx in pending {
            dependency_graph.add_transaction(tx).await;
        }

        Ok(Self {
            chain_manager,
            state_manager,
            dependency_graph,
            tx_sender,
            config,
            shutdown: Arc::new(RwLock::new(false)),
        })
    }

    /// Main coordination loop
    pub async fn run(&self) -> RelayerResult<()> {
        // Subscribe to events from all chains
        let mut event_rx = self.chain_manager.subscribe_events();

        // Processing interval
        let mut process_interval = interval(Duration::from_millis(self.config.poll_interval_ms));

        // Cleanup interval
        let mut cleanup_interval = interval(Duration::from_secs(300)); // 5 minutes

        info!("Coordination engine started");

        loop {
            if *self.shutdown.read().await {
                break;
            }

            tokio::select! {
                // Process incoming events
                Ok(event) = event_rx.recv() => {
                    if let Err(e) = self.handle_event(event).await {
                        error!("Error handling event: {}", e);
                    }
                }

                // Periodic processing of pending transactions
                _ = process_interval.tick() => {
                    if let Err(e) = self.process_pending().await {
                        error!("Error processing pending transactions: {}", e);
                    }
                }

                // Periodic cleanup
                _ = cleanup_interval.tick() => {
                    self.cleanup().await;
                }
            }
        }

        info!("Coordination engine stopped");
        Ok(())
    }

    /// Handle an incoming contract event
    async fn handle_event(&self, event: ContractEvent) -> RelayerResult<()> {
        debug!("Handling event: {:?}", event.name());

        match event {
            ContractEvent::TransactionBuffered {
                chain_id,
                tx_id,
                origin_rollup,
                target_rollup,
                timestamp,
                block_number,
                tx_hash,
                ..
            } => {
                self.handle_transaction_buffered(
                    chain_id,
                    tx_id,
                    origin_rollup,
                    target_rollup,
                    timestamp,
                    block_number,
                    tx_hash,
                )
                .await?;
            }

            ContractEvent::TransactionReady {
                chain_id,
                tx_id,
                block_number,
                tx_hash,
                ..
            } => {
                self.handle_transaction_ready(chain_id, tx_id, block_number, tx_hash)
                    .await?;
            }

            ContractEvent::TransactionFailed {
                chain_id,
                tx_id,
                reason,
                block_number,
                tx_hash,
                ..
            } => {
                self.dependency_graph.mark_failed(&tx_id).await;
                warn!(
                    event = "transaction_failed",
                    tx_id = %hex::encode(tx_id),
                    chain = chain_id,
                    block = block_number,
                    tx_hash = %tx_hash,
                    reason = %reason,
                    "Transaction failed"
                );
            }

            ContractEvent::SwapGroupCreated {
                chain_id,
                swap_group_id,
                block_number,
                tx_hash,
                ..
            } => {
                info!(
                    event = "swap_observed",
                    swap_group_id = %hex::encode(swap_group_id),
                    chain = chain_id,
                    block = block_number,
                    tx_hash = %tx_hash,
                    "Swap group observed"
                );
            }

            ContractEvent::EmergencyPause { chain_id, .. } => {
                warn!("Contract paused on chain {}", chain_id);
                crate::metrics::record_contract_paused(chain_id);
            }

            ContractEvent::EmergencyUnpause { chain_id, .. } => {
                info!("Contract unpaused on chain {}", chain_id);
                crate::metrics::record_contract_unpaused(chain_id);
            }

            _ => {
                // Other events logged but not actioned
                debug!("Unhandled event type: {}", event.name());
            }
        }

        Ok(())
    }

    /// Handle new buffered transaction
    async fn handle_transaction_buffered(
        &self,
        origin_chain: u64,
        tx_id: [u8; 32],
        _origin_rollup: ethers::types::Address,
        target_rollup: ethers::types::Address,
        timestamp: u64,
        block_number: u64,
        tx_hash: ethers::types::H256,
    ) -> RelayerResult<()> {
        info!(
            event = "transaction_buffered",
            tx_id = %hex::encode(tx_id),
            chain = origin_chain,
            block = block_number,
            tx_hash = %tx_hash,
            "New transaction buffered"
        );

        let target_chain = self.resolve_target_chain(&target_rollup)?;
        let (dependency_id, swap_group_id) = self.fetch_tx_metadata(origin_chain, &tx_id).await;

        let pending_tx = PendingTransaction {
            tx_id,
            origin_chain,
            target_chain,
            dependency_id,
            swap_group_id,
            state: TransactionState::Buffered,
            created_at: timestamp,
        };

        self.dependency_graph
            .add_transaction(pending_tx.clone())
            .await;
        self.state_manager
            .store_pending_transaction(&pending_tx)
            .await?;

        crate::metrics::record_transaction_buffered(origin_chain);
        Ok(())
    }

    /// Handle transaction marked ready
    async fn handle_transaction_ready(
        &self,
        chain_id: u64,
        tx_id: [u8; 32],
        block_number: u64,
        tx_hash: ethers::types::H256,
    ) -> RelayerResult<()> {
        info!(
            event = "transaction_ready",
            tx_id = %hex::encode(tx_id),
            chain = chain_id,
            block = block_number,
            tx_hash = %tx_hash,
            "Transaction ready"
        );

        self.dependency_graph.mark_ready(&tx_id).await;
        Ok(())
    }

    /// Fetch dependency/swap-group metadata for a buffered tx from the origin chain.
    async fn fetch_tx_metadata(
        &self,
        origin_chain: u64,
        tx_id: &[u8; 32],
    ) -> (Option<[u8; 32]>, Option<[u8; 32]>) {
        let provider = match self.chain_manager.get_provider(origin_chain) {
            Ok(p) => p,
            Err(e) => {
                warn!("No provider for chain {}: {}", origin_chain, e);
                return (None, None);
            }
        };

        match provider.get_buffered_transaction(tx_id).await {
            Ok(info) => {
                let dep = if info.dependency_tx_id == [0u8; 32] {
                    None
                } else {
                    Some(info.dependency_tx_id)
                };
                let group = if info.swap_group_id == [0u8; 32] {
                    None
                } else {
                    Some(info.swap_group_id)
                };
                (dep, group)
            }
            Err(e) => {
                warn!(
                    "Failed to fetch buffered tx {} on chain {}: {}",
                    hex::encode(tx_id),
                    origin_chain,
                    e
                );
                (None, None)
            }
        }
    }

    /// Process pending transactions
    async fn process_pending(&self) -> RelayerResult<()> {
        // Get all ready transactions
        for chain_id in self.chain_manager.connected_chains() {
            let ready_txs = self.dependency_graph.get_ready_for_chain(chain_id).await;

            for tx in ready_txs {
                // Check if transaction is part of a swap group
                if let Some(group_id) = tx.swap_group_id {
                    // Wait for all swap group members to be ready
                    if !self.dependency_graph.is_swap_group_ready(&group_id).await {
                        continue;
                    }
                }

                // Submit the transaction
                match self.tx_sender.submit_resolve(&tx).await {
                    Ok(tx_hash) => {
                        self.dependency_graph.mark_submitted(&tx.tx_id).await;
                        info!(
                            event = "transaction_submitted",
                            tx_id = %hex::encode(tx.tx_id),
                            chain = chain_id,
                            tx_hash = %tx_hash,
                            "Submitted resolve transaction"
                        );
                    }
                    Err(e) => {
                        if e.is_retryable() {
                            warn!(
                                event = "transaction_submission_retry",
                                tx_id = %hex::encode(tx.tx_id),
                                chain = chain_id,
                                error = %e,
                                "Retryable error submitting transaction"
                            );
                        } else {
                            error!(
                                event = "transaction_submission_failed",
                                tx_id = %hex::encode(tx.tx_id),
                                chain = chain_id,
                                error = %e,
                                "Failed to submit transaction"
                            );
                            self.dependency_graph.mark_failed(&tx.tx_id).await;
                        }
                    }
                }
            }
        }

        Ok(())
    }

    /// Resolve target chain from a rollup/contract address.
    ///
    /// Matches configured contract/coordinator addresses (case-insensitive).
    /// Returns an error when no configured chain owns the rollup address.
    fn resolve_target_chain(&self, rollup: &ethers::types::Address) -> RelayerResult<u64> {
        let mut candidates = Vec::new();
        for id in self.chain_manager.connected_chains() {
            if let Ok(provider) = self.chain_manager.get_provider(id) {
                candidates.push((
                    id,
                    provider.contract_address().to_string(),
                    provider.coordinator_address().to_string(),
                ));
            }
        }
        resolve_chain_for_rollup(rollup, &candidates).ok_or_else(|| {
            crate::error::RelayerError::Config(format!(
                "unknown target rollup address: {:?}",
                rollup
            ))
        })
    }

    /// Cleanup old data
    async fn cleanup(&self) {
        // Clean up old transactions (24 hours)
        self.dependency_graph.cleanup(86400).await;

        // Clean up finality tracker caches
        for chain_id in self.chain_manager.connected_chains() {
            if let Ok(tracker) = self.chain_manager.get_finality_tracker(chain_id) {
                tracker.cleanup_cache(10000).await;
            }
        }
    }

    /// Stop the coordination engine
    pub async fn stop(&self) {
        *self.shutdown.write().await = true;
        info!("Coordination engine shutdown initiated");
    }
}

#[cfg(test)]
mod tests {
    use super::resolve_chain_for_rollup;
    use ethers::types::Address;
    use std::str::FromStr;

    #[test]
    fn resolve_target_chain_uses_configuration() {
        let rollup = Address::from_str("0x00000000000000000000000000000000000000aa").unwrap();
        let chains = vec![
            (
                1u64,
                "0x00000000000000000000000000000000000000bb".to_string(),
                "0x0".to_string(),
            ),
            (
                42161u64,
                "0x00000000000000000000000000000000000000aa".to_string(),
                "0x0".to_string(),
            ),
        ];
        assert_eq!(resolve_chain_for_rollup(&rollup, &chains), Some(42161));
    }

    #[test]
    fn resolve_target_chain_errors_on_unknown_rollup() {
        let rollup = Address::from_str("0x00000000000000000000000000000000000000cc").unwrap();
        let chains = vec![(
            1u64,
            "0x00000000000000000000000000000000000000aa".to_string(),
            "0x0".to_string(),
        )];
        assert_eq!(resolve_chain_for_rollup(&rollup, &chains), None);
    }
}
