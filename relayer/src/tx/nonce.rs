//! Nonce management for reliable transaction submission
//!
//! Handles:
//! - Local nonce tracking to avoid conflicts
//! - Nonce gap detection and recovery
//! - Stuck transaction replacement

use crate::chain::ChainProvider;
use crate::error::{RelayerError, RelayerResult};

use dashmap::DashMap;
use ethers::prelude::*;
use ethers::types::Address;
use tokio::sync::Mutex;
use tracing::{debug, warn};

/// Per-chain nonce state
struct ChainNonceState {
    /// Current local nonce (next to use)
    current: u64,
    /// Pending transactions: nonce -> tx_hash
    pending: DashMap<u64, String>,
    /// Last confirmed nonce
    confirmed: u64,
}

/// Manages nonces across multiple chains
#[allow(dead_code)] // Scaffolded nonce tracking; wired partially via sender.
pub struct NonceManager {
    /// Wallet address
    wallet_address: Address,
    /// Per-chain nonce state
    chain_state: DashMap<u64, Mutex<ChainNonceState>>,
}

impl NonceManager {
    /// Create a new nonce manager
    pub fn new(wallet_address: Address) -> Self {
        Self {
            wallet_address,
            chain_state: DashMap::new(),
        }
    }

    /// Initialize nonce for a chain
    pub async fn init_chain(&self, chain_id: u64, provider: &ChainProvider) -> RelayerResult<()> {
        let on_chain_nonce = self.fetch_nonce(provider).await?;

        let state = ChainNonceState {
            current: on_chain_nonce,
            pending: DashMap::new(),
            confirmed: on_chain_nonce.saturating_sub(1),
        };

        self.chain_state.insert(chain_id, Mutex::new(state));
        debug!(
            "Initialized nonce for chain {}: {}",
            chain_id, on_chain_nonce
        );

        Ok(())
    }

    /// Get the next nonce for a chain
    pub async fn get_nonce(&self, chain_id: u64) -> RelayerResult<u64> {
        let state = self.chain_state.get(&chain_id).ok_or(RelayerError::Nonce {
            chain_id,
            message: "Chain not initialized".to_string(),
        })?;

        let mut state = state.lock().await;
        let nonce = state.current;
        state.current += 1;

        debug!("Allocated nonce {} for chain {}", nonce, chain_id);
        Ok(nonce)
    }

    /// Mark a nonce as pending with transaction hash
    pub async fn mark_pending(
        &self,
        chain_id: u64,
        nonce: u64,
        tx_hash: &str,
    ) -> RelayerResult<()> {
        let state = self.chain_state.get(&chain_id).ok_or(RelayerError::Nonce {
            chain_id,
            message: "Chain not initialized".to_string(),
        })?;

        let state = state.lock().await;
        state.pending.insert(nonce, tx_hash.to_string());
        Ok(())
    }

    /// Confirm a nonce (transaction mined)
    #[allow(dead_code)] // Scaffolded confirmation handling.
    pub async fn confirm_nonce(&self, chain_id: u64, nonce: u64) -> RelayerResult<()> {
        let state = self.chain_state.get(&chain_id).ok_or(RelayerError::Nonce {
            chain_id,
            message: "Chain not initialized".to_string(),
        })?;

        let mut state = state.lock().await;
        state.pending.remove(&nonce);
        if nonce > state.confirmed {
            state.confirmed = nonce;
        }
        Ok(())
    }

    /// Release a nonce (transaction failed, can be reused)
    pub async fn release_nonce(&self, chain_id: u64, nonce: u64) -> RelayerResult<()> {
        let state = self.chain_state.get(&chain_id).ok_or(RelayerError::Nonce {
            chain_id,
            message: "Chain not initialized".to_string(),
        })?;

        let mut state = state.lock().await;
        state.pending.remove(&nonce);

        // If this was the next nonce, we can reset
        if nonce == state.current - 1 {
            state.current = nonce;
        }
        Ok(())
    }

