//! Contract event types and parsing
//!
//! Defines event types emitted by TesseractBuffer contract.

use crate::error::{RelayerError, RelayerResult};

use ethers::prelude::*;
use serde::{Deserialize, Serialize};
use std::str::FromStr;

/// Events emitted by TesseractBuffer contract
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum ContractEvent {
    /// Transaction buffered
    TransactionBuffered {
        chain_id: u64,
        tx_id: [u8; 32],
        origin_rollup: Address,
        target_rollup: Address,
        dependency_tx_id: [u8; 32],
        timestamp: u64,
        block_number: u64,
        tx_hash: H256,
    },

    /// Transaction marked ready
    TransactionReady {
        chain_id: u64,
        tx_id: [u8; 32],
        resolved_at: u64,
        block_number: u64,
        tx_hash: H256,
    },

    /// Transaction failed
    TransactionFailed {
        chain_id: u64,
        tx_id: [u8; 32],
        reason: String,
        failed_at: u64,
        block_number: u64,
        tx_hash: H256,
    },

    /// Transaction revealed (commit-reveal)
    TransactionRevealed {
        chain_id: u64,
        tx_id: [u8; 32],
        revealed_at: u64,
        block_number: u64,
        tx_hash: H256,
    },

    /// Transaction refunded
    TransactionRefunded {
        chain_id: u64,
        tx_id: [u8; 32],
        recipient: Address,
        refunded_at: u64,
        block_number: u64,
        tx_hash: H256,
    },

    /// Swap group created
    SwapGroupCreated {
        chain_id: u64,
        swap_group_id: [u8; 32],
        creator: Address,
        created_at: u64,
        block_number: u64,
        tx_hash: H256,
    },

    /// Swap group completed
    SwapGroupCompleted {
        chain_id: u64,
        swap_group_id: [u8; 32],
        completed_at: u64,
        block_number: u64,
        tx_hash: H256,
    },

    /// Contract paused
    EmergencyPause {
        chain_id: u64,
        caller: Address,
        paused_at: u64,
        block_number: u64,
        tx_hash: H256,
    },

    /// Contract unpaused
    EmergencyUnpause {
        chain_id: u64,
        caller: Address,
        unpaused_at: u64,
        block_number: u64,
        tx_hash: H256,
    },

    /// Unknown event
    Unknown {
        chain_id: u64,
        topic: H256,
        block_number: u64,
        tx_hash: H256,
    },
}

impl ContractEvent {
    /// Get the chain ID for this event
    #[allow(dead_code)] // Useful accessor for staged wiring.
    pub fn chain_id(&self) -> u64 {
        match self {
            ContractEvent::TransactionBuffered { chain_id, .. } => *chain_id,
            ContractEvent::TransactionReady { chain_id, .. } => *chain_id,
            ContractEvent::TransactionFailed { chain_id, .. } => *chain_id,
            ContractEvent::TransactionRevealed { chain_id, .. } => *chain_id,
            ContractEvent::TransactionRefunded { chain_id, .. } => *chain_id,
            ContractEvent::SwapGroupCreated { chain_id, .. } => *chain_id,
            ContractEvent::SwapGroupCompleted { chain_id, .. } => *chain_id,
            ContractEvent::EmergencyPause { chain_id, .. } => *chain_id,
            ContractEvent::EmergencyUnpause { chain_id, .. } => *chain_id,
            ContractEvent::Unknown { chain_id, .. } => *chain_id,
        }
    }

    /// Get event name for metrics
    pub fn name(&self) -> &'static str {
        match self {
            ContractEvent::TransactionBuffered { .. } => "transaction_buffered",
            ContractEvent::TransactionReady { .. } => "transaction_ready",
            ContractEvent::TransactionFailed { .. } => "transaction_failed",
            ContractEvent::TransactionRevealed { .. } => "transaction_revealed",
            ContractEvent::TransactionRefunded { .. } => "transaction_refunded",
            ContractEvent::SwapGroupCreated { .. } => "swap_group_created",
            ContractEvent::SwapGroupCompleted { .. } => "swap_group_completed",
            ContractEvent::EmergencyPause { .. } => "emergency_pause",
            ContractEvent::EmergencyUnpause { .. } => "emergency_unpause",
            ContractEvent::Unknown { .. } => "unknown",
        }
    }

    /// Check if this event requires coordination action
    #[allow(dead_code)] // Useful accessor for staged wiring.
    pub fn requires_action(&self) -> bool {
        matches!(
            self,
            ContractEvent::TransactionBuffered { .. } | ContractEvent::TransactionReady { .. }
        )
    }
}

