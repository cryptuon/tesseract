"""
Tests for DeFi security features in TesseractBuffer.

Tests cover:
- Flash loan protection (MIN_RESOLUTION_DELAY)
- MEV protection (commit-reveal pattern)
- Swap group tracking
- Refund mechanism

Note: These tests may fail on py-evm 0.10.x due to enum comparison bug.
They work correctly on real networks (testnets/mainnet) and with other EVM backends.
"""

from pathlib import Path

import pytest
from eth_tester.exceptions import TransactionFailed
from eth_utils import keccak
from vyper import compile_code
from web3 import Web3

# Vyper 0.3.x enums are bit flags starting at 1:
# TransactionState: EMPTY=1, BUFFERED=2, READY=4, ...
# SwapState: EMPTY=1, OPEN=2, MATCHED=4, EXECUTING=8, COMPLETED=16, REFUNDED=32, CANCELLED=64


# Load fresh contract for these tests (not session-scoped)
@pytest.fixture
def defi_contract(w3, owner, operator):
    """Deploy fresh TesseractBuffer with new DeFi features."""
    contract_path = Path(__file__).parent.parent / "contracts" / "TesseractBuffer.vy"
    with open(contract_path) as f:
        source = f.read()

    compiled = compile_code(source, output_formats=["bytecode", "abi"])

    Contract = w3.eth.contract(abi=compiled["abi"], bytecode=compiled["bytecode"])
    tx_hash = Contract.constructor().transact({"from": owner})
    tx_receipt = w3.eth.wait_for_transaction_receipt(tx_hash)

    contract = w3.eth.contract(address=tx_receipt.contractAddress, abi=compiled["abi"])

    # Grant roles to operator
    BUFFER_ROLE = Web3.keccak(text="BUFFER_ROLE")
    RESOLVE_ROLE = Web3.keccak(text="RESOLVE_ROLE")
    contract.functions.grant_role(BUFFER_ROLE, operator).transact({"from": owner})
    contract.functions.grant_role(RESOLVE_ROLE, operator).transact({"from": owner})

    return contract


class TestFlashLoanProtection:
    """Test flash loan protection via block delay."""

    def test_cannot_resolve_same_block(self, defi_contract, operator, w3):
        """Cannot resolve a transaction in the same block it was buffered."""
        tx_id = keccak(b"flash_loan_test")
        origin = "0x1111111111111111111111111111111111111111"
        target = "0x2222222222222222222222222222222222222222"
        payload = b"test_payload"
        future_ts = w3.eth.get_block("latest").timestamp + 60

        # Buffer transaction
        defi_contract.functions.buffer_transaction(
            tx_id, origin, target, payload, bytes(32), future_ts
        ).transact({"from": operator})

        # Try to resolve immediately - should fail due to MIN_RESOLUTION_DELAY
        with pytest.raises(Exception) as exc_info:
            defi_contract.functions.resolve_dependency(tx_id).transact(
                {"from": operator}
            )

        error_msg = str(exc_info.value).lower()
        assert (
            "flash loan" in error_msg
            or "too soon" in error_msg
            or "revert" in error_msg
        )


