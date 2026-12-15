"""Synthetic single-workspace model for #2173. No storage or product imports.

Each transition returns a new immutable state. Identity of that state stands
for a fresh publication lease. Checkpoint equality models authenticated
lineage evidence, not a real signature, key store or monotonic counter.
"""
from dataclasses import dataclass, replace
from typing import Optional, Union


class Hold(Exception):
    """An operation cannot safely proceed. Leave the previous state intact."""


def require(condition):
    if not condition:
        raise Hold()


@dataclass(frozen=True)
class Scope:
    account: str
    profile: str
    lineage: str  # independent of the workspace path


@dataclass(frozen=True)
class Session:
    scope: Scope
    id: str
    generation: str


@dataclass(frozen=True)
class Checkpoint:
    scope: Scope
    sequence: int = 0
    erased: frozenset[Session] = frozenset()
    pending: Optional[Session] = None
    decisions: tuple[object, ...] = ()  # opaque operation identities in order


@dataclass(frozen=True)
class Item:
    owner: str
    refs: tuple[Session, ...]


OWNERS = frozenset(("metadata", "organization", "events", "replay", "image",
                    "observation", "recommendation", "staging", "cache", "late-output"))


@dataclass(frozen=True)
class Manifest:
    checkpoint: Checkpoint
    items: tuple[Item, ...]
    complete: bool = True
    verified: bool = True
    version: int = 1

    def validate(self, current):
        require(self.complete and self.verified and self.version == 1)
        require(self.checkpoint == current and current.pending is None)
        sessions = {}
        for item in self.items:
            if item.owner == "metadata":
                require(len(item.refs) == 1)
                session = item.refs[0]
                require(session.id and session.generation and session.scope == current.scope)
                require(session not in current.erased and session.id not in sessions)
                sessions[session.id] = session
        for item in self.items:
            require(item.owner in OWNERS and item.refs)
            require(all(sessions.get(ref.id) == ref for ref in item.refs))
        return frozenset(sessions.values())


@dataclass(frozen=True)
class Forget:
    target: Session
    before: Manifest
    operation: object
    removed: int = 0

    def pending(self):
        old = self.before.checkpoint
        return replace(old, sequence=old.sequence + 1, pending=self.target,
                       decisions=old.decisions + (self.operation,))

    def complete(self):
        old = self.before.checkpoint
        return replace(old, sequence=old.sequence + 2, erased=old.erased | {self.target},
                       decisions=old.decisions + (self.operation,))


@dataclass(frozen=True)
class Restore:
    before: Manifest
    candidate: Manifest
    installed: bool = False


@dataclass(frozen=True)
class Workspace:
    anchor: Optional[Checkpoint]
    ledger: Optional[Checkpoint]
    live: Manifest
    job: Optional[Union[Forget, Restore]] = None
    # Independent witness held by the maintenance owner. Exact immutable
    # values stand in for a sealed commitment to selection AND progress.
    fence: Optional[Union[Forget, Restore]] = None
    active: frozenset[Session] = frozenset()
    finalizing: frozenset[Session] = frozenset()
    protected: frozenset[Session] = frozenset()
    key_available: bool = True
    capacity: bool = True

    def _record(self, job, **changes):
        return replace(self, job=job, fence=job, **changes)

    def _authority(self):
        require(self.job == self.fence)
        require(self.key_available and self.capacity and self.anchor and self.ledger)

    def open(self):
        self._authority()
        require(self.job is None and self.anchor == self.ledger)
        self.live.validate(self.anchor)
        return self.live.items

    def backup(self):
        self.open()
        require(not self.active and not self.finalizing)
        return self.live

    def publish(self, captured, item):
        # Direct reads, evaluated proposals and delayed writes share this gate.
        require(self is captured and item.owner != "metadata")
        items = self.open()
        if item not in items:
            replace(self.live, items=items + (item,)).validate(self.anchor)
        return item

    def forget(self, target, *, authorized=True):
        require(authorized)
        self.open()
        require(target in self.live.validate(self.anchor))
        require(target not in self.active | self.finalizing | self.protected)
        # A mixed derivative needs an independent owner to rebuild it.
        require(all(set(i.refs) == {target} for i in self.live.items if target in i.refs))
        return self._record(Forget(target, self.live, object()))

    def restore(self, candidate):
        self.backup()
        require(not self.protected)
        candidate.validate(self.anchor)
        return self._record(Restore(self.live, candidate))

    def restart(self):
        # Invalidates all captured leases. Abandon only a provably uncommitted
        # preparation. All other fenced states still require explicit steps.
        if (isinstance(self.job, Forget) and self.job == self.fence
                and self.key_available and self.capacity):
            old = self.job.before.checkpoint
            if self.anchor == self.ledger == old and self.live == self.job.before:
                return self._record(None)
        return replace(self)

    def step(self):
        """Advance one durable boundary or refuse without changing evidence."""
        self._authority()
        job = self.job
        if isinstance(job, Restore):
            require(not self.active and not self.finalizing and not self.protected)
            require(self.ledger == self.anchor)
            job.before.validate(self.anchor)
            job.candidate.validate(self.anchor)
            if job.installed:
                require(self.live == job.candidate)
                return self._record(None)
            require(self.live == job.before)
            return self._record(replace(job, installed=True), live=job.candidate)

        require(isinstance(job, Forget))
        require(job.target not in self.active | self.finalizing | self.protected)
        old = job.before.checkpoint
        pending = job.pending()
        complete = job.complete()
        if self.ledger == old:
            require(self.live == job.before and job.removed == 0)
            if self.anchor == old:
                return replace(self, anchor=pending)
            require(self.anchor == pending)
            return replace(self, ledger=pending)

        require(self.ledger == pending and self.anchor in (pending, complete))
        # The sealed preimage plus progress determines the only legal remainder.
        # Simulate one exact owner acknowledgment per step, not filesystem I/O.
        targets = [n for n, item in enumerate(job.before.items) if job.target in item.refs]
        require(0 <= job.removed <= len(targets))
        removed = set(targets[:job.removed])
        remaining = tuple(i for n, i in enumerate(job.before.items) if n not in removed)
        require(self.live == replace(job.before, items=remaining))
        if job.removed < len(targets):
            require(self.anchor == pending)
            index = targets[job.removed] - job.removed
            live = replace(self.live, items=remaining[:index] + remaining[index + 1:])
            return self._record(replace(job, removed=job.removed + 1), live=live)

        clean = replace(self.live, checkpoint=complete)
        clean.validate(complete)
        if self.anchor == pending:
            return replace(self, anchor=complete)
        return self._record(None, live=clean, ledger=complete)
