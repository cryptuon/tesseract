//! Dependency graph for tracking cross-chain transaction dependencies

use std::collections::{HashMap, HashSet};
use tokio::sync::RwLock;

/// Transaction dependency tracking
#[derive(Debug, Clone)]
pub struct PendingTransaction {
    pub tx_id: [u8; 32],
    pub origin_chain: u64,
    pub target_chain: u64,
    pub dependency_id: Option<[u8; 32]>,
    pub swap_group_id: Option<[u8; 32]>,
    pub state: TransactionState,
    pub created_at: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TransactionState {
    Buffered,
    DependencyPending,
    Ready,
    Submitted,
    Finalized,
    Failed,
    Expired,
}

/// Dependency graph for managing cross-chain transaction relationships
pub struct DependencyGraph {
    /// All tracked transactions
    transactions: RwLock<HashMap<[u8; 32], PendingTransaction>>,
    /// Dependencies: tx_id -> set of transactions waiting on it
    dependents: RwLock<HashMap<[u8; 32], HashSet<[u8; 32]>>>,
    /// Swap groups: group_id -> set of transaction IDs
    swap_groups: RwLock<HashMap<[u8; 32], HashSet<[u8; 32]>>>,
}

impl DependencyGraph {
    pub fn new() -> Self {
        Self {
            transactions: RwLock::new(HashMap::new()),
            dependents: RwLock::new(HashMap::new()),
            swap_groups: RwLock::new(HashMap::new()),
        }
    }

    /// Add a new transaction to track
    pub async fn add_transaction(&self, tx: PendingTransaction) {
        let tx_id = tx.tx_id;
        let dependency_id = tx.dependency_id;
        let swap_group_id = tx.swap_group_id;

        // Store transaction
        self.transactions.write().await.insert(tx_id, tx);

        // Track dependency relationship
        if let Some(dep_id) = dependency_id {
            self.dependents
                .write()
                .await
                .entry(dep_id)
                .or_insert_with(HashSet::new)
                .insert(tx_id);
        }

        // Track swap group membership
        if let Some(group_id) = swap_group_id {
            self.swap_groups
                .write()
                .await
                .entry(group_id)
                .or_insert_with(HashSet::new)
                .insert(tx_id);
        }
    }

    /// Mark a transaction as ready (dependency resolved)
    pub async fn mark_ready(&self, tx_id: &[u8; 32]) {
        if let Some(tx) = self.transactions.write().await.get_mut(tx_id) {
            tx.state = TransactionState::Ready;
        }
    }

    /// Mark a transaction as submitted
    pub async fn mark_submitted(&self, tx_id: &[u8; 32]) {
        if let Some(tx) = self.transactions.write().await.get_mut(tx_id) {
            tx.state = TransactionState::Submitted;
        }
    }

    /// Mark a transaction as finalized
    #[allow(dead_code)] // Scaffolded; not yet wired.
    pub async fn mark_finalized(&self, tx_id: &[u8; 32]) {
        if let Some(tx) = self.transactions.write().await.get_mut(tx_id) {
            tx.state = TransactionState::Finalized;
        }

        // Notify dependents
        self.notify_dependents(tx_id).await;
    }

    /// Mark a transaction as failed
    pub async fn mark_failed(&self, tx_id: &[u8; 32]) {
        if let Some(tx) = self.transactions.write().await.get_mut(tx_id) {
            tx.state = TransactionState::Failed;
        }
    }

    /// Get transactions waiting on a dependency
    #[allow(dead_code)] // Scaffolded; not yet wired.
    async fn notify_dependents(&self, resolved_tx_id: &[u8; 32]) {
        let dependents = self.dependents.read().await;
        if let Some(waiting) = dependents.get(resolved_tx_id) {
            let mut txs = self.transactions.write().await;
            for waiting_tx_id in waiting {
                if let Some(tx) = txs.get_mut(waiting_tx_id) {
                    if tx.state == TransactionState::DependencyPending {
                        tx.state = TransactionState::Ready;
                    }
                }
            }
        }
    }

    /// Get all transactions ready for submission on a specific chain
    pub async fn get_ready_for_chain(&self, target_chain: u64) -> Vec<PendingTransaction> {
        self.transactions
            .read()
            .await
            .values()
            .filter(|tx| tx.target_chain == target_chain && tx.state == TransactionState::Ready)
            .cloned()
            .collect()
    }

    /// Get all transactions in a swap group
    pub async fn get_swap_group(&self, group_id: &[u8; 32]) -> Vec<PendingTransaction> {
        let group_txs = self.swap_groups.read().await;
        let txs = self.transactions.read().await;

        if let Some(tx_ids) = group_txs.get(group_id) {
            tx_ids
                .iter()
                .filter_map(|id| txs.get(id).cloned())
                .collect()
        } else {
            Vec::new()
        }
    }

    /// Check if all transactions in a swap group are ready
    pub async fn is_swap_group_ready(&self, group_id: &[u8; 32]) -> bool {
        let group_txs = self.get_swap_group(group_id).await;
        !group_txs.is_empty()
            && group_txs
                .iter()
                .all(|tx| tx.state == TransactionState::Ready)
    }

    /// Remove completed or expired transactions
    pub async fn cleanup(&self, max_age_secs: u64) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();

        let mut txs = self.transactions.write().await;
        let to_remove: Vec<_> = txs
            .iter()
            .filter(|(_, tx)| {
                (tx.state == TransactionState::Finalized
                    || tx.state == TransactionState::Failed
                    || tx.state == TransactionState::Expired)
                    || (now.saturating_sub(tx.created_at) > max_age_secs)
            })
            .map(|(id, _)| *id)
            .collect();