class TestCommitReveal:
    """Test commit-reveal MEV protection."""

    def test_buffer_with_commitment(self, defi_contract, operator, w3):
        """Can buffer a transaction with commitment hash."""
        tx_id = keccak(b"commit_reveal_test")
        origin = "0x1111111111111111111111111111111111111111"
        target = "0x2222222222222222222222222222222222222222"
        future_ts = w3.eth.get_block("latest").timestamp + 60

        # Create commitment
        payload = b"secret_swap_data"
        secret = keccak(b"my_secret")
        commitment_hash = Web3.keccak(payload + secret)

        # Buffer with commitment
        defi_contract.functions.buffer_transaction_with_commitment(
            tx_id,
            origin,
            target,
            commitment_hash,
            bytes(32),
            future_ts,
            bytes(32),  # no swap group
            operator,  # refund_recipient
        ).transact({"from": operator})

        # Verify transaction is buffered
        tx = defi_contract.functions.get_transaction(tx_id).call()
        assert tx[5] == 2  # BUFFERED state

    def test_reveal_requires_correct_secret(self, defi_contract, operator, w3):
        """Reveal with wrong secret fails."""
        tx_id = keccak(b"wrong_secret_test")
        origin = "0x1111111111111111111111111111111111111111"
        target = "0x2222222222222222222222222222222222222222"
        future_ts = w3.eth.get_block("latest").timestamp + 60

        payload = b"real_payload_data"
        real_secret = keccak(b"real_secret")
        wrong_secret = keccak(b"wrong_secret")
        commitment_hash = Web3.keccak(payload + real_secret)

        # Buffer
        defi_contract.functions.buffer_transaction_with_commitment(
            tx_id,
            origin,
            target,
            commitment_hash,
            bytes(32),
            future_ts,
            bytes(32),
            operator,
        ).transact({"from": operator})

        # Mine a block
        w3.testing.mine()

        # Try to reveal with wrong secret
        with pytest.raises(Exception) as exc_info:
            defi_contract.functions.reveal_transaction(
                tx_id, payload, wrong_secret
            ).transact({"from": operator})

        error_msg = str(exc_info.value).lower()
        assert (
            "mismatch" in error_msg or "invalid" in error_msg or "revert" in error_msg
        )


