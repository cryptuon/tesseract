//! Main coordination engine for cross-chain transaction orchestration

use super::dependency::{DependencyGraph, PendingTransaction, TransactionState};
use crate::chain::ChainManager;
use crate::config::{RelayerConfig, WalletConfig};
use crate::error::RelayerResult;
use crate::events::ContractEvent;
use crate::state::StateManager;
use crate::tx::{TransactionSender, TxSubmitter};

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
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
#[derive(Debug, Default, Clone)]
struct TxMetadata {
    dependency_id: Option<[u8; 32]>,
    swap_group_id: Option<[u8; 32]>,
    creation_block: u64,
    expiry: u64,
    swap_group_total: u64,
    needs_reveal: bool,
    revealed: bool,
}

pub struct CoordinationEngine {
    /// Chain manager for multi-chain access
    chain_manager: Arc<ChainManager>,
    /// State manager for persistence
    state_manager: Arc<StateManager>,
    /// Dependency graph
    dependency_graph: Arc<DependencyGraph>,
    /// Transaction sender
    tx_sender: Arc<dyn TxSubmitter>,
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
        wallet_config: &WalletConfig,
    ) -> RelayerResult<Self> {
        let dependency_graph = Arc::new(DependencyGraph::new());
        let tx_sender = Arc::new(
            TransactionSender::new(
                chain_manager.clone(),
                state_manager.clone(),
                config.clone(),
                wallet_config,
            )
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

            ContractEvent::TransactionRevealed {
                chain_id, tx_id, ..
            } => {
                self.handle_transaction_revealed(chain_id, tx_id).await?;
            }

            ContractEvent::TransactionFailed {
                chain_id,
                block_number,
                tx_hash,
                tx_id,
                reason,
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
    #[allow(clippy::too_many_arguments)]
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
        let meta = self.fetch_tx_metadata(origin_chain, &tx_id).await;

        let pending_tx = PendingTransaction {
            tx_id,
            origin_chain,
            target_chain,
            dependency_id: meta.dependency_id,
            swap_group_id: meta.swap_group_id,
            state: TransactionState::Buffered,
            created_at: timestamp,
            creation_block: meta.creation_block,
            expiry: meta.expiry,
            swap_group_total: meta.swap_group_total,
            needs_reveal: meta.needs_reveal,
            revealed: meta.revealed,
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

    /// Handle a commit-reveal payload reveal.
    async fn handle_transaction_revealed(
        &self,
        chain_id: u64,
        tx_id: [u8; 32],
    ) -> RelayerResult<()> {
        info!(
            "Transaction revealed: {} on chain {}",
            hex::encode(tx_id),
            chain_id
        );
        self.dependency_graph.mark_revealed(&tx_id).await;
        Ok(())
    }

    /// Fetch dependency/swap-group metadata for a buffered tx from the origin chain.
    async fn fetch_tx_metadata(&self, origin_chain: u64, tx_id: &[u8; 32]) -> TxMetadata {
        let provider = match self.chain_manager.get_provider(origin_chain) {
            Ok(p) => p,
            Err(e) => {
                warn!("No provider for chain {}: {}", origin_chain, e);
                return TxMetadata::default();
            }
        };

        match provider.get_buffered_transaction(tx_id).await {
            Ok(info) => {
                let dependency_id = if info.dependency_tx_id == [0u8; 32] {
                    None
                } else {
                    Some(info.dependency_tx_id)
                };
                let swap_group_id = if info.swap_group_id == [0u8; 32] {
                    None
                } else {
                    Some(info.swap_group_id)
                };
                let swap_group_total = if let Some(group) = swap_group_id {
                    provider.get_swap_group_count(&group).await.unwrap_or(0)
                } else {
                    0
                };
                let needs_reveal = info.commitment_hash != [0u8; 32];
                let revealed = if needs_reveal {
                    provider.get_reveal(tx_id).await.unwrap_or(false)
                } else {
                    false
                };
                TxMetadata {
                    dependency_id,
                    swap_group_id,
                    creation_block: info.creation_block,
                    expiry: info.expiry,
                    swap_group_total,
                    needs_reveal,
                    revealed,
                }
            }
            Err(e) => {
                warn!(
                    "Failed to fetch buffered tx {} on chain {}: {}",
                    hex::encode(tx_id),
                    origin_chain,
                    e
                );
                TxMetadata::default()
            }
        }
    }

    /// Process pending transactions
    async fn process_pending(&self) -> RelayerResult<()> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();

        for chain_id in self.chain_manager.connected_chains() {
            let current_block = match self.chain_manager.get_provider(chain_id) {
                Ok(p) => p.get_block_number().await.unwrap_or(0),
                Err(_) => 0,
            };
            process_chain_actions(
                self.dependency_graph.as_ref(),
                self.tx_sender.as_ref(),
                chain_id,
                current_block,
                now,
            )
            .await;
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

async fn process_chain_actions(
    dependency_graph: &DependencyGraph,
    tx_sender: &dyn TxSubmitter,
    chain_id: u64,
    current_block: u64,
    now: u64,
) {
    // 1) Resolve buffered legs whose dependency is satisfied and delay elapsed.
    let resolvable = dependency_graph
        .get_resolvable_for_chain(chain_id, current_block, now)
        .await;
    for tx in resolvable {
        match tx_sender.submit_resolve(&tx).await {
            Ok(tx_hash) => {
                dependency_graph.mark_resolve_submitted(&tx.tx_id).await;
                info!(
                    event = "transaction_submitted",
                    tx_id = %hex::encode(tx.tx_id),
                    chain = chain_id,
                    tx_hash = %tx_hash,
                    "Submitted resolve for {} on chain {}: {:?}",
                    hex::encode(tx.tx_id),
                    chain_id,
                    tx_hash
                );
            }
            Err(e) => {
                if e.is_retryable() {
                    warn!(
                        event = "transaction_submission_retry",
                        tx_id = %hex::encode(tx.tx_id),
                        chain = chain_id,
                        error = %e,
                        "Retryable resolve submit for {}: {}",
                        hex::encode(tx.tx_id),
                        e
                    );
                } else {
                    error!(
                        event = "transaction_submission_failed",
                        tx_id = %hex::encode(tx.tx_id),
                        chain = chain_id,
                        error = %e,
                        "Failed to submit resolve for {}: {}",
                        hex::encode(tx.tx_id),
                        e
                    );
                    dependency_graph.mark_failed(&tx.tx_id).await;
                }
            }
        }
    }

    // 2) Execute ready legs once the full group is ready.
    let executable = dependency_graph.get_executable_for_chain(chain_id).await;
    for tx in executable {
        match tx_sender.submit_execute(&tx).await {
            Ok(tx_hash) => {
                dependency_graph.mark_execute_submitted(&tx.tx_id).await;
                info!(
                    event = "transaction_submitted",
                    tx_id = %hex::encode(tx.tx_id),
                    chain = chain_id,
                    tx_hash = %tx_hash,
                    "Submitted execute for {} on chain {}: {:?}",
                    hex::encode(tx.tx_id),
                    chain_id,
                    tx_hash
                );
            }
            Err(e) => {
                if e.is_retryable() {
                    warn!(
                        event = "transaction_submission_retry",
                        tx_id = %hex::encode(tx.tx_id),
                        chain = chain_id,
                        error = %e,
                        "Retryable execute submit for {}: {}",
                        hex::encode(tx.tx_id),
                        e
                    );
                } else {
                    error!(
                        event = "transaction_submission_failed",
                        tx_id = %hex::encode(tx.tx_id),
                        chain = chain_id,
                        error = %e,
                        "Failed to submit execute for {}: {}",
                        hex::encode(tx.tx_id),
                        e
                    );
                    dependency_graph.mark_failed(&tx.tx_id).await;
                }
            }
        }
    }

    // 3) Expire groups past expiry.
    let expirable = dependency_graph
        .get_expirable_groups_for_chain(chain_id, now)
        .await;
    for tx in expirable {
        if let Some(group_id) = tx.swap_group_id {
            match tx_sender.submit_expire_group(chain_id, &group_id).await {
                Ok(tx_hash) => {
                    dependency_graph
                        .mark_group_expired(&group_id, chain_id)
                        .await;
                    info!(
                        event = "transaction_submitted",
                        swap_group_id = %hex::encode(group_id),
                        chain = chain_id,
                        tx_hash = %tx_hash,
                        "Submitted expire for group {} on chain {}: {:?}",
                        hex::encode(group_id),
                        chain_id,
                        tx_hash
                    );
                }
                Err(e) => {
                    if e.is_retryable() {
                        warn!(
                            event = "transaction_submission_retry",
                            swap_group_id = %hex::encode(group_id),
                            chain = chain_id,
                            error = %e,
                            "Retryable expire submit for group {}: {}",
                            hex::encode(group_id),
                            e
                        );
                    } else {
                        error!(
                            event = "transaction_submission_failed",
                            swap_group_id = %hex::encode(group_id),
                            chain = chain_id,
                            error = %e,
                            "Failed to submit expire for group {}: {}",
                            hex::encode(group_id),
                            e
                        );
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{process_chain_actions, resolve_chain_for_rollup};
    use crate::coordination::dependency::{DependencyGraph, PendingTransaction, TransactionState};
    use crate::error::RelayerResult;
    use crate::tx::TxSubmitter;
    use ethers::types::{Address, H256};
    use std::str::FromStr;
    use std::sync::Arc;
    use tokio::sync::Mutex;

    #[derive(Default)]
    struct MockSender {
        resolves: Mutex<Vec<(u64, [u8; 32])>>,
        executes: Mutex<Vec<(u64, [u8; 32])>>,
        expires: Mutex<Vec<(u64, [u8; 32])>>,
    }

    impl MockSender {
        async fn resolve_calls(&self) -> Vec<(u64, [u8; 32])> {
            self.resolves.lock().await.clone()
        }
        async fn execute_calls(&self) -> Vec<(u64, [u8; 32])> {
            self.executes.lock().await.clone()
        }
        async fn expire_calls(&self) -> Vec<(u64, [u8; 32])> {
            self.expires.lock().await.clone()
        }
    }

    impl TxSubmitter for MockSender {
        fn submit_resolve<'a>(
            &'a self,
            pending_tx: &'a PendingTransaction,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = RelayerResult<H256>> + Send + 'a>>
        {
            Box::pin(async move {
                self.resolves
                    .lock()
                    .await
                    .push((pending_tx.origin_chain, pending_tx.tx_id));
                Ok(H256::zero())
            })
        }

        fn submit_execute<'a>(
            &'a self,
            pending_tx: &'a PendingTransaction,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = RelayerResult<H256>> + Send + 'a>>
        {
            Box::pin(async move {
                self.executes
                    .lock()
                    .await
                    .push((pending_tx.origin_chain, pending_tx.tx_id));
                Ok(H256::zero())
            })
        }

        fn submit_expire_group<'a>(
            &'a self,
            chain_id: u64,
            group_id: &'a [u8; 32],
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = RelayerResult<H256>> + Send + 'a>>
        {
            Box::pin(async move {
                self.expires.lock().await.push((chain_id, *group_id));
                Ok(H256::zero())
            })
        }
    }

    fn tx(id: u8, origin: u64, state: TransactionState) -> PendingTransaction {
        PendingTransaction {
            tx_id: [id; 32],
            origin_chain: origin,
            target_chain: 99,
            dependency_id: None,
            swap_group_id: None,
            state,
            created_at: 0,
            creation_block: 10,
            expiry: 1_000,
            swap_group_total: 0,
            needs_reveal: false,
            revealed: false,
        }
    }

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

    #[tokio::test]
    async fn buffered_leg_resolves_once_after_delay_on_origin_chain() {
        let graph = DependencyGraph::new();
        let mut t = tx(1, 10, TransactionState::Buffered);
        t.target_chain = 20; // must NOT be used
        t.creation_block = 50;
        let id = t.tx_id;
        graph.add_transaction(t).await;
        let sender = Arc::new(MockSender::default());

        process_chain_actions(&graph, sender.as_ref(), 10, 51, 0).await;
        assert!(sender.resolve_calls().await.is_empty());

        process_chain_actions(&graph, sender.as_ref(), 10, 52, 0).await;
        assert_eq!(sender.resolve_calls().await, vec![(10, id)]);

        // already ResolveSubmitted -> no second resolve
        process_chain_actions(&graph, sender.as_ref(), 10, 53, 0).await;
        assert_eq!(sender.resolve_calls().await.len(), 1);
        assert!(sender.execute_calls().await.is_empty());
    }

    #[tokio::test]
    async fn execute_only_after_all_group_members_ready() {
        let graph = DependencyGraph::new();
        let group = [7u8; 32];
        let mut a = tx(1, 10, TransactionState::Ready);
        a.swap_group_id = Some(group);
        a.swap_group_total = 2;
        let mut b = tx(2, 10, TransactionState::Buffered);
        b.swap_group_id = Some(group);
        b.swap_group_total = 2;
        graph.add_transaction(a.clone()).await;
        graph.add_transaction(b.clone()).await;
        let sender = Arc::new(MockSender::default());

        process_chain_actions(&graph, sender.as_ref(), 10, 100, 0).await;
        assert!(sender.execute_calls().await.is_empty());

        graph.mark_ready(&b.tx_id).await;
        process_chain_actions(&graph, sender.as_ref(), 10, 100, 0).await;
        let mut calls = sender.execute_calls().await;
        calls.sort_by_key(|c| c.1);
        assert_eq!(calls, vec![(10, a.tx_id), (10, b.tx_id)]);

        // no duplicate execute after submission marked
        process_chain_actions(&graph, sender.as_ref(), 10, 100, 0).await;
        assert_eq!(sender.execute_calls().await.len(), 2);
    }

    #[tokio::test]
    async fn expired_group_gets_one_expire_call() {
        let graph = DependencyGraph::new();
        let group = [9u8; 32];
        let mut a = tx(1, 10, TransactionState::Buffered);
        a.swap_group_id = Some(group);
        a.swap_group_total = 2;
        a.expiry = 100;
        let mut b = tx(2, 10, TransactionState::Ready);
        b.swap_group_id = Some(group);
        b.swap_group_total = 2;
        b.expiry = 100;
        // Second-chain leg must not be expired by a chain-10 expire call.
        let mut c = tx(3, 20, TransactionState::Buffered);
        c.swap_group_id = Some(group);
        c.swap_group_total = 3;
        c.expiry = 100;
        let c_id = c.tx_id;
        graph.add_transaction(a).await;
        graph.add_transaction(b).await;
        graph.add_transaction(c).await;
        let sender = Arc::new(MockSender::default());

        process_chain_actions(&graph, sender.as_ref(), 10, 100, 101).await;
        assert_eq!(sender.expire_calls().await, vec![(10, group)]);
        assert_eq!(
            graph.get_transaction(&c_id).await.unwrap().state,
            TransactionState::Buffered
        );

        // marked expired => no second call
        process_chain_actions(&graph, sender.as_ref(), 10, 100, 102).await;
        assert_eq!(sender.expire_calls().await.len(), 1);
    }

    #[tokio::test]
    async fn expired_group_only_expires_origin_chain_legs() {
        let graph = DependencyGraph::new();
        let group = [9u8; 32];
        let mut a = tx(1, 10, TransactionState::Buffered);
        a.swap_group_id = Some(group);
        a.swap_group_total = 2;
        a.expiry = 100;
        let mut b = tx(2, 20, TransactionState::Buffered);
        b.swap_group_id = Some(group);
        b.swap_group_total = 2;
        b.expiry = 100;
        let a_id = a.tx_id;
        let b_id = b.tx_id;
        graph.add_transaction(a).await;
        graph.add_transaction(b).await;
        let sender = Arc::new(MockSender::default());

        process_chain_actions(&graph, sender.as_ref(), 10, 100, 101).await;
        assert_eq!(sender.expire_calls().await, vec![(10, group)]);

        let a_state = graph.get_transaction(&a_id).await.unwrap().state;
        let b_state = graph.get_transaction(&b_id).await.unwrap().state;
        assert_eq!(a_state, TransactionState::Expired);
        assert_eq!(b_state, TransactionState::Buffered);
    }

    #[tokio::test]
    async fn committed_leg_waits_for_reveal_then_resolves_once() {
        let graph = DependencyGraph::new();
        let mut t = tx(1, 10, TransactionState::Buffered);
        t.needs_reveal = true;
        t.revealed = false;
        t.creation_block = 50;
        let id = t.tx_id;
        graph.add_transaction(t).await;
        let sender = Arc::new(MockSender::default());

        process_chain_actions(&graph, sender.as_ref(), 10, 52, 0).await;
        assert!(
            sender.resolve_calls().await.is_empty(),
            "must not resolve before reveal"
        );

        graph.mark_revealed(&id).await;
        process_chain_actions(&graph, sender.as_ref(), 10, 52, 0).await;
        assert_eq!(sender.resolve_calls().await, vec![(10, id)]);

        process_chain_actions(&graph, sender.as_ref(), 10, 53, 0).await;
        assert_eq!(sender.resolve_calls().await.len(), 1, "must not re-resolve");
    }

    #[tokio::test]
    async fn terminal_states_never_emit_calls() {
        let graph = DependencyGraph::new();
        let mut executed = tx(1, 10, TransactionState::Executed);
        executed.creation_block = 1;
        let mut failed = tx(2, 10, TransactionState::Failed);
        failed.creation_block = 1;
        let mut expired = tx(3, 10, TransactionState::Expired);
        expired.creation_block = 1;
        graph.add_transaction(executed).await;
        graph.add_transaction(failed).await;
        graph.add_transaction(expired).await;
        let sender = Arc::new(MockSender::default());

        process_chain_actions(&graph, sender.as_ref(), 10, 999, 9999).await;
        assert!(sender.resolve_calls().await.is_empty());
        assert!(sender.execute_calls().await.is_empty());
        assert!(sender.expire_calls().await.is_empty());
    }
}