/// Event topic signatures (keccak256 of event signature)
pub mod topics {
    use ethers::types::H256;
    use ethers::utils::keccak256;
    use lazy_static::lazy_static;

    fn topic(signature: &str) -> H256 {
        H256::from(keccak256(signature.as_bytes()))
    }

    lazy_static! {
        pub static ref TRANSACTION_BUFFERED: H256 =
            topic("TransactionBuffered(bytes32,address,address,bytes32,uint256)");
        pub static ref TRANSACTION_READY: H256 = topic("TransactionReady(bytes32,uint256)");
        pub static ref TRANSACTION_FAILED: H256 =
            topic("TransactionFailed(bytes32,string,uint256)");
        pub static ref TRANSACTION_REVEALED: H256 = topic("TransactionRevealed(bytes32,uint256)");
        pub static ref TRANSACTION_REFUNDED: H256 =
            topic("TransactionRefunded(bytes32,address,uint256)");
        pub static ref SWAP_GROUP_CREATED: H256 =
            topic("SwapGroupCreated(bytes32,address,uint256)");
        pub static ref SWAP_GROUP_COMPLETED: H256 = topic("SwapGroupCompleted(bytes32,uint256)");
        pub static ref EMERGENCY_PAUSE: H256 = topic("EmergencyPause(address,uint256)");
        pub static ref EMERGENCY_UNPAUSE: H256 = topic("EmergencyUnpause(address,uint256)");
    }
}

/// Returns the 4-byte selector for a Solidity/Vyper function signature.
pub fn selector(signature: &str) -> [u8; 4] {
    let hash = ethers::utils::keccak256(signature.as_bytes());
    [hash[0], hash[1], hash[2], hash[3]]
}

/// Returns the 4-byte selector for `resolve_dependency(bytes32)`.
#[allow(dead_code)]
pub fn resolve_dependency_selector() -> [u8; 4] {
    selector("resolve_dependency(bytes32)")
}

/// Event parser for TesseractBuffer contracts
pub struct EventParser {
    chain_id: u64,
    contract_address: Address,
}

impl EventParser {
    /// Create a new event parser
    pub fn new(contract_address: &str, chain_id: u64) -> RelayerResult<Self> {
        let address = Address::from_str(contract_address)
            .map_err(|e| RelayerError::Config(format!("Invalid address: {}", e)))?;

        Ok(Self {
            chain_id,
            contract_address: address,
        })
    }

    /// Parse a log entry into a ContractEvent
    pub fn parse_log(&self, log: &Log) -> RelayerResult<ContractEvent> {
        if log.address != self.contract_address {
            return Ok(ContractEvent::Unknown {
                chain_id: self.chain_id,
                topic: log.topics.first().copied().unwrap_or_default(),
                block_number: log.block_number.map(|b| b.as_u64()).unwrap_or(0),
                tx_hash: log.transaction_hash.unwrap_or_default(),
            });
        }

        let topic = log.topics.first().copied().unwrap_or_default();
        let block_number = log.block_number.map(|b| b.as_u64()).unwrap_or(0);
        let tx_hash = log.transaction_hash.unwrap_or_default();

        let event = if topic == *topics::TRANSACTION_BUFFERED {
            self.parse_transaction_buffered(log, block_number, tx_hash)?
        } else if topic == *topics::TRANSACTION_READY {
            self.parse_transaction_ready(log, block_number, tx_hash)?
        } else if topic == *topics::TRANSACTION_FAILED {
            self.parse_transaction_failed(log, block_number, tx_hash)?
        } else if topic == *topics::TRANSACTION_REVEALED {
            self.parse_transaction_revealed(log, block_number, tx_hash)?
        } else if topic == *topics::TRANSACTION_REFUNDED {
            self.parse_transaction_refunded(log, block_number, tx_hash)?
        } else if topic == *topics::SWAP_GROUP_CREATED {
            self.parse_swap_group_created(log, block_number, tx_hash)?
        } else if topic == *topics::SWAP_GROUP_COMPLETED {
            self.parse_swap_group_completed(log, block_number, tx_hash)?
        } else if topic == *topics::EMERGENCY_PAUSE {
            self.parse_emergency_pause(log, block_number, tx_hash)?
        } else if topic == *topics::EMERGENCY_UNPAUSE {
            self.parse_emergency_unpause(log, block_number, tx_hash)?
        } else {
            ContractEvent::Unknown {
                chain_id: self.chain_id,
                topic,
                block_number,
                tx_hash,
            }
        };

        Ok(event)
    }