    /// Sync nonces with on-chain state
    pub async fn sync(&self, chain_id: u64, provider: &ChainProvider) -> RelayerResult<()> {
        let on_chain_nonce = self.fetch_nonce(provider).await?;

        let state = self.chain_state.get(&chain_id).ok_or(RelayerError::Nonce {
            chain_id,
            message: "Chain not initialized".to_string(),
        })?;

        let mut state = state.lock().await;

        // Detect gaps
        if on_chain_nonce > state.confirmed + 1 {
            warn!(
                "Nonce gap detected on chain {}: expected {}, got {}",
                chain_id,
                state.confirmed + 1,
                on_chain_nonce
            );
        }

        // Clear pending transactions that have been confirmed
        let to_remove: Vec<u64> = state
            .pending
            .iter()
            .filter(|entry| *entry.key() < on_chain_nonce)
            .map(|entry| *entry.key())
            .collect();

        for nonce in to_remove {
            state.pending.remove(&nonce);
        }

        state.confirmed = on_chain_nonce.saturating_sub(1);

        // Ensure current is at least on_chain_nonce
        if state.current < on_chain_nonce {
            state.current = on_chain_nonce;
        }

        Ok(())
    }

    /// Check for stuck transactions (pending too long)
    #[allow(dead_code)] // Scaffolded stuck-tx recovery.
    pub async fn get_stuck_transactions(
        &self,
        chain_id: u64,
        max_pending_blocks: u64,
        _current_block: u64,
    ) -> RelayerResult<Vec<(u64, String)>> {
        let state = self.chain_state.get(&chain_id).ok_or(RelayerError::Nonce {
            chain_id,
            message: "Chain not initialized".to_string(),
        })?;

        let state = state.lock().await;

        // In a real implementation, we'd track when each tx was submitted
        // For now, just return all pending with nonces below confirmed + threshold
        let stuck: Vec<_> = state
            .pending
            .iter()
            .filter(|entry| *entry.key() <= state.confirmed + max_pending_blocks)
            .map(|entry| (*entry.key(), entry.value().clone()))
            .collect();

        Ok(stuck)
    }

    /// Fetch nonce from chain
    async fn fetch_nonce(&self, provider: &ChainProvider) -> RelayerResult<u64> {
        let nonce = provider
            .http()
            .get_transaction_count(self.wallet_address, None)
            .await
            .map_err(|e| RelayerError::Nonce {
                chain_id: provider.chain_id(),
                message: e.to_string(),
            })?;

        Ok(nonce.as_u64())
    }

    /// Get pending count for a chain (0 if the chain is not initialized)
    #[allow(dead_code)] // Scaffolded observability helper.
    pub async fn pending_count(&self, chain_id: u64) -> usize {
        match self.chain_state.get(&chain_id) {
            Some(state) => state.lock().await.pending.len(),
            None => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A manager with nonce state for the given chains, without an RPC connection
    fn manager_with_chains(chain_ids: &[u64]) -> NonceManager {
        let manager = NonceManager::new(Address::zero());
        for &chain_id in chain_ids {
            let state = ChainNonceState {
                current: 0,
                pending: DashMap::new(),
                confirmed: 0,
            };
            manager.chain_state.insert(chain_id, Mutex::new(state));
        }
        manager
    }

    #[tokio::test]
    async fn pending_count_is_zero_without_pending_transactions() {
        let manager = manager_with_chains(&[1]);

        assert_eq!(manager.pending_count(1).await, 0);
        assert_eq!(manager.pending_count(999).await, 0);
    }

    #[tokio::test]
    async fn pending_count_counts_nonces_not_hashes() {
        let manager = manager_with_chains(&[1]);

        manager.mark_pending(1, 0, "0xaa").await.unwrap();
        manager.mark_pending(1, 1, "0xbb").await.unwrap();
        assert_eq!(manager.pending_count(1).await, 2);

        // A replacement transaction keeps its nonce
        manager.mark_pending(1, 1, "0xcc").await.unwrap();
        assert_eq!(manager.pending_count(1).await, 2);
    }

    #[tokio::test]
    async fn confirming_or_releasing_reduces_only_that_chain() {
        let manager = manager_with_chains(&[1, 2]);
        for chain_id in [1, 2] {
            for hash in ["0xaa", "0xbb"] {
                let nonce = manager.get_nonce(chain_id).await.unwrap();
                manager.mark_pending(chain_id, nonce, hash).await.unwrap();
            }
        }

        manager.confirm_nonce(1, 0).await.unwrap();
        assert_eq!(manager.pending_count(1).await, 1);

        manager.release_nonce(1, 1).await.unwrap();
        assert_eq!(manager.pending_count(1).await, 0);
        assert_eq!(manager.pending_count(2).await, 2);
    }
}
