//! Dependency graph for tracking cross-chain transaction dependencies

use std::collections::{HashMap, HashSet};
use tokio::sync::RwLock;

/// Minimum blocks between buffering and resolve (mirrors contract).
pub const MIN_RESOLUTION_DELAY: u64 = 2;

/// Transaction dependency tracking
#[derive(Debug, Clone)]
pub struct PendingTransaction {
    pub tx_id: [u8; 32],
    /// Chain where the leg is buffered (and where resolve/execute/expire must be sent).
    pub origin_chain: u64,
    /// Declared target chain from the event (informational).
    pub target_chain: u64,
    pub dependency_id: Option<[u8; 32]>,
    pub swap_group_id: Option<[u8; 32]>,
    pub state: TransactionState,
    pub created_at: u64,
    /// Block number the tx was buffered on origin_chain (0 if unknown).
    pub creation_block: u64,
    /// Expiry timestamp from the contract (0 if unknown).
    pub expiry: u64,
    /// Total legs in the swap group (0 if unknown/not grouped).
    pub swap_group_total: u64,
    /// True when the on-chain tx has a non-zero commitment hash (commit-reveal).
    pub needs_reveal: bool,
    /// True when the reveal has been observed (or read from chain).
    pub revealed: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TransactionState {
    /// Buffered on-chain; waiting for delay/dependency/reveal before resolve.
    Buffered,
    /// resolve_dependency submitted; waiting for TransactionReady event.
    ResolveSubmitted,
    /// On-chain READY (TransactionReady observed).
    Ready,
    /// mark_transaction_executed submitted.
    ExecuteSubmitted,
    /// Terminal: executed on-chain.
    Executed,
    /// Terminal: failed.
    Failed,
    /// Terminal: expired.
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

    /// Mark a transaction as ready (on-chain TransactionReady observed).
    pub async fn mark_ready(&self, tx_id: &[u8; 32]) {
        if let Some(tx) = self.transactions.write().await.get_mut(tx_id) {
            if !tx.state.is_terminal() {
                tx.state = TransactionState::Ready;
            }
        }
    }

    /// Mark a transaction as revealed (commit-reveal payload revealed).
    pub async fn mark_revealed(&self, tx_id: &[u8; 32]) {
        if let Some(tx) = self.transactions.write().await.get_mut(tx_id) {
            tx.revealed = true;
        }
    }

    /// Mark a resolve_dependency submission as in-flight.
    pub async fn mark_resolve_submitted(&self, tx_id: &[u8; 32]) {
        if let Some(tx) = self.transactions.write().await.get_mut(tx_id) {
            if tx.state == TransactionState::Buffered {
                tx.state = TransactionState::ResolveSubmitted;
            }
        }
    }

    /// Mark a mark_transaction_executed submission as in-flight.
    pub async fn mark_execute_submitted(&self, tx_id: &[u8; 32]) {
        if let Some(tx) = self.transactions.write().await.get_mut(tx_id) {
            if tx.state == TransactionState::Ready {
                tx.state = TransactionState::ExecuteSubmitted;
            }
        }
    }

    /// Mark a transaction as executed (terminal).
    #[allow(dead_code)] // Useful when execution confirmation events are wired.
    pub async fn mark_executed(&self, tx_id: &[u8; 32]) {
        if let Some(tx) = self.transactions.write().await.get_mut(tx_id) {
            tx.state = TransactionState::Executed;
        }
    }

    /// Mark a transaction as expired (terminal).
    #[allow(dead_code)] // Useful for direct expiry transitions.
    pub async fn mark_expired(&self, tx_id: &[u8; 32]) {
        if let Some(tx) = self.transactions.write().await.get_mut(tx_id) {
            tx.state = TransactionState::Expired;
        }
    }

    /// Mark non-terminal members of a swap group on `origin_chain` as expired.
    pub async fn mark_group_expired(&self, group_id: &[u8; 32], origin_chain: u64) {
        let mut txs = self.transactions.write().await;
        for tx in txs.values_mut() {
            if tx.origin_chain == origin_chain
                && tx.swap_group_id == Some(*group_id)
                && !tx.state.is_terminal()
            {
                tx.state = TransactionState::Expired;
            }
        }
    }

    /// Mark a transaction as failed (terminal).
    pub async fn mark_failed(&self, tx_id: &[u8; 32]) {
        if let Some(tx) = self.transactions.write().await.get_mut(tx_id) {
            tx.state = TransactionState::Failed;
        }
    }

    /// Buffered legs on `origin_chain` that are eligible for resolve_dependency.
    /// A leg is eligible when buffered, its dependency is Ready/Executed (or absent),
    /// the block delay has passed, the contract timestamp window is open, and (when
    /// known) the tx has not expired.
    pub async fn get_resolvable_for_chain(
        &self,
        origin_chain: u64,
        current_block: u64,
        now: u64,
    ) -> Vec<PendingTransaction> {
        let txs = self.transactions.read().await;
        txs.values()
            .filter(|tx| {
                tx.origin_chain == origin_chain
                    && tx.state == TransactionState::Buffered
                    && tx.creation_block > 0
                    && current_block >= tx.creation_block + MIN_RESOLUTION_DELAY
                    && now >= tx.created_at
                    && (tx.expiry == 0 || now <= tx.expiry)
                    && tx.dependency_id.is_none_or(|dep| {
                        txs.get(&dep).is_some_and(|d| {
                            matches!(
                                d.state,
                                TransactionState::Ready
                                    | TransactionState::ExecuteSubmitted
                                    | TransactionState::Executed
                            )
                        })
                    })
                    && (!tx.needs_reveal || tx.revealed)
            })
            .cloned()
            .collect()
    }

    /// Ready legs on `origin_chain` whose whole group is ready for execution.
    /// Ungrouped legs are returned individually.
    pub async fn get_executable_for_chain(&self, origin_chain: u64) -> Vec<PendingTransaction> {
        let txs = self.transactions.read().await;
        txs.values()
            .filter(|tx| tx.origin_chain == origin_chain && tx.state == TransactionState::Ready)
            .filter(|tx| match tx.swap_group_id {
                None => true,
                Some(group) => {
                    let group_txs: Vec<_> = txs
                        .values()
                        .filter(|t| t.swap_group_id == Some(group))
                        .collect();
                    let total = tx.swap_group_total as usize;
                    if total == 0 || group_txs.len() < total {
                        return false;
                    }
                    group_txs.iter().all(|t| {
                        matches!(
                            t.state,
                            TransactionState::Ready
                                | TransactionState::ExecuteSubmitted
                                | TransactionState::Executed
                        )
                    })
                }
            })
            .cloned()
            .collect()
    }

    /// Groups on `origin_chain` with a known-expired leg that still has non-terminal members.
    /// Returns one representative tx per group (carrying group id/expiry/origin).
    pub async fn get_expirable_groups_for_chain(
        &self,
        origin_chain: u64,
        now: u64,
    ) -> Vec<PendingTransaction> {
        let txs = self.transactions.read().await;
        let mut seen: HashSet<[u8; 32]> = HashSet::new();
        let mut out = Vec::new();
        for tx in txs.values() {
            let Some(group) = tx.swap_group_id else {
                continue;
            };
            if tx.origin_chain != origin_chain || tx.expiry == 0 || now <= tx.expiry {
                continue;
            }
            if !seen.insert(group) {
                continue;
            }
            let group_txs: Vec<_> = txs
                .values()
                .filter(|t| t.swap_group_id == Some(group) && t.origin_chain == origin_chain)
                .collect();
            let has_actionable = group_txs.iter().any(|t| {
                matches!(
                    t.state,
                    TransactionState::Buffered
                        | TransactionState::ResolveSubmitted
                        | TransactionState::Ready
                )
            });
            let all_terminal = group_txs.iter().all(|t| t.state.is_terminal());
            if has_actionable && !all_terminal {
                out.push(tx.clone());
            }
        }
        out
    }

    /// Get all transactions in a swap group
    #[allow(dead_code)] // Useful for API/status queries.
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

    /// Check if all known transactions in a swap group are ready for execution.
    /// Requires the on-chain group size (`swap_group_total`) to be known and all
    /// members observed.
    #[allow(dead_code)] // Used in tests and status queries.
    pub async fn is_swap_group_ready(&self, group_id: &[u8; 32]) -> bool {
        let group_txs = self.get_swap_group(group_id).await;
        if group_txs.is_empty() {
            return false;
        }
        let total = group_txs[0].swap_group_total as usize;
        if total == 0 || group_txs.len() < total {
            return false;
        }
        group_txs.iter().all(|tx| {
            matches!(
                tx.state,
                TransactionState::Ready
                    | TransactionState::ExecuteSubmitted
                    | TransactionState::Executed
            )
        })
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
                tx.state.is_terminal() || (now.saturating_sub(tx.created_at) > max_age_secs)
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

    /// Get all pending (non-terminal) transactions
    #[allow(dead_code)] // Scaffolded status/query helper.
    pub async fn get_pending(&self) -> Vec<PendingTransaction> {
        self.transactions
            .read()
            .await
            .values()
            .filter(|tx| !tx.state.is_terminal())
            .cloned()
            .collect()
    }
}

impl TransactionState {
    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            TransactionState::Executed | TransactionState::Failed | TransactionState::Expired
        )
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
            creation_block: 100,
            expiry: now_secs() + 3600,
            swap_group_total: 0,
            needs_reveal: false,
            revealed: false,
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
    async fn buffered_leg_becomes_resolvable_only_after_delay_and_dependency() {
        let graph = DependencyGraph::new();
        let dep = make_tx(1, TransactionState::Ready);
        let dep_id = dep.tx_id;
        let mut tx = make_tx(2, TransactionState::Buffered);
        tx.dependency_id = Some(dep_id);
        tx.creation_block = 10;
        let tx_id = tx.tx_id;
        let created_at = tx.created_at;
        graph.add_transaction(dep).await;
        graph.add_transaction(tx).await;

        assert!(graph
            .get_resolvable_for_chain(1, 11, created_at)
            .await
            .is_empty());
        let ready = graph.get_resolvable_for_chain(1, 12, created_at).await;
        assert_eq!(ready.len(), 1);
        assert_eq!(ready[0].tx_id, tx_id);
    }

    #[tokio::test]
    async fn dependency_not_ready_blocks_resolve() {
        let graph = DependencyGraph::new();
        let dep = make_tx(1, TransactionState::Buffered);
        let dep_id = dep.tx_id;
        let mut tx = make_tx(2, TransactionState::Buffered);
        tx.dependency_id = Some(dep_id);
        tx.creation_block = 10;
        let created_at = tx.created_at;
        graph.add_transaction(dep).await;
        graph.add_transaction(tx).await;
        assert!(graph
            .get_resolvable_for_chain(1, 100, created_at)
            .await
            .is_empty());
    }

    #[tokio::test]
    async fn committed_leg_waits_for_reveal() {
        let graph = DependencyGraph::new();
        let mut tx = make_tx(1, TransactionState::Buffered);
        tx.creation_block = 10;
        tx.needs_reveal = true;
        tx.revealed = false;
        let tx_id = tx.tx_id;
        graph.add_transaction(tx.clone()).await;

        assert!(graph
            .get_resolvable_for_chain(1, 20, tx.created_at)
            .await
            .is_empty());
        graph.mark_revealed(&tx_id).await;
        let ready = graph.get_resolvable_for_chain(1, 20, tx.created_at).await;
        assert_eq!(ready.len(), 1);
        assert_eq!(ready[0].tx_id, tx_id);
    }

    #[tokio::test]
    async fn swap_group_executable_only_when_all_ready_and_count_known() {
        let graph = DependencyGraph::new();
        let group_id = [7u8; 32];

        let mut tx_a = make_tx(10, TransactionState::Ready);
        tx_a.swap_group_id = Some(group_id);
        tx_a.swap_group_total = 2;
        let mut tx_b = make_tx(11, TransactionState::Ready);
        tx_b.swap_group_id = Some(group_id);
        tx_b.swap_group_total = 2;

        graph.add_transaction(tx_a.clone()).await;
        // only one observed, total 2 -> not executable
        assert!(graph.get_executable_for_chain(1).await.is_empty());

        graph.add_transaction(tx_b.clone()).await;
        let exec = graph.get_executable_for_chain(1).await;
        assert_eq!(exec.len(), 2);
        assert!(graph.is_swap_group_ready(&group_id).await);
    }

    #[tokio::test]
    async fn swap_group_not_executable_when_member_not_ready() {
        let graph = DependencyGraph::new();
        let group_id = [7u8; 32];
        let mut tx_a = make_tx(10, TransactionState::Ready);
        tx_a.swap_group_id = Some(group_id);
        tx_a.swap_group_total = 2;
        let mut tx_b = make_tx(11, TransactionState::Buffered);
        tx_b.swap_group_id = Some(group_id);
        tx_b.swap_group_total = 2;
        graph.add_transaction(tx_a).await;
        graph.add_transaction(tx_b).await;
        assert!(graph.get_executable_for_chain(1).await.is_empty());
        assert!(!graph.is_swap_group_ready(&group_id).await);
    }

    #[tokio::test]
    async fn expired_group_detected_once() {
        let graph = DependencyGraph::new();
        let group_id = [9u8; 32];
        let mut tx_a = make_tx(1, TransactionState::Buffered);
        tx_a.swap_group_id = Some(group_id);
        tx_a.swap_group_total = 2;
        tx_a.expiry = 100;
        let mut tx_b = make_tx(2, TransactionState::Ready);
        tx_b.swap_group_id = Some(group_id);
        tx_b.swap_group_total = 2;
        tx_b.expiry = 100;
        graph.add_transaction(tx_a).await;
        graph.add_transaction(tx_b).await;

        let expirable = graph.get_expirable_groups_for_chain(1, 101).await;
        assert_eq!(expirable.len(), 1);
        assert_eq!(expirable[0].swap_group_id, Some(group_id));
    }

    #[tokio::test]
    async fn terminal_states_not_resolvable_or_executable() {
        let graph = DependencyGraph::new();
        let mut done = make_tx(1, TransactionState::Executed);
        done.creation_block = 1;
        let mut failed = make_tx(2, TransactionState::Failed);
        failed.creation_block = 1;
        let mut expired = make_tx(3, TransactionState::Expired);
        expired.creation_block = 1;
        graph.add_transaction(done).await;
        graph.add_transaction(failed).await;
        graph.add_transaction(expired).await;
        assert!(graph
            .get_resolvable_for_chain(1, 999, now_secs())
            .await
            .is_empty());
        assert!(graph.get_executable_for_chain(1).await.is_empty());
    }

    #[tokio::test]
    async fn future_dated_leg_waits_for_timestamp_window() {
        let graph = DependencyGraph::new();
        let mut tx = make_tx(1, TransactionState::Buffered);
        tx.creation_block = 10;
        tx.created_at = 1_000;
        tx.expiry = 2_000;
        let tx_id = tx.tx_id;
        graph.add_transaction(tx).await;

        assert!(graph.get_resolvable_for_chain(1, 12, 999).await.is_empty());
        let ready = graph.get_resolvable_for_chain(1, 12, 1_000).await;
        assert_eq!(ready.len(), 1);
        assert_eq!(ready[0].tx_id, tx_id);

        assert!(graph
            .get_resolvable_for_chain(1, 12, 2_001)
            .await
            .is_empty());
    }

    #[tokio::test]
    async fn mark_group_expired_only_affects_origin_chain() {
        let graph = DependencyGraph::new();
        let group = [9u8; 32];
        let mut a = make_tx(1, TransactionState::Buffered);
        a.origin_chain = 10;
        a.swap_group_id = Some(group);
        let mut b = make_tx(2, TransactionState::Ready);
        b.origin_chain = 20;
        b.swap_group_id = Some(group);
        let a_id = a.tx_id;
        let b_id = b.tx_id;
        graph.add_transaction(a).await;
        graph.add_transaction(b).await;

        graph.mark_group_expired(&group, 10).await;

        assert_eq!(
            graph.get_transaction(&a_id).await.unwrap().state,
            TransactionState::Expired
        );
        assert_eq!(
            graph.get_transaction(&b_id).await.unwrap().state,
            TransactionState::Ready
        );
    }

    #[tokio::test]
    async fn cleanup_keeps_future_timestamp_and_removes_terminal() {
        let graph = DependencyGraph::new();

        let mut future = make_tx(20, TransactionState::Buffered);
        future.created_at = now_secs() + 86_400; // contract allows up to 24h in future
        let future_id = future.tx_id;

        let mut executed = make_tx(21, TransactionState::Executed);
        executed.created_at = now_secs() - 10;
        let executed_id = executed.tx_id;

        let mut failed = make_tx(22, TransactionState::Failed);
        failed.created_at = now_secs() - 10;
        let failed_id = failed.tx_id;

        let mut expired = make_tx(23, TransactionState::Expired);
        expired.created_at = now_secs() - 10;
        let expired_id = expired.tx_id;

        graph.add_transaction(future).await;
        graph.add_transaction(executed).await;
        graph.add_transaction(failed).await;
        graph.add_transaction(expired).await;

        graph.cleanup(60).await;

        assert!(graph.get_transaction(&future_id).await.is_some());
        assert!(graph.get_transaction(&executed_id).await.is_none());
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