        for id in to_remove {
            txs.remove(&id);
        }
    }

    /// Get transaction by ID
    #[allow(dead_code)] // Useful for API/status queries; not yet wired.
    pub async fn get_transaction(&self, tx_id: &[u8; 32]) -> Option<PendingTransaction> {
        self.transactions.read().await.get(tx_id).cloned()
    }

    /// Get all pending transactions
    #[allow(dead_code)] // Scaffolded status/query helper.
    pub async fn get_pending(&self) -> Vec<PendingTransaction> {
        self.transactions
            .read()
            .await
            .values()
            .filter(|tx| {
                matches!(
                    tx.state,
                    TransactionState::Buffered
                        | TransactionState::DependencyPending
                        | TransactionState::Ready
                        | TransactionState::Submitted
                )
            })
            .cloned()
            .collect()
    }
}

impl Default for DependencyGraph {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn now_secs() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
    }

    fn make_tx(tx_id: u8, state: TransactionState) -> PendingTransaction {
        PendingTransaction {
            tx_id: [tx_id; 32],
            origin_chain: 1,
            target_chain: 2,
            dependency_id: None,
            swap_group_id: None,
            state,
            created_at: now_secs(),
        }
    }

    #[tokio::test]
    async fn add_and_get_transaction() {
        let graph = DependencyGraph::new();
        let tx = make_tx(1, TransactionState::Buffered);
        let tx_id = tx.tx_id;

        graph.add_transaction(tx.clone()).await;

        let stored = graph.get_transaction(&tx_id).await.expect("tx stored");
        assert_eq!(stored.tx_id, tx_id);
        assert_eq!(stored.origin_chain, 1);
        assert_eq!(stored.target_chain, 2);
        assert_eq!(stored.state, TransactionState::Buffered);
        assert!(graph.get_transaction(&[9u8; 32]).await.is_none());
    }

    #[tokio::test]
    async fn mark_finalized_moves_dependent_to_ready() {
        let graph = DependencyGraph::new();
        let dep = make_tx(1, TransactionState::Submitted);
        let dep_id = dep.tx_id;

        let mut dependent = make_tx(2, TransactionState::DependencyPending);
        dependent.dependency_id = Some(dep_id);
        let dependent_id = dependent.tx_id;

        graph.add_transaction(dep).await;
        graph.add_transaction(dependent).await;

        graph.mark_finalized(&dep_id).await;

        let dep_state = graph.get_transaction(&dep_id).await.unwrap().state;
        let dependent_state = graph.get_transaction(&dependent_id).await.unwrap().state;
        assert_eq!(dep_state, TransactionState::Finalized);
        assert_eq!(dependent_state, TransactionState::Ready);
    }

    #[tokio::test]
    async fn swap_group_ready_only_when_all_ready() {
        let graph = DependencyGraph::new();
        let group_id = [7u8; 32];

        let mut tx_a = make_tx(10, TransactionState::Ready);
        tx_a.swap_group_id = Some(group_id);
        let mut tx_b = make_tx(11, TransactionState::Buffered);
        tx_b.swap_group_id = Some(group_id);

        graph.add_transaction(tx_a).await;
        graph.add_transaction(tx_b.clone()).await;

        assert!(!graph.is_swap_group_ready(&group_id).await);

        graph.mark_ready(&tx_b.tx_id).await;
        assert!(graph.is_swap_group_ready(&group_id).await);
    }

    #[tokio::test]
    async fn cleanup_keeps_future_timestamp_and_removes_terminal() {
        let graph = DependencyGraph::new();

        let mut future = make_tx(20, TransactionState::Buffered);
        future.created_at = now_secs() + 86_400; // contract allows up to 24h in future
        let future_id = future.tx_id;

        let mut finalized = make_tx(21, TransactionState::Finalized);
        finalized.created_at = now_secs() - 10;
        let finalized_id = finalized.tx_id;

        let mut failed = make_tx(22, TransactionState::Failed);
        failed.created_at = now_secs() - 10;
        let failed_id = failed.tx_id;

        let mut expired = make_tx(23, TransactionState::Expired);
        expired.created_at = now_secs() - 10;
        let expired_id = expired.tx_id;

        graph.add_transaction(future).await;
        graph.add_transaction(finalized).await;
        graph.add_transaction(failed).await;
        graph.add_transaction(expired).await;

        graph.cleanup(60).await;

        assert!(graph.get_transaction(&future_id).await.is_some());
        assert!(graph.get_transaction(&finalized_id).await.is_none());
        assert!(graph.get_transaction(&failed_id).await.is_none());
        assert!(graph.get_transaction(&expired_id).await.is_none());
    }

    #[tokio::test]
    async fn cleanup_removes_stale_non_terminal_transactions() {
        let graph = DependencyGraph::new();

        let mut stale = make_tx(30, TransactionState::Buffered);
        stale.created_at = now_secs() - 120;
        let stale_id = stale.tx_id;

        let mut fresh = make_tx(31, TransactionState::Buffered);
        fresh.created_at = now_secs();
        let fresh_id = fresh.tx_id;

        graph.add_transaction(stale).await;
        graph.add_transaction(fresh).await;

        graph.cleanup(60).await;

        assert!(graph.get_transaction(&stale_id).await.is_none());
        assert!(graph.get_transaction(&fresh_id).await.is_some());
    }
}
