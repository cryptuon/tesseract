"""
Unit tests for transaction lifecycle in TesseractBuffer.vy

Tests state transitions: EMPTY -> BUFFERED -> READY -> EXECUTED
Also tests EXPIRED and FAILED states.
"""

import pytest
from eth_tester.exceptions import TransactionFailed

from tests.conftest import MIN_RESOLUTION_DELAY


@pytest.mark.unit
class TestTransactionBuffering:
    """Test transaction buffering functionality"""

    def test_buffer_transaction_creates_buffered_state(
        self,
        contract_with_operator,
        w3,
        operator,
        tx_id,
        origin_rollup,
        target_rollup,
        payload,
    ):
        """Buffered transaction should have BUFFERED state"""
        future_ts = w3.eth.get_block("latest").timestamp + 1000
        contract_with_operator.functions.buffer_transaction(
            tx_id, origin_rollup, target_rollup, payload, b"\x00" * 32, future_ts
        ).transact({"from": operator})

        state = contract_with_operator.functions.get_transaction_state(tx_id).call()
        assert state == 2  # BUFFERED

    def test_buffer_transaction_increments_count(
        self,
        contract_with_operator,
        w3,
        operator,
        tx_ids,
        origin_rollup,
        target_rollup,
        payload,
    ):
        """Transaction count should increment with each buffered transaction"""
        initial_count = contract_with_operator.functions.transaction_count().call()

        for i, tx_id in enumerate(tx_ids[:3]):
            future_ts = w3.eth.get_block("latest").timestamp + 1000 + i
            contract_with_operator.functions.buffer_transaction(
                tx_id, origin_rollup, target_rollup, payload, b"\x00" * 32, future_ts
            ).transact({"from": operator})

        final_count = contract_with_operator.functions.transaction_count().call()
        assert final_count == initial_count + 3

    def test_buffer_transaction_emits_event(
        self,
        contract_with_operator,
        w3,
        operator,
        tx_id,
        origin_rollup,
        target_rollup,
        payload,
    ):
        """TransactionBuffered event should be emitted"""
        future_ts = w3.eth.get_block("latest").timestamp + 1000
        tx_hash = contract_with_operator.functions.buffer_transaction(
            tx_id, origin_rollup, target_rollup, payload, b"\x00" * 32, future_ts
        ).transact({"from": operator})

        receipt = w3.eth.wait_for_transaction_receipt(tx_hash)
        events = contract_with_operator.events.TransactionBuffered().process_receipt(
            receipt
        )

        assert len(events) == 1
        assert events[0]["args"]["tx_id"] == tx_id
        assert events[0]["args"]["origin_rollup"] == origin_rollup
        assert events[0]["args"]["target_rollup"] == target_rollup

    def test_get_transaction_returns_correct_data(
        self,
        contract_with_operator,
        w3,
        operator,
        tx_id,
        origin_rollup,
        target_rollup,
        payload,
    ):
        """get_transaction should return correct transaction data"""
        future_ts = w3.eth.get_block("latest").timestamp + 1000
        dependency_id = b"\x00" * 32

        contract_with_operator.functions.buffer_transaction(
            tx_id, origin_rollup, target_rollup, payload, dependency_id, future_ts
        ).transact({"from": operator})

        tx_data = contract_with_operator.functions.get_transaction(tx_id).call()

        assert tx_data[0] == origin_rollup  # origin_rollup
        assert tx_data[1] == target_rollup  # target_rollup
        assert tx_data[2] == payload  # payload
        assert tx_data[3] == dependency_id  # dependency_tx_id
        assert tx_data[4] == future_ts  # timestamp
        assert tx_data[5] == 2  # state (BUFFERED)