    fn topic_bytes32(log: &Log, index: usize) -> [u8; 32] {
        log.topics.get(index).map(|t| t.0).unwrap_or_default()
    }

    fn topic_address(log: &Log, index: usize) -> Address {
        log.topics
            .get(index)
            .map(|t| Address::from_slice(&t.0[12..32]))
            .unwrap_or_default()
    }

    fn data_word(log: &Log, index: usize) -> [u8; 32] {
        let start = index * 32;
        let end = start + 32;
        if log.data.len() >= end {
            let mut out = [0u8; 32];
            out.copy_from_slice(&log.data[start..end]);
            out
        } else {
            [0u8; 32]
        }
    }

    fn data_u64(log: &Log, index: usize) -> u64 {
        U256::from_big_endian(&Self::data_word(log, index)).as_u64()
    }

    fn data_string(log: &Log, index: usize) -> String {
        let start = index * 32;
        if log.data.len() < start + 32 {
            return String::new();
        }
        let offset = U256::from_big_endian(&log.data[start..start + 32]).as_usize();
        if log.data.len() < offset + 32 {
            return String::new();
        }
        let len = U256::from_big_endian(&log.data[offset..offset + 32]).as_usize();
        let str_start = offset + 32;
        let str_end = str_start.saturating_add(len);
        if log.data.len() < str_end {
            return String::new();
        }
        String::from_utf8_lossy(&log.data[str_start..str_end]).to_string()
    }

    fn parse_transaction_buffered(
        &self,
        log: &Log,
        block_number: u64,
        tx_hash: H256,
    ) -> RelayerResult<ContractEvent> {
        let tx_id = Self::topic_bytes32(log, 1);
        let origin_rollup = Self::topic_address(log, 2);
        let target_rollup = Self::topic_address(log, 3);
        // Non-indexed data: dependency_tx_id (word 0), timestamp (word 1)
        let dependency_tx_id = Self::data_word(log, 0);
        let timestamp = Self::data_u64(log, 1);

        Ok(ContractEvent::TransactionBuffered {
            chain_id: self.chain_id,
            tx_id,
            origin_rollup,
            target_rollup,
            dependency_tx_id,
            timestamp,
            block_number,
            tx_hash,
        })
    }

    fn parse_transaction_ready(
        &self,
        log: &Log,
        block_number: u64,
        tx_hash: H256,
    ) -> RelayerResult<ContractEvent> {
        Ok(ContractEvent::TransactionReady {
            chain_id: self.chain_id,
            tx_id: Self::topic_bytes32(log, 1),
            resolved_at: Self::data_u64(log, 0),
            block_number,
            tx_hash,
        })
    }

    fn parse_transaction_failed(
        &self,
        log: &Log,
        block_number: u64,
        tx_hash: H256,
    ) -> RelayerResult<ContractEvent> {
        Ok(ContractEvent::TransactionFailed {
            chain_id: self.chain_id,
            tx_id: Self::topic_bytes32(log, 1),
            reason: Self::data_string(log, 0),
            failed_at: Self::data_u64(log, 1),
            block_number,
            tx_hash,
        })
    }

    fn parse_transaction_revealed(
        &self,
        log: &Log,
        block_number: u64,
        tx_hash: H256,
    ) -> RelayerResult<ContractEvent> {
        Ok(ContractEvent::TransactionRevealed {
            chain_id: self.chain_id,
            tx_id: Self::topic_bytes32(log, 1),
            revealed_at: Self::data_u64(log, 0),
            block_number,
            tx_hash,
        })
    }

    fn parse_transaction_refunded(
        &self,
        log: &Log,
        block_number: u64,
        tx_hash: H256,
    ) -> RelayerResult<ContractEvent> {
        Ok(ContractEvent::TransactionRefunded {
            chain_id: self.chain_id,
            tx_id: Self::topic_bytes32(log, 1),
            recipient: Self::topic_address(log, 2),
            refunded_at: Self::data_u64(log, 0),
            block_number,
            tx_hash,
        })
    }

