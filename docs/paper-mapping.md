# Paper to code mapping

Tesseract is based on *Towards Universal Atomic Composability: A Formal Model for Multi-Rollup Environments on Ethereum* ([arXiv:2311.00422](https://arxiv.org/abs/2311.00422), [source](https://github.com/sarkar-dipankar/tesseract-paper)). This page shows which parts of the paper the code implements. Today the code covers only part of the model.

The links point to commit `365b74c`. "Partial" means that something in the code plays the same role with different rules.

## Definitions and parameters

| Paper | Status | Code | Difference |
|---|---|---|---|
| `R`, set of rollups | Partial | `origin_rollup` and `target_rollup` in [`BufferedTransaction`](https://github.com/cryptuon/tesseract/blob/365b74c5f0087b752c51d103eb0b4b0734dbc6ab/contracts/TesseractBuffer.vy#L83) | The contract stores two addresses per transaction. It keeps no list of rollups. |
| `T`, set of transactions | Implemented | [`BufferedTransaction`](https://github.com/cryptuon/tesseract/blob/365b74c5f0087b752c51d103eb0b4b0734dbc6ab/contracts/TesseractBuffer.vy#L83) | Identified by a `tx_id` that the caller chooses. |
| `P_d`, decentralized common pool | Not implemented | — | Accounts with `RESOLVE_ROLE`, normally the relayer, stand in for the pool. There is no consensus between nodes. |
| `K`, key per transaction | Not implemented | — | Access depends on roles ([`_check_role`](https://github.com/cryptuon/tesseract/blob/365b74c5f0087b752c51d103eb0b4b0734dbc6ab/contracts/TesseractBuffer.vy#L170)), not on a key for each transaction. |
| `τ`, timestamp | Partial | `timestamp` in [`buffer_transaction`](https://github.com/cryptuon/tesseract/blob/365b74c5f0087b752c51d103eb0b4b0734dbc6ab/contracts/TesseractBuffer.vy#L247) | The caller sets it, from now up to `MAX_FUTURE_TIMESTAMP` ahead. In the paper, the majority of the pool sets it. |
| `B`, buffer | Implemented | [`buffer_transaction`](https://github.com/cryptuon/tesseract/blob/365b74c5f0087b752c51d103eb0b4b0734dbc6ab/contracts/TesseractBuffer.vy#L247) | Every transaction enters the buffer. In the paper, only those with open dependencies do. |
| `δ`, maximum timestamp difference | Not implemented | — | No code compares the timestamps of two transactions. `coordination_window` limits the time for each transaction separately. |
| `τ_max`, maximum time in the buffer | Partial | `coordination_window` and `expiry` in [`buffer_transaction`](https://github.com/cryptuon/tesseract/blob/365b74c5f0087b752c51d103eb0b4b0734dbc6ab/contracts/TesseractBuffer.vy#L247) | Expiry is `timestamp + coordination_window`, so it counts from the requested time, not from entry into the buffer. The default window is 30 seconds. |
| `B_max`, buffer capacity | Not implemented | — | [`MAX_TRANSACTIONS_PER_BLOCK`](https://github.com/cryptuon/tesseract/blob/365b74c5f0087b752c51d103eb0b4b0734dbc6ab/contracts/TesseractBuffer.vy#L105) limits new entries per block, not the size of the buffer. |
| `P_R`, rejection policy for a full buffer | Not implemented | — | Without a capacity there is nothing to make room for. |
| `D_max`, maximum resolution attempts | Not implemented | — | `resolve_dependency` can be called again until the transaction expires. |

## Operations

| Paper | Status | Code | Difference |
|---|---|---|---|
| Publish | Partial | [`buffer_transaction`](https://github.com/cryptuon/tesseract/blob/365b74c5f0087b752c51d103eb0b4b0734dbc6ab/contracts/TesseractBuffer.vy#L247), [`buffer_transaction_with_commitment`](https://github.com/cryptuon/tesseract/blob/365b74c5f0087b752c51d103eb0b4b0734dbc6ab/contracts/TesseractBuffer.vy#L404) | A caller with `BUFFER_ROLE` writes directly to the contract. |
| Buffer | Implemented | [`buffer_transaction`](https://github.com/cryptuon/tesseract/blob/365b74c5f0087b752c51d103eb0b4b0734dbc6ab/contracts/TesseractBuffer.vy#L247) | See `B` above. |
| Resolve | Partial | [`resolve_dependency`](https://github.com/cryptuon/tesseract/blob/365b74c5f0087b752c51d103eb0b4b0734dbc6ab/contracts/TesseractBuffer.vy#L300), [`get_resolvable_for_chain`](https://github.com/cryptuon/tesseract/blob/365b74c5f0087b752c51d103eb0b4b0734dbc6ab/relayer/src/coordination/dependency.rs#L174) in the relayer | Checks that one named dependency is `READY` or `EXECUTED` in the same contract. The relayer decides when to call it. |
| Verify | Not implemented | — | The relayer is trusted ([#16](https://github.com/cryptuon/tesseract/issues/16)). The commit-reveal check in [`reveal_transaction`](https://github.com/cryptuon/tesseract/blob/365b74c5f0087b752c51d103eb0b4b0734dbc6ab/contracts/TesseractBuffer.vy#L478) only proves that a payload matches its earlier commitment. |
| Rejection and notification | Partial | [`expire_swap_group`](https://github.com/cryptuon/tesseract/blob/365b74c5f0087b752c51d103eb0b4b0734dbc6ab/contracts/TesseractBuffer.vy#L568), [`_record_failure`](https://github.com/cryptuon/tesseract/blob/365b74c5f0087b752c51d103eb0b4b0734dbc6ab/contracts/TesseractBuffer.vy#L205) | `expire_swap_group` marks the legs `EXPIRED` and emits `TransactionFailed`. In `resolve_dependency`, the failure ends in a revert, so its state change and event are undone too. |

## Staking and misbehaviour

| Paper | Status | Code | Difference |
|---|---|---|---|
| Stake for every rollup | Not implemented | [`register`](https://github.com/cryptuon/tesseract/blob/365b74c5f0087b752c51d103eb0b4b0734dbc6ab/contracts/RelayerRegistry.vy#L122) | `RelayerRegistry` takes a stake from relayers, not from rollups. |
| Watchers and misbehaviour proofs | Not implemented | — | No function accepts a proof. |
| Slashing | Partial | [`_slash`](https://github.com/cryptuon/tesseract/blob/365b74c5f0087b752c51d103eb0b4b0734dbc6ab/contracts/RelayerRegistry.vy#L260), [`check_and_slash_inactive`](https://github.com/cryptuon/tesseract/blob/365b74c5f0087b752c51d103eb0b4b0734dbc6ab/contracts/RelayerRegistry.vy#L279) | Relayers lose stake for failed tasks and missed heartbeats, not after a proof. |

## Zero-knowledge proofs

The sections "Atomic composability & ZK-proofs" and "Incorporating Zk-proofs" are not implemented. No contract verifies a proof.

## In the code but not in the paper

- **Swap groups:** up to `MAX_SWAP_GROUP_SIZE` (4) legs that are ready or expire together ([`add_to_swap_group`](https://github.com/cryptuon/tesseract/blob/365b74c5f0087b752c51d103eb0b4b0734dbc6ab/contracts/TesseractBuffer.vy#L515), [`expire_swap_group`](https://github.com/cryptuon/tesseract/blob/365b74c5f0087b752c51d103eb0b4b0734dbc6ab/contracts/TesseractBuffer.vy#L568)).
- **Commit-reveal:** hides the payload until the reveal ([`buffer_transaction_with_commitment`](https://github.com/cryptuon/tesseract/blob/365b74c5f0087b752c51d103eb0b4b0734dbc6ab/contracts/TesseractBuffer.vy#L404), [`reveal_transaction`](https://github.com/cryptuon/tesseract/blob/365b74c5f0087b752c51d103eb0b4b0734dbc6ab/contracts/TesseractBuffer.vy#L478)).
- **Minimum delay:** `MIN_RESOLUTION_DELAY` blocks between buffering and resolution.
- **Circuit breaker, pause and refund state:** [`_check_circuit_breaker`](https://github.com/cryptuon/tesseract/blob/365b74c5f0087b752c51d103eb0b4b0734dbc6ab/contracts/TesseractBuffer.vy#L185), [`emergency_pause`](https://github.com/cryptuon/tesseract/blob/365b74c5f0087b752c51d103eb0b4b0734dbc6ab/contracts/TesseractBuffer.vy#L622), [`claim_refund`](https://github.com/cryptuon/tesseract/blob/365b74c5f0087b752c51d103eb0b4b0734dbc6ab/contracts/TesseractBuffer.vy#L546).

Related work: the formal model of the buffer state machine ([#45](https://github.com/cryptuon/tesseract/issues/45)) and the trust model ([#16](https://github.com/cryptuon/tesseract/issues/16)).
