"""Offline rehearsal only. No native backend or release authorization."""
from dataclasses import dataclass
import secrets


MISSING = object()


@dataclass(frozen=True)
class Query:
    account: str
    service: str = "org.orkworks.scanner.fixture"
    group: str = "TEST.orkworks.disposable.sidecar"
    data_protection: bool = True
    allow_ui: bool = False
    synchronizable: bool = False

    def __post_init__(self):
        # Python's equality would otherwise accept 0 and 1 as boolean flags.
        flags = (self.data_protection, self.allow_ui, self.synchronizable)
        if not all(isinstance(flag, bool) for flag in flags):
            raise RuntimeError("invalid query flags")


@dataclass(frozen=True)
class Observation:
    query: Query
    status: str
    returned_bytes: int


def exercise(sidecar, scan, upgrade):
    """Model one synthetic item across two builds. Only the sidecar gets its value."""
    query = Query(secrets.token_hex(16))
    value = secrets.token_bytes(32)

    def control():
        if sidecar.read(query) != value:
            raise RuntimeError("sidecar control failed")

    def challenge():
        control()
        observed = scan(query)
        control()
        if (not isinstance(observed, Observation) or observed.query != query
                or observed.status != "access-denied"
                or type(observed.returned_bytes) is not int or observed.returned_bytes != 0):
            raise RuntimeError("scanner denial not established")

    def cleanup():
        control()
        sidecar.delete(query)
        if sidecar.read(query) is not MISSING:
            raise RuntimeError("cleanup not confirmed")

    try:
        sidecar.create(query, value)
    except FileExistsError:
        raise
    except (OSError, RuntimeError):
        # A create can time out after committing. Only remove an exact match.
        if sidecar.read(query) == value:
            cleanup()
        raise
    try:
        challenge()
        upgrade()
        challenge()
    finally:
        cleanup()
    return "simulation-only"