    fn parse_swap_group_created(
        &self,
        log: &Log,
        block_number: u64,
        tx_hash: H256,
    ) -> RelayerResult<ContractEvent> {
        Ok(ContractEvent::SwapGroupCreated {
            chain_id: self.chain_id,
            swap_group_id: Self::topic_bytes32(log, 1),
            creator: Self::topic_address(log, 2),
            created_at: Self::data_u64(log, 0),
            block_number,
            tx_hash,
        })
    }

    fn parse_swap_group_completed(
        &self,
        log: &Log,
        block_number: u64,
        tx_hash: H256,
    ) -> RelayerResult<ContractEvent> {
        Ok(ContractEvent::SwapGroupCompleted {
            chain_id: self.chain_id,
            swap_group_id: Self::topic_bytes32(log, 1),
            completed_at: Self::data_u64(log, 0),
            block_number,
            tx_hash,
        })
    }

    fn parse_emergency_pause(
        &self,
        log: &Log,
        block_number: u64,
        tx_hash: H256,
    ) -> RelayerResult<ContractEvent> {
        Ok(ContractEvent::EmergencyPause {
            chain_id: self.chain_id,
            caller: Self::topic_address(log, 1),
            paused_at: Self::data_u64(log, 0),
            block_number,
            tx_hash,
        })
    }

