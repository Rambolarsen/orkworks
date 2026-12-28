"""Single-threaded consent decisions for invented repositories only."""

from dataclasses import dataclass
from typing import Callable, Optional


@dataclass(frozen=True)
class Disclosure:
    study: str = "instruction-scoping-v1"
    notice: str = "v1"
    recipient: str = "local demo"
    fields: tuple[str, ...] = ("eligible", "known", "passed_first")
    retention: str = "in memory until exit or revocation"


@dataclass(frozen=True)
class Review:
    repos: tuple[str, ...]
    disclosure: Disclosure
    bindings: tuple[str, ...]


@dataclass(frozen=True)
class Grant:
    repo: str
    start: int
    generation: int
    review: Review


class Consent:
    """The caller serializes actions and supplies a synchronous purge callback."""

    def __init__(self, on_purge: Callable[[str], None]):
        self._purge = on_purge
        self._bindings: dict[str, str] = {}
        self._grants: dict[str, Grant] = {}
        self._disclosure = Disclosure()
        self._reviews: list[Review] = []
        self._generation = 0
        self._prompt = True
        self._now = 0

    @property
    def should_prompt(self) -> bool:
        return self._prompt

    def dismiss(self):
        self._prompt = False
        self._reviews.clear()

    def decline(self):
        self.withdraw()

    def grant(self, repo: str) -> Optional[Grant]:
        return self._grants.get(repo)

    def declare(self, repo: str, *, personal: bool, binding: Optional[str],
                use: str = "personal"):
        """Personal affirms sole contribution. Binding represents verified identity."""
        if personal is not True or use != "personal" or not binding:
            self._bindings.pop(repo, None)
            self.exclude(repo)
        elif self._bindings.get(repo) != binding:
            self._bindings[repo] = binding
            self.exclude(repo)

    def review(self, repos: tuple[str, ...]) -> Review:
        if self._disclosure.study != Disclosure.study:
            raise ValueError("Unsupported study")
        if not isinstance(repos, tuple) or not repos or len(set(repos)) != len(repos):
            raise ValueError("Select distinct repositories")
        if any(repo not in self._bindings or repo in self._grants for repo in repos):
            raise ValueError("Select eligible additions only")
        bindings = tuple(self._bindings[repo] for repo in repos)
        view = Review(repos, self._disclosure, bindings)
        self._reviews.append(view)
        return view

    @property
    def now(self):
        return self._now

    def advance(self, now):
        if type(now) is not int or now < self._now:
            self.withdraw()
            return False
        self._now = now
        return True

    def confirm(self, review: Review, now: int):
        if not self.advance(now):
            raise ValueError("Expected monotonic elapsed hours")
        # Every disclosure, eligibility or grant change clears outstanding views.
        if not any(review is original for original in self._reviews):
            raise ValueError("Review the current selection and disclosure again")
        self._generation += 1
        for repo in review.repos:
            self._grants[repo] = Grant(repo, now, self._generation, review)
        self.dismiss()

    def exclude(self, repo: str):
        self._reviews.clear()
        if self._grants.pop(repo, None) is not None:
            self._purge(repo)

    def withdraw(self):
        self.dismiss()
        revoked = self._grants
        self._grants = {}
        for repo in revoked:
            self._purge(repo)

    def revise(self, disclosure: Disclosure):
        if self._disclosure != disclosure:
            self._disclosure = disclosure
            self._reviews.clear()
            if self._grants:
                self.withdraw()