class TestSwapGroups:
    """Test swap group tracking for atomic multi-leg swaps."""

    def test_create_swap_group(self, defi_contract, operator, w3):
        """Can create transactions in a swap group."""
        swap_group_id = keccak(b"swap_group_1")
        tx_id_1 = keccak(b"leg_1")
        tx_id_2 = keccak(b"leg_2")
        future_ts = w3.eth.get_block("latest").timestamp + 60

        origin = "0x1111111111111111111111111111111111111111"
        target = "0x2222222222222222222222222222222222222222"

        # Buffer first leg with swap group
        defi_contract.functions.buffer_transaction_with_commitment(
            tx_id_1,
            origin,
            target,
            keccak(b"c1"),
            bytes(32),
            future_ts,
            swap_group_id,
            operator,
        ).transact({"from": operator})

        # Check group count
        assert defi_contract.functions.swap_group_count(swap_group_id).call() == 1

        # Buffer second leg
        defi_contract.functions.buffer_transaction_with_commitment(
            tx_id_2,
            target,
            origin,
            keccak(b"c2"),
            bytes(32),
            future_ts,
            swap_group_id,
            operator,
        ).transact({"from": operator})

        assert defi_contract.functions.swap_group_count(swap_group_id).call() == 2

    def test_add_to_existing_swap_group(self, defi_contract, operator, w3):
        """Can add an existing transaction to a swap group."""
        swap_group_id = keccak(b"add_to_group")
        tx_id = keccak(b"add_tx")
        future_ts = w3.eth.get_block("latest").timestamp + 60

        origin = "0x1111111111111111111111111111111111111111"
        target = "0x2222222222222222222222222222222222222222"

        # Buffer without swap group
        defi_contract.functions.buffer_transaction(
            tx_id, origin, target, b"payload", bytes(32), future_ts
        ).transact({"from": operator})

        # Add to swap group
        defi_contract.functions.add_to_swap_group(tx_id, swap_group_id).transact(
            {"from": operator}
        )

        # Verify
        assert defi_contract.functions.swap_group_count(swap_group_id).call() == 1

    def test_swap_group_max_size(self, defi_contract, operator, w3):
        """Swap group respects max size limit (4)."""
        swap_group_id = keccak(b"full_group")
        origin = "0x1111111111111111111111111111111111111111"
        target = "0x2222222222222222222222222222222222222222"
        future_ts = w3.eth.get_block("latest").timestamp + 60

        # Fill group to max (4)
        for i in range(4):
            tx_id = keccak(f"tx_{i}".encode())
            defi_contract.functions.buffer_transaction_with_commitment(
                tx_id,
                origin,
                target,
                keccak(f"c_{i}".encode()),
                bytes(32),
                future_ts,
                swap_group_id,
                operator,
            ).transact({"from": operator})

        # Try to add 5th - should fail
        with pytest.raises(Exception) as exc_info:
            defi_contract.functions.buffer_transaction_with_commitment(
                keccak(b"tx_5"),
                origin,
                target,
                keccak(b"c_5"),
                bytes(32),
                future_ts,
                swap_group_id,
                operator,
            ).transact({"from": operator})

        assert (
            "full" in str(exc_info.value).lower()
            or "revert" in str(exc_info.value).lower()
        )

    def test_get_swap_group_status(self, defi_contract, operator, w3):
        """Can query swap group status."""
        swap_group_id = keccak(b"status_group")
        tx_id = keccak(b"status_tx")
        future_ts = w3.eth.get_block("latest").timestamp + 60

        origin = "0x1111111111111111111111111111111111111111"
        target = "0x2222222222222222222222222222222222222222"

        defi_contract.functions.buffer_transaction_with_commitment(
            tx_id,
            origin,
            target,
            keccak(b"c1"),
            bytes(32),
            future_ts,
            swap_group_id,
            operator,
        ).transact({"from": operator})

        total, ready, all_ready = defi_contract.functions.get_swap_group_status(
            swap_group_id
        ).call()
        assert total == 1
        assert ready == 0
        assert all_ready is False

    @staticmethod
    def _buffer_grouped_legs(contract, w3, sender, swap_group_id, names):
        """Buffer one plain leg per name and add each to the swap group."""
        origin = "0x1111111111111111111111111111111111111111"
        target = "0x2222222222222222222222222222222222222222"
        tx_ids = []
        for name in names:
            ts = w3.eth.get_block("latest").timestamp + 1
            tx_id = keccak(name)
            contract.functions.buffer_transaction(
                tx_id, origin, target, b"payload", bytes(32), ts
            ).transact({"from": sender})
            contract.functions.add_to_swap_group(tx_id, swap_group_id).transact(
                {"from": sender}
            )
            tx_ids.append(tx_id)
        return tx_ids

    def test_execute_grouped_leg_requires_whole_group_ready(
        self, defi_contract, operator, w3
    ):
        """A grouped leg cannot be executed while another leg is still BUFFERED."""
        swap_group_id = keccak(b"execute_group")
        leg_1, leg_2 = self._buffer_grouped_legs(
            defi_contract, w3, operator, swap_group_id, [b"exec_leg_1", b"exec_leg_2"]
        )
        w3.testing.mine(2)  # MIN_RESOLUTION_DELAY
        defi_contract.functions.resolve_dependency(leg_1).transact({"from": operator})

        with pytest.raises(Exception) as exc_info:
            defi_contract.functions.mark_transaction_executed(leg_1).transact(
                {"from": operator}
            )
        assert "swap group not ready" in str(exc_info.value).lower()
        assert defi_contract.functions.get_transaction_state(leg_1).call() == 4

        defi_contract.functions.resolve_dependency(leg_2).transact({"from": operator})
        defi_contract.functions.mark_transaction_executed(leg_1).transact(
            {"from": operator}
        )
        defi_contract.functions.mark_transaction_executed(leg_2).transact(
            {"from": operator}
        )
        assert defi_contract.functions.get_transaction_state(leg_1).call() == 8
        assert defi_contract.functions.get_transaction_state(leg_2).call() == 8

    def test_expire_swap_group_resets_ready_count(self, defi_contract, operator, w3):
        """Expiring a fully ready group leaves no legs counted as ready."""
        swap_group_id = keccak(b"expire_group")
        legs = self._buffer_grouped_legs(
            defi_contract, w3, operator, swap_group_id, [b"exp_leg_1", b"exp_leg_2"]
        )
        w3.testing.mine(2)  # MIN_RESOLUTION_DELAY
        for leg in legs:
            defi_contract.functions.resolve_dependency(leg).transact({"from": operator})
        status = defi_contract.functions.get_swap_group_status(swap_group_id).call()
        assert tuple(status) == (2, 2, True)

        # Move past the 30 second coordination window
        w3.testing.timeTravel(w3.eth.get_block("latest").timestamp + 60)
        defi_contract.functions.expire_swap_group(swap_group_id).transact(
            {"from": operator}
        )

        for leg in legs:
            assert defi_contract.functions.get_transaction_state(leg).call() == 32
        total, ready, all_ready = defi_contract.functions.get_swap_group_status(
            swap_group_id
        ).call()
        assert (total, ready, all_ready) == (2, 0, False)

    def test_only_group_creator_or_owner_can_add_legs(
        self, defi_contract, owner, operator, resolver, w3
    ):
        """Another BUFFER_ROLE holder cannot add legs to someone else's group."""
        BUFFER_ROLE = Web3.keccak(text="BUFFER_ROLE")
        other_operator = resolver
        defi_contract.functions.grant_role(BUFFER_ROLE, other_operator).transact(
            {"from": owner}
        )
        defi_contract.functions.grant_role(BUFFER_ROLE, owner).transact({"from": owner})

        swap_group_id = keccak(b"owned_group")
        origin = "0x1111111111111111111111111111111111111111"
        target = "0x2222222222222222222222222222222222222222"
        future_ts = w3.eth.get_block("latest").timestamp + 60

        defi_contract.functions.buffer_transaction_with_commitment(
            keccak(b"owned_leg_1"),
            origin,
            target,
            keccak(b"c1"),
            bytes(32),
            future_ts,
            swap_group_id,
            operator,
        ).transact({"from": operator})
        assert (
            defi_contract.functions.swap_group_creator(swap_group_id).call() == operator
        )

        # Another operator can neither buffer into the group ...
        with pytest.raises(Exception) as exc_info:
            defi_contract.functions.buffer_transaction_with_commitment(
                keccak(b"intruder_leg_1"),
                target,
                origin,
                keccak(b"c2"),
                bytes(32),
                future_ts,
                swap_group_id,
                other_operator,
            ).transact({"from": other_operator})
        assert "not swap group creator" in str(exc_info.value).lower()

        # ... nor add an existing transaction to it
        intruder_tx = keccak(b"intruder_leg_2")
        defi_contract.functions.buffer_transaction(
            intruder_tx, target, origin, b"payload", bytes(32), future_ts
        ).transact({"from": other_operator})
        with pytest.raises(Exception) as exc_info:
            defi_contract.functions.add_to_swap_group(
                intruder_tx, swap_group_id
            ).transact({"from": other_operator})
        assert "not swap group creator" in str(exc_info.value).lower()
        assert defi_contract.functions.swap_group_count(swap_group_id).call() == 1

        # The creator and the owner can
        defi_contract.functions.buffer_transaction_with_commitment(
            keccak(b"owned_leg_2"),
            target,
            origin,
            keccak(b"c3"),
            bytes(32),
            future_ts,
            swap_group_id,
            operator,
        ).transact({"from": operator})
        owner_tx = keccak(b"owner_leg")
        defi_contract.functions.buffer_transaction(
            owner_tx, origin, target, b"payload", bytes(32), future_ts
        ).transact({"from": owner})
        defi_contract.functions.add_to_swap_group(owner_tx, swap_group_id).transact(
            {"from": owner}
        )
        assert defi_contract.functions.swap_group_count(swap_group_id).call() == 3


