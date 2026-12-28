"""Reconcile one synthetic producer's sequence within a single grant."""

from dataclasses import dataclass
from typing import Optional, Protocol


class Fact(Protocol):
    @property
    def at(self) -> int:
        ...


@dataclass(frozen=True)
class Delivery:
    sequence: int
    fact: Fact
    received: int


@dataclass(frozen=True)
class Stream:
    expected: Optional[tuple[Fact, ...]]
    deliveries: tuple[Delivery, ...]

    def reconcile(self, freeze: int) -> Optional[tuple[Delivery, ...]]:
        """Return the earliest receipts in producer order, or None for lost coverage."""
        if self.expected is None:
            return None

        due = {i: fact for i, fact in enumerate(self.expected, 1) if fact.at < freeze}
        earliest = {}
        for delivery in self.deliveries:
            if type(delivery.received) is not int:
                return None
            if delivery.received >= freeze:
                continue
            sequence = delivery.sequence
            if type(sequence) is not int or sequence not in due:
                return None
            fact = due[sequence]
            if delivery.fact != fact or delivery.received < fact.at:
                return None
            if sequence not in earliest or delivery.received < earliest[sequence].received:
                earliest[sequence] = delivery

        if len(earliest) != len(due):
            return None
        return tuple(earliest[i] for i in due)