    fn parse_emergency_unpause(
        &self,
        log: &Log,
        block_number: u64,
        tx_hash: H256,
    ) -> RelayerResult<ContractEvent> {
        Ok(ContractEvent::EmergencyUnpause {
            chain_id: self.chain_id,
            caller: Self::topic_address(log, 1),
            unpaused_at: Self::data_u64(log, 0),
            block_number,
            tx_hash,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ethers::types::{Bytes, Log, H256, U256, U64};

    fn addr(n: u8) -> Address {
        Address::from([n; 20])
    }

    fn pad_u64(v: u64) -> Vec<u8> {
        let mut out = vec![0u8; 32];
        U256::from(v).to_big_endian(&mut out);
        out
    }

    fn pad_bytes32(v: [u8; 32]) -> Vec<u8> {
        v.to_vec()
    }

    fn base_log(topic0: H256, topics: Vec<H256>, data: Vec<u8>) -> Log {
        let mut all_topics = vec![topic0];
        all_topics.extend(topics);
        Log {
            address: addr(0x11),
            topics: all_topics,
            data: Bytes::from(data),
            block_hash: None,
            block_number: Some(U64::from(42u64)),
            transaction_hash: Some(H256::from([0xabu8; 32])),
            transaction_index: None,
            log_index: None,
            transaction_log_index: None,
            log_type: None,
            removed: None,
        }
    }

    fn parser() -> EventParser {
        EventParser::new("0x1111111111111111111111111111111111111111", 10).unwrap()
    }

    #[test]
    fn topics_match_expected_signatures() {
        let expected = H256::from(ethers::utils::keccak256(
            b"TransactionBuffered(bytes32,address,address,bytes32,uint256)",
        ));
        assert_eq!(*topics::TRANSACTION_BUFFERED, expected);

        let expected_ready = H256::from(ethers::utils::keccak256(
            b"TransactionReady(bytes32,uint256)",
        ));
        assert_eq!(*topics::TRANSACTION_READY, expected_ready);
    }

    #[test]
    fn parses_transaction_buffered_log() {
        let tx_id = [0x22u8; 32];
        let origin = addr(0x33);
        let target = addr(0x44);
        let dependency = [0x55u8; 32];
        let timestamp = 1_700_000_000u64;

        let mut data = Vec::new();
        data.extend_from_slice(&pad_bytes32(dependency));
        data.extend_from_slice(&pad_u64(timestamp));

        let log = base_log(
            *topics::TRANSACTION_BUFFERED,
            vec![H256::from(tx_id), H256::from(origin), H256::from(target)],
            data,
        );

        let parsed = parser().parse_log(&log).unwrap();
        assert_eq!(
            parsed,
            ContractEvent::TransactionBuffered {
                chain_id: 10,
                tx_id,
                origin_rollup: origin,
                target_rollup: target,
                dependency_tx_id: dependency,
                timestamp,
                block_number: 42,
                tx_hash: H256::from([0xabu8; 32]),
            }
        );
    }

    #[test]
    fn parses_transaction_ready_log() {
        let tx_id = [0x01u8; 32];
        let resolved_at = 99u64;
        let log = base_log(
            *topics::TRANSACTION_READY,
            vec![H256::from(tx_id)],
            pad_u64(resolved_at),
        );
        let parsed = parser().parse_log(&log).unwrap();
        assert_eq!(
            parsed,
            ContractEvent::TransactionReady {
                chain_id: 10,
                tx_id,
                resolved_at,
                block_number: 42,
                tx_hash: H256::from([0xabu8; 32]),
            }
        );
    }

    #[test]
    fn parses_transaction_failed_log() {
        let tx_id = [0x02u8; 32];
        let reason = "boom";
        // dynamic string encoding: offset (32) + failed_at
        let mut data = Vec::new();
        data.extend_from_slice(&pad_u64(64)); // offset to string
        data.extend_from_slice(&pad_u64(777)); // failed_at
        data.extend_from_slice(&pad_u64(reason.len() as u64));
        let mut reason_bytes = reason.as_bytes().to_vec();
        while reason_bytes.len() % 32 != 0 {
            reason_bytes.push(0);
        }
        data.extend_from_slice(&reason_bytes);

        let log = base_log(*topics::TRANSACTION_FAILED, vec![H256::from(tx_id)], data);
        let parsed = parser().parse_log(&log).unwrap();
        assert_eq!(
            parsed,
            ContractEvent::TransactionFailed {
                chain_id: 10,
                tx_id,
                reason: "boom".to_string(),
                failed_at: 777,
                block_number: 42,
                tx_hash: H256::from([0xabu8; 32]),
            }
        );
    }

    #[test]
    fn parses_transaction_revealed_log() {
        let tx_id = [0x03u8; 32];
        let log = base_log(
            *topics::TRANSACTION_REVEALED,
            vec![H256::from(tx_id)],
            pad_u64(123),
        );
        let parsed = parser().parse_log(&log).unwrap();
        match parsed {
            ContractEvent::TransactionRevealed {
                tx_id: got,
                revealed_at,
                ..
            } => {
                assert_eq!(got, tx_id);
                assert_eq!(revealed_at, 123);
            }
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn parses_transaction_refunded_log() {
        let tx_id = [0x04u8; 32];
        let recipient = addr(0x55);
        let log = base_log(
            *topics::TRANSACTION_REFUNDED,
            vec![H256::from(tx_id), H256::from(recipient)],
            pad_u64(456),
        );
        let parsed = parser().parse_log(&log).unwrap();
        match parsed {
            ContractEvent::TransactionRefunded {
                tx_id: got,
                recipient: got_r,
                refunded_at,
                ..
            } => {
                assert_eq!(got, tx_id);
                assert_eq!(got_r, recipient);
                assert_eq!(refunded_at, 456);
            }
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn parses_swap_group_created_log() {
        let group = [0x06u8; 32];
        let creator = addr(0x77);
        let log = base_log(
            *topics::SWAP_GROUP_CREATED,
            vec![H256::from(group), H256::from(creator)],
            pad_u64(888),
        );
        let parsed = parser().parse_log(&log).unwrap();
        match parsed {
            ContractEvent::SwapGroupCreated {
                swap_group_id,
                creator: got_creator,
                created_at,
                ..
            } => {
                assert_eq!(swap_group_id, group);
                assert_eq!(got_creator, creator);
                assert_eq!(created_at, 888);
            }
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn parses_swap_group_completed_log() {
        let group = [0x07u8; 32];
        let log = base_log(
            *topics::SWAP_GROUP_COMPLETED,
            vec![H256::from(group)],
            pad_u64(999),
        );
        let parsed = parser().parse_log(&log).unwrap();
        match parsed {
            ContractEvent::SwapGroupCompleted {
                swap_group_id,
                completed_at,
                ..
            } => {
                assert_eq!(swap_group_id, group);
                assert_eq!(completed_at, 999);
            }
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn unknown_topic_returns_unknown() {
        let log = base_log(H256::from([0x99u8; 32]), vec![], vec![]);
        let parsed = parser().parse_log(&log).unwrap();
        assert!(matches!(parsed, ContractEvent::Unknown { .. }));
    }

    #[test]
    fn resolve_dependency_selector_matches_keccak() {
        let expected = &ethers::utils::keccak256(b"resolve_dependency(bytes32)")[..4];
        assert_eq!(resolve_dependency_selector(), expected);
    }
}