class TestRefundMechanism:
    """Test refund mechanism for expired/failed transactions."""

    def test_cannot_refund_buffered(self, defi_contract, operator, w3):
        """Cannot claim refund for still-buffered transaction."""
        tx_id = keccak(b"no_refund_test")
        origin = "0x1111111111111111111111111111111111111111"
        target = "0x2222222222222222222222222222222222222222"
        future_ts = w3.eth.get_block("latest").timestamp + 60

        defi_contract.functions.buffer_transaction(
            tx_id, origin, target, b"payload", bytes(32), future_ts
        ).transact({"from": operator})

        # Try to claim refund - should fail
        with pytest.raises(Exception) as exc_info:
            defi_contract.functions.claim_refund(tx_id).transact({"from": operator})

        assert (
            "refundable" in str(exc_info.value).lower()
            or "revert" in str(exc_info.value).lower()
        )


class TestAtomicSwapCoordinator:
    """Test AtomicSwapCoordinator contract."""

    @pytest.fixture
    def swap_contract(self, w3, owner):
        """Deploy AtomicSwapCoordinator for testing."""
        contract_path = (
            Path(__file__).parent.parent / "contracts" / "AtomicSwapCoordinator.vy"
        )
        with open(contract_path) as f:
            source = f.read()

        compiled = compile_code(source, output_formats=["abi", "bytecode"])

        SwapContract = w3.eth.contract(
            abi=compiled["abi"], bytecode=compiled["bytecode"]
        )

        tx_hash = SwapContract.constructor().transact({"from": owner})
        tx_receipt = w3.eth.wait_for_transaction_receipt(tx_hash)

        return w3.eth.contract(address=tx_receipt.contractAddress, abi=compiled["abi"])

    def test_create_swap_order(self, swap_contract, owner, w3):
        """Can create a swap order."""
        order_id = keccak(b"order_1")

        offer_chain = "0x1111111111111111111111111111111111111111"
        offer_token = "0xaAaAaAaaAaAaAaaAaAAAAAAAAaaaAaAaAaaAaaAa"
        want_chain = "0x2222222222222222222222222222222222222222"
        want_token = "0xbBbBBBBbbBBBbbbBbbBbbbbBBbBbbbbBbBbbBBbB"

        deadline = w3.eth.get_block("latest").timestamp + 3600  # 1 hour

        swap_contract.functions.create_swap_order(
            order_id,
            offer_chain,
            offer_token,
            1000,
            want_chain,
            want_token,
            2000,
            1800,  # min_receive
            deadline,
            50,  # 0.5% relayer reward
            "0x0000000000000000000000000000000000000000",  # open order
        ).transact({"from": owner})

        order = swap_contract.functions.get_order(order_id).call()
        assert order[0] == order_id
        assert order[1] == owner
        assert order[5] == 1000  # offer_amount
        assert order[8] == 2000  # want_amount

    def test_take_swap_order(self, swap_contract, owner, w3):
        """Can take a swap order."""
        order_id = keccak(b"take_order")
        taker = w3.eth.accounts[1]

        offer_chain = "0x1111111111111111111111111111111111111111"
        offer_token = "0xaAaAaAaaAaAaAaaAaAAAAAAAAaaaAaAaAaaAaaAa"
        want_chain = "0x2222222222222222222222222222222222222222"
        want_token = "0xbBbBBBBbbBBBbbbBbbBbbbbBBbBbbbbBbBbbBBbB"

        deadline = w3.eth.get_block("latest").timestamp + 3600

        # Create order
        swap_contract.functions.create_swap_order(
            order_id,
            offer_chain,
            offer_token,
            1000,
            want_chain,
            want_token,
            2000,
            1800,
            deadline,
            50,
            "0x0000000000000000000000000000000000000000",
        ).transact({"from": owner})

        # Take order (full fill)
        swap_contract.functions.take_swap_order(order_id, 1000).transact(  # full amount
            {"from": taker}
        )

        order = swap_contract.functions.get_order(order_id).call()
        assert order[13] == 1000  # filled_offer_amount
        assert order[12] == 4  # MATCHED state

    def test_calculate_expected_receive(self, swap_contract, owner, w3):
        """Can calculate expected receive amount."""
        order_id = keccak(b"calc_order")

        offer_chain = "0x1111111111111111111111111111111111111111"
        offer_token = "0xaAaAaAaaAaAaAaaAaAAAAAAAAaaaAaAaAaaAaaAa"
        want_chain = "0x2222222222222222222222222222222222222222"
        want_token = "0xbBbBBBBbbBBBbbbBbbBbbbbBBbBbbbbBbBbbBBbB"

        deadline = w3.eth.get_block("latest").timestamp + 3600

        swap_contract.functions.create_swap_order(
            order_id,
            offer_chain,
            offer_token,
            1000,
            want_chain,
            want_token,
            2000,
            1800,
            deadline,
            50,
            "0x0000000000000000000000000000000000000000",
        ).transact({"from": owner})

        # Calculate for partial fill
        expected = swap_contract.functions.calculate_expected_receive(
            order_id, 500
        ).call()
        assert expected == 1000  # 500 * 2000 / 1000 = 1000

    def test_cancel_order(self, swap_contract, owner, w3):
        """Maker can cancel unfilled order."""
        order_id = keccak(b"cancel_order")

        offer_chain = "0x1111111111111111111111111111111111111111"
        offer_token = "0xaAaAaAaaAaAaAaaAaAAAAAAAAaaaAaAaAaaAaaAa"
        want_chain = "0x2222222222222222222222222222222222222222"
        want_token = "0xbBbBBBBbbBBBbbbBbbBbbbbBBbBbbbbBbBbbBBbB"

        deadline = w3.eth.get_block("latest").timestamp + 3600

        swap_contract.functions.create_swap_order(
            order_id,
            offer_chain,
            offer_token,
            1000,
            want_chain,
            want_token,
            2000,
            1800,
            deadline,
            50,
            "0x0000000000000000000000000000000000000000",
        ).transact({"from": owner})

        # Cancel
        swap_contract.functions.cancel_order(order_id).transact({"from": owner})

        order = swap_contract.functions.get_order(order_id).call()
        assert order[12] == 64  # CANCELLED state

    def test_partial_fill(self, swap_contract, owner, w3):
        """Can partially fill an order."""
        order_id = keccak(b"partial_order")
        taker = w3.eth.accounts[1]

        offer_chain = "0x1111111111111111111111111111111111111111"
        offer_token = "0xaAaAaAaaAaAaAaaAaAAAAAAAAaaaAaAaAaaAaaAa"
        want_chain = "0x2222222222222222222222222222222222222222"
        want_token = "0xbBbBBBBbbBBBbbbBbbBbbbbBBbBbbbbBbBbbBBbB"

        deadline = w3.eth.get_block("latest").timestamp + 3600

        # Create order for 1000
        swap_contract.functions.create_swap_order(
            order_id,
            offer_chain,
            offer_token,
            1000,
            want_chain,
            want_token,
            2000,
            1800,
            deadline,
            50,
            "0x0000000000000000000000000000000000000000",
        ).transact({"from": owner})

        # Take partial (500)
        swap_contract.functions.take_swap_order(order_id, 500).transact({"from": taker})

        order = swap_contract.functions.get_order(order_id).call()
        assert order[13] == 500  # filled_offer_amount
        assert order[12] == 2  # Still OPEN (not fully filled)

        # Check remaining
        remaining = swap_contract.functions.get_remaining_offer(order_id).call()
        assert remaining == 500

    def test_is_order_fillable(self, swap_contract, owner, w3):
        """Can check if order is fillable."""
        order_id = keccak(b"fillable_order")

        offer_chain = "0x1111111111111111111111111111111111111111"
        offer_token = "0xaAaAaAaaAaAaAaaAaAAAAAAAAaaaAaAaAaaAaaAa"
        want_chain = "0x2222222222222222222222222222222222222222"
        want_token = "0xbBbBBBBbbBBBbbbBbbBbbbbBBbBbbbbBbBbbBBbB"

        deadline = w3.eth.get_block("latest").timestamp + 3600

        swap_contract.functions.create_swap_order(
            order_id,
            offer_chain,
            offer_token,
            1000,
            want_chain,
            want_token,
            2000,
            1800,
            deadline,
            50,
            "0x0000000000000000000000000000000000000000",
        ).transact({"from": owner})

        assert swap_contract.functions.is_order_fillable(order_id).call() is True

        # Cancel
        swap_contract.functions.cancel_order(order_id).transact({"from": owner})

        assert swap_contract.functions.is_order_fillable(order_id).call() is False

    def _create_order(self, swap_contract, owner, w3, name, offer_amount, want_amount):
        """Create an open order with the given amounts and return its id."""
        order_id = keccak(name)
        deadline = w3.eth.get_block("latest").timestamp + 3600
        swap_contract.functions.create_swap_order(
            order_id,
            "0x1111111111111111111111111111111111111111",
            "0xaAaAaAaaAaAaAaaAaAAAAAAAAaaaAaAaAaaAaaAa",
            offer_amount,
            "0x2222222222222222222222222222222222222222",
            "0xbBbBBBBbbBBBbbbBbbBbbbbBBbBbbbbBbBbbBBbB",
            want_amount,
            want_amount,  # min_receive
            deadline,
            50,
            "0x0000000000000000000000000000000000000000",
        ).transact({"from": owner})
        return order_id

    @pytest.fixture
    def matched_order(self, swap_contract, owner, w3):
        order_id = self._create_order(
            swap_contract, owner, w3, b"matched", 10000, 10000
        )
        for taker in w3.eth.accounts[1:3]:
            swap_contract.functions.take_swap_order(order_id, 5000).transact(
                {"from": taker}
            )
        return order_id

    def test_only_operator_can_complete(self, swap_contract, matched_order, owner, w3):
        operator = w3.eth.accounts[3]
        complete = swap_contract.functions.mark_swap_completed(
            matched_order, owner, 10000
        )
        with pytest.raises(TransactionFailed, match="Not operator"):
            complete.transact({"from": operator})

        grant = swap_contract.functions.set_operator(operator, True)
        with pytest.raises(TransactionFailed, match="Not owner"):
            grant.transact({"from": operator})
        grant.transact({"from": owner})
        complete.transact({"from": operator})
        assert (
            swap_contract.functions.get_order(matched_order).call()[12] == 16
        )  # COMPLETED

    def test_reward_once_per_order(self, swap_contract, matched_order, owner, w3):
        relayer = w3.eth.accounts[3]
        swap_contract.functions.set_operator(relayer, True).transact({"from": owner})
        swap_contract.functions.mark_swap_completed(matched_order, owner, 0).transact(
            {"from": relayer}
        )
        record = swap_contract.functions.record_relayer_reward
        tx = record(relayer, matched_order, 50000).transact({"from": owner})
        receipt = w3.eth.get_transaction_receipt(tx)
        event = swap_contract.events.RelayerRewardRecorded().process_receipt(receipt)[0]
        assert event["args"]["gas_used"] == 50000
        assert swap_contract.functions.relayer_rewards(relayer).call() == 50
        for recipient in (relayer, w3.eth.accounts[4]):
            with pytest.raises(TransactionFailed, match="Reward already recorded"):
                record(recipient, matched_order, 50000).transact({"from": owner})

    @pytest.mark.parametrize("participant", [0, 1, 2])
    def test_only_participants_can_refund(
        self, swap_contract, matched_order, owner, w3, participant
    ):
        stranger = w3.eth.accounts[3]
        other = self._create_order(swap_contract, owner, w3, b"other", 10, 10)
        swap_contract.functions.take_swap_order(other, 10).transact({"from": stranger})
        w3.testing.timeTravel(w3.eth.get_block("latest").timestamp + 3601)
        refund = swap_contract.functions.initiate_refund(matched_order)
        with pytest.raises(TransactionFailed, match="Not authorized"):
            refund.transact({"from": stranger})
        refund.transact({"from": w3.eth.accounts[participant]})
        assert (
            swap_contract.functions.get_order(matched_order).call()[12] == 32
        )  # REFUNDED

    def test_identical_fills_in_one_block_get_distinct_records(
        self, swap_contract, owner, w3
    ):
        """Two identical fills by one taker in one block are both recorded."""
        order_id = self._create_order(
            swap_contract, owner, w3, b"same_block_fills", 1000, 2000
        )

        # A helper contract takes the same fill twice in one transaction, so
        # both fills share the taker, the amount and block.timestamp.
        helper_source = """
interface Coordinator:
    def take_swap_order(order_id: bytes32, fill_amount: uint256) -> bytes32: nonpayable

@external
def take_twice(coordinator: address, order_id: bytes32, fill_amount: uint256):
    Coordinator(coordinator).take_swap_order(order_id, fill_amount)
    Coordinator(coordinator).take_swap_order(order_id, fill_amount)
"""
        compiled = compile_code(helper_source, output_formats=["abi", "bytecode"])
        tx_hash = (
            w3.eth.contract(abi=compiled["abi"], bytecode=compiled["bytecode"])
            .constructor()
            .transact({"from": owner})
        )
        helper = w3.eth.contract(
            address=w3.eth.wait_for_transaction_receipt(tx_hash).contractAddress,
            abi=compiled["abi"],
        )

        tx_hash = helper.functions.take_twice(
            swap_contract.address, order_id, 100
        ).transact({"from": owner})
        receipt = w3.eth.wait_for_transaction_receipt(tx_hash)

        events = swap_contract.events.SwapFillCreated().process_receipt(receipt)
        fill_ids = [event.args.fill_id for event in events]
        assert len(fill_ids) == 2
        assert fill_ids[0] != fill_ids[1]
        for fill_id in fill_ids:
            fill = swap_contract.functions.get_fill(fill_id).call()
            assert fill[1] == order_id  # order_id
            assert fill[2] == helper.address  # taker
            assert fill[3] == 100  # offer_amount_filled
            assert fill[4] == 200  # want_amount_filled

        assert swap_contract.functions.get_order_fill_count(order_id).call() == 2
        order = swap_contract.functions.get_order(order_id).call()
        assert order[13] == 200  # filled_offer_amount
        assert order[14] == 400  # filled_want_amount

    def test_fill_worth_zero_want_tokens_reverts(self, swap_contract, owner, w3):
        """A partial fill whose proportional want amount rounds to 0 reverts."""
        # 1000 offer for 10 want: 1 want unit per 100 offer units
        order_id = self._create_order(swap_contract, owner, w3, b"dust_fill", 1000, 10)
        taker = w3.eth.accounts[1]

        with pytest.raises(TransactionFailed):
            swap_contract.functions.take_swap_order(order_id, 50).transact(
                {"from": taker}
            )

        order = swap_contract.functions.get_order(order_id).call()
        assert order[13] == 0  # nothing filled

    def test_fill_amount_rounds_up_for_the_maker(self, swap_contract, owner, w3):
        """A fractional want amount is rounded up, and the view reports it."""
        order_id = self._create_order(swap_contract, owner, w3, b"round_up", 1000, 10)
        taker = w3.eth.accounts[1]

        # 150 * 10 / 1000 = 1.5 want units, rounded up to 2
        assert (
            swap_contract.functions.calculate_expected_receive(order_id, 150).call()
            == 2
        )
        swap_contract.functions.take_swap_order(order_id, 150).transact({"from": taker})

        order = swap_contract.functions.get_order(order_id).call()
        assert order[13] == 150  # filled_offer_amount
        assert order[14] == 2  # filled_want_amount

    def test_fills_add_up_to_the_want_amount(self, swap_contract, owner, w3):
        """The running total is rounded up, and the fills add up to want_amount."""
        # 3 offer for 10 want: each unit is worth 3.33 want units
        order_id = self._create_order(swap_contract, owner, w3, b"add_up", 3, 10)
        taker = w3.eth.accounts[1]

        swap_contract.functions.take_swap_order(order_id, 1).transact({"from": taker})
        order = swap_contract.functions.get_order(order_id).call()
        assert order[14] == 4  # ceil(3.33)

        swap_contract.functions.take_swap_order(order_id, 1).transact({"from": taker})
        order = swap_contract.functions.get_order(order_id).call()
        assert order[14] == 7  # ceil(6.67): this fill owes 3

        assert (
            swap_contract.functions.calculate_expected_receive(order_id, 1).call() == 3
        )
        swap_contract.functions.take_swap_order(order_id, 1).transact({"from": taker})

        order = swap_contract.functions.get_order(order_id).call()
        assert order[13] == 3  # filled_offer_amount
        assert order[14] == 10  # filled_want_amount equals want_amount
        assert order[12] == 4  # MATCHED state

    def test_order_completes_when_rounding_would_use_up_want_amount(
        self, swap_contract, owner, w3
    ):
        """3 offer for 4 want: three fills of 1 complete the order at exactly 4.

        Rounding each fill up on its own would charge 2 + 2 and leave nothing
        to pay for the last unit, so the order could never complete.
        """
        order_id = self._create_order(swap_contract, owner, w3, b"three_for_four", 3, 4)
        taker = w3.eth.accounts[1]

        recorded = []
        for _ in range(3):
            tx_hash = swap_contract.functions.take_swap_order(order_id, 1).transact(
                {"from": taker}
            )
            receipt = w3.eth.wait_for_transaction_receipt(tx_hash)
            (event,) = swap_contract.events.SwapFillCreated().process_receipt(receipt)
            fill = swap_contract.functions.get_fill(event.args.fill_id).call()
            recorded.append(fill[4])  # want_amount_filled

        assert recorded == [2, 1, 1]  # ceil(1.33), ceil(2.67) - 2, 4 - 3
        order = swap_contract.functions.get_order(order_id).call()
        assert order[13] == 3  # filled_offer_amount
        assert order[14] == 4  # filled_want_amount equals want_amount
        assert order[12] == 4  # MATCHED state
