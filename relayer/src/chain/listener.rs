//! Chain event listener using HTTP polling

use crate::config::{ChainConfig, ReadTag};
use crate::error::{RelayerError, RelayerResult};
use crate::events::{ContractEvent, EventParser};
use crate::state::StateManager;

use super::ChainProvider;

use ethers::prelude::*;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast;
use tokio::sync::RwLock;
use tracing::{debug, error, info, warn};

/// Listens for contract events on a specific chain
pub struct ChainListener {
    /// Chain configuration
    config: ChainConfig,
    /// Chain provider
    provider: Arc<ChainProvider>,
    /// Event broadcast channel
    event_tx: broadcast::Sender<ContractEvent>,
    /// State manager for checkpoint persistence
    state_manager: Arc<StateManager>,
    /// Last processed block
    last_processed_block: RwLock<Option<u64>>,
    /// Event parser
    event_parser: EventParser,
}

impl ChainListener {
    /// Create a new chain listener
    pub async fn new(
        config: ChainConfig,
        provider: Arc<ChainProvider>,
        event_tx: broadcast::Sender<ContractEvent>,
        state_manager: Arc<StateManager>,
    ) -> RelayerResult<Self> {
        // Load last checkpoint from database
        let last_block = state_manager.get_checkpoint(config.chain_id).await?;

        let event_parser = EventParser::new(&config.contract_address, config.chain_id)?;

        Ok(Self {
            config,
            provider,
            event_tx,
            state_manager,
            last_processed_block: RwLock::new(last_block),
            event_parser,
        })
    }

    /// Get chain ID
    #[allow(dead_code)] // Exposed for listener management.
    pub fn chain_id(&self) -> u64 {
        self.config.chain_id
    }

    /// Main listening loop
    pub async fn listen(&self) -> RelayerResult<()> {
        info!("Using HTTP polling for chain {}", self.config.chain_id);
        let contract_address: Address = self
            .config
            .contract_address
            .parse()
            .map_err(|e| RelayerError::Config(format!("Invalid contract address: {}", e)))?;

        let poll_interval = Duration::from_secs(2);

        loop {
            let checkpoint = *self.last_processed_block.read().await;
            match self.provider.poll_logs(contract_address, checkpoint).await {
                Ok(None) => {}
                Ok(Some((to_block, logs))) => {
                    for log in logs {
                        if let Err(e) = self.process_log(log).await {
                            error!("Failed to process log: {}", e);
                        }
                    }

                    // Update checkpoint
                    *self.last_processed_block.write().await = Some(to_block);
                    if let Err(e) = self
                        .state_manager
                        .save_checkpoint(self.config.chain_id, to_block)
                        .await
                    {
                        warn!("Failed to save checkpoint: {}", e);
                    }

                    crate::metrics::record_blocks_processed(self.config.chain_id, to_block);
                }
                Err(e) => {
                    warn!("Failed to get logs: {}", e);
                    // Don't update checkpoint, will retry
                }
            }

            tokio::time::sleep(poll_interval).await;
        }
    }

    /// Process a single log entry
    async fn process_log(&self, log: Log) -> RelayerResult<()> {
        let event = self.event_parser.parse_log(&log)?;

        debug!("Chain {} event: {:?}", self.config.chain_id, event);

        // Record metric
        crate::metrics::record_event(self.config.chain_id, &event);

        // Broadcast event
        if self.event_tx.send(event.clone()).is_err() {
            // No receivers, that's okay
        }

        // Store event in database
        self.state_manager.store_event(&event).await?;

        Ok(())
    }
}