@pytest.mark.unit
class TestDependencyResolution:
    """Test dependency resolution functionality"""

    def test_resolve_no_dependency_makes_ready(
        self,
        contract_with_operator,
        w3,
        operator,
        tx_id,
        origin_rollup,
        target_rollup,
        payload,
    ):
        """Transaction with no dependency should become READY after resolve"""
        # Buffer with timestamp in the past (immediately resolvable)
        current_ts = w3.eth.get_block("latest").timestamp + 1
        contract_with_operator.functions.buffer_transaction(
            tx_id, origin_rollup, target_rollup, payload, b"\x00" * 32, current_ts
        ).transact({"from": operator})

        # Resolve
        contract_with_operator.w3.testing.mine(MIN_RESOLUTION_DELAY)
        contract_with_operator.functions.resolve_dependency(tx_id).transact(
            {"from": operator}
        )

        state = contract_with_operator.functions.get_transaction_state(tx_id).call()
        assert state == 4  # READY

    def test_resolve_emits_ready_event(
        self,
        contract_with_operator,
        w3,
        operator,
        tx_id,
        origin_rollup,
        target_rollup,
        payload,
    ):
        """TransactionReady event should be emitted on resolution"""
        current_ts = w3.eth.get_block("latest").timestamp + 1
        contract_with_operator.functions.buffer_transaction(
            tx_id, origin_rollup, target_rollup, payload, b"\x00" * 32, current_ts
        ).transact({"from": operator})

        w3.testing.mine(MIN_RESOLUTION_DELAY)
        tx_hash = contract_with_operator.functions.resolve_dependency(tx_id).transact(
            {"from": operator}
        )
        receipt = w3.eth.wait_for_transaction_receipt(tx_hash)

        events = contract_with_operator.events.TransactionReady().process_receipt(
            receipt
        )
        assert len(events) == 1
        assert events[0]["args"]["tx_id"] == tx_id

    def test_is_transaction_ready_returns_true_for_ready(
        self,
        contract_with_operator,
        w3,
        operator,
        tx_id,
        origin_rollup,
        target_rollup,
        payload,
    ):
        """is_transaction_ready should return True for READY transactions"""
        current_ts = w3.eth.get_block("latest").timestamp + 1
        contract_with_operator.functions.buffer_transaction(
            tx_id, origin_rollup, target_rollup, payload, b"\x00" * 32, current_ts
        ).transact({"from": operator})

        contract_with_operator.w3.testing.mine(MIN_RESOLUTION_DELAY)
        contract_with_operator.functions.resolve_dependency(tx_id).transact(
            {"from": operator}
        )

        is_ready = contract_with_operator.functions.is_transaction_ready(tx_id).call()
        assert is_ready is True

    def test_is_transaction_ready_returns_false_for_buffered(
        self,
        contract_with_operator,
        w3,
        operator,
        tx_id,
        origin_rollup,
        target_rollup,
        payload,
    ):
        """is_transaction_ready should return False for BUFFERED transactions"""
        future_ts = w3.eth.get_block("latest").timestamp + 1000
        contract_with_operator.functions.buffer_transaction(
            tx_id, origin_rollup, target_rollup, payload, b"\x00" * 32, future_ts
        ).transact({"from": operator})

        is_ready = contract_with_operator.functions.is_transaction_ready(tx_id).call()
        assert is_ready is False


@pytest.mark.unit
class TestTransactionExecution:
    """Test transaction execution marking"""

    def test_mark_executed_changes_state(
        self,
        contract_with_operator,
        w3,
        operator,
        tx_id,
        origin_rollup,
        target_rollup,
        payload,
    ):
        """mark_transaction_executed should change state to EXECUTED"""
        current_ts = w3.eth.get_block("latest").timestamp + 1
        contract_with_operator.functions.buffer_transaction(
            tx_id, origin_rollup, target_rollup, payload, b"\x00" * 32, current_ts
        ).transact({"from": operator})

        contract_with_operator.w3.testing.mine(MIN_RESOLUTION_DELAY)
        contract_with_operator.functions.resolve_dependency(tx_id).transact(
            {"from": operator}
        )
        contract_with_operator.functions.mark_transaction_executed(tx_id).transact(
            {"from": operator}
        )

        state = contract_with_operator.functions.get_transaction_state(tx_id).call()
        assert state == 8  # EXECUTED

    def test_cannot_mark_executed_if_not_ready(
        self,
        contract_with_operator,
        w3,
        operator,
        tx_id,
        origin_rollup,
        target_rollup,
        payload,
    ):
        """Cannot mark as executed if not in READY state"""
        future_ts = w3.eth.get_block("latest").timestamp + 1000
        contract_with_operator.functions.buffer_transaction(
            tx_id, origin_rollup, target_rollup, payload, b"\x00" * 32, future_ts
        ).transact({"from": operator})

        with pytest.raises(TransactionFailed):
            contract_with_operator.functions.mark_transaction_executed(tx_id).transact(
                {"from": operator}
            )


@pytest.mark.unit
@pytest.mark.xfail(
    reason="TesseractBuffer has no mark_transaction_failed yet: "
    "https://github.com/cryptuon/tesseract/issues/5",
    strict=True,
)
class TestTransactionFailure:
    """Test transaction failure handling"""

    def test_mark_failed_changes_state(
        self,
        contract_with_operator,
        w3,
        operator,
        tx_id,
        origin_rollup,
        target_rollup,
        payload,
    ):
        """mark_transaction_failed should change state to FAILED"""
        future_ts = w3.eth.get_block("latest").timestamp + 1000
        contract_with_operator.functions.buffer_transaction(
            tx_id, origin_rollup, target_rollup, payload, b"\x00" * 32, future_ts
        ).transact({"from": operator})

        contract_with_operator.functions.mark_transaction_failed(
            tx_id, "Test failure"
        ).transact({"from": operator})

        state = contract_with_operator.functions.get_transaction_state(tx_id).call()
        assert state == 16  # FAILED

    def test_mark_failed_emits_event(
        self,
        contract_with_operator,
        w3,
        operator,
        tx_id,
        origin_rollup,
        target_rollup,
        payload,
    ):
        """TransactionFailed event should be emitted"""
        future_ts = w3.eth.get_block("latest").timestamp + 1000
        contract_with_operator.functions.buffer_transaction(
            tx_id, origin_rollup, target_rollup, payload, b"\x00" * 32, future_ts
        ).transact({"from": operator})

        reason = "Test failure reason"
        tx_hash = contract_with_operator.functions.mark_transaction_failed(
            tx_id, reason
        ).transact({"from": operator})
        receipt = w3.eth.wait_for_transaction_receipt(tx_hash)

        events = contract_with_operator.events.TransactionFailed().process_receipt(
            receipt
        )
        assert len(events) == 1
        assert events[0]["args"]["tx_id"] == tx_id
        assert events[0]["args"]["reason"] == reason