/// Fetch one inclusive range without advancing the checkpoint.
pub(super) async fn poll_batch<P: JsonRpcClient>(
    provider: &Provider<P>,
    config: &ChainConfig,
    address: Address,
    checkpoint: Option<u64>,
) -> Result<Option<(u64, Vec<Log>)>, ProviderError> {
    let from = match checkpoint {
        Some(last) => last.saturating_add(1).max(config.start_block),
        None => config.start_block,
    };
    let tagged_height = |tag: BlockNumber| async move {
        provider
            .get_block(tag)
            .await?
            .and_then(|block| block.number)
            .map(|number| number.as_u64())
            .ok_or_else(|| ProviderError::CustomError(format!("Missing {tag:?} block number")))
    };
    let limit = match config.read_tag {
        ReadTag::Latest => provider
            .get_block_number()
            .await?
            .as_u64()
            .checked_sub(config.confirmation_blocks),
        ReadTag::Safe => Some(tagged_height(BlockNumber::Safe).await?),
        ReadTag::Finalized => Some(tagged_height(BlockNumber::Finalized).await?),
    };
    let Some(limit) = limit.filter(|&limit| limit >= from) else {
        return Ok(None);
    };
    let to = limit.min(from.saturating_add(999));
    debug!(
        "Chain {}: Processing blocks {} to {}",
        config.chain_id, from, to
    );
    let filter = Filter::new().address(address).from_block(from).to_block(to);
    let mut logs = provider.get_logs(&filter).await?;
    logs.retain(|log| {
        log.removed != Some(true)
            && log
                .block_number
                .is_some_and(|n| (from..=to).contains(&n.as_u64()))
    });
    Ok(Some((to, logs)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(options: &str) -> ChainConfig {
        toml::from_str(&format!(
            r#"
            chain_id = 1
            name = "mock"
            rpc_urls = []
            contract_address = ""
            coordinator_address = ""
            gas_price_strategy = "legacy"
            max_gas_price_gwei = 1
            enabled = true
            confirmation_blocks = 5
            {options}
        "#
        ))
        .unwrap()
    }

    #[tokio::test]
    async fn fresh_listener_starts_at_deployment_and_defaults_to_safe() {
        let (provider, mock) = Provider::mocked();
        mock.push::<Vec<Log>, _>(Vec::new()).unwrap();
        mock.push(Block::<H256> {
            number: Some(500.into()),
            ..Default::default()
        })
        .unwrap();
        let address = Address::zero();
        let batch = poll_batch(&provider, &config("start_block = 450"), address, None)
            .await
            .unwrap();
        assert_eq!(batch, Some((500, vec![])));
        mock.assert_request("eth_getBlockByNumber", ("safe", false))
            .unwrap();
        mock.assert_request(
            "eth_getLogs",
            [Filter::new()
                .address(address)
                .from_block(450u64)
                .to_block(500u64)],
        )
        .unwrap();
    }

    #[tokio::test]
    async fn latest_resumes_after_checkpoint_and_excludes_unconfirmed_and_removed_logs() {
        let (provider, mock) = Provider::mocked();
        let confirmed = Log {
            block_number: Some(95.into()),
            ..Default::default()
        };
        let newer = Log {
            block_number: Some(96.into()),
            ..Default::default()
        };
        let removed = Log {
            removed: Some(true),
            ..confirmed.clone()
        };
        mock.push::<Vec<Log>, _>(vec![confirmed.clone(), newer, removed])
            .unwrap();
        mock.push(U64::from(100)).unwrap();
        let address = Address::zero();
        let batch = poll_batch(
            &provider,
            &config(r#"read_tag = "latest""#),
            address,
            Some(90),
        )
        .await
        .unwrap();
        assert_eq!(batch, Some((95, vec![confirmed])));
        mock.assert_request("eth_blockNumber", ()).unwrap();
        mock.assert_request(
            "eth_getLogs",
            [Filter::new()
                .address(address)
                .from_block(91u64)
                .to_block(95u64)],
        )
        .unwrap();
    }

    #[tokio::test]
    async fn latest_waits_until_genesis_has_enough_confirmations() {
        let (provider, mock) = Provider::mocked();
        mock.push(U64::from(4)).unwrap();
        let config = config(r#"read_tag = "latest""#);
        assert!(poll_batch(&provider, &config, Address::zero(), None)
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn waits_when_finalized_block_precedes_deployment() {
        let (provider, mock) = Provider::mocked();
        mock.push(Block::<H256> {
            number: Some(49.into()),
            ..Default::default()
        })
        .unwrap();
        let config = config("start_block = 50\nread_tag = \"finalized\"");
        assert!(poll_batch(&provider, &config, Address::zero(), Some(10))
            .await
            .unwrap()
            .is_none());
        mock.assert_request("eth_getBlockByNumber", ("finalized", false))
            .unwrap();
    }
}
