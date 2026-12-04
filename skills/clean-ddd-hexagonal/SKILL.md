---
name: clean-ddd-hexagonal
description: Use when designing or reviewing backend domain models, aggregate consistency, bounded contexts, use-case isolation, or dependency boundaries with DDD, Clean Architecture, or Hexagonal Architecture; not for routine CRUD.
---

# Clean Architecture, DDD, and Hexagonal Architecture

Choose patterns to solve a concrete domain or dependency problem, not to impose a new folder structure. For OrkWorks, follow the [root agent guide](../../AGENTS.md), [architecture guide](../../docs/agents/architecture.md), scoped component guides, and authoritative specs. Preserve existing component boundaries, preparation sizing, and approval requirements. A skill does not authorize an architecture migration.

## Which problem are we solving?

| Decision | Pattern |
| --- | --- |
| Business vocabulary, behavior, and consistency | DDD: bounded contexts, entities, value objects, aggregates |
| Direction of source dependencies | Clean/Onion Architecture |
| Isolate the core from external interfaces and infrastructure | Hexagonal ports and adapters |
| Distinct read and write models | CQRS |
| Reconstruct state from a complete event history | Event Sourcing |

Start from the requested behavior and current model. Simple CRUD can remain simple. Team size, entity count, and file length are not architectural criteria. Identify missing business invariants instead of inventing them; continue independent work without requiring a modeling workshop for a local fix.

## Boundaries and tradeoffs

- Keep domain rules independent of HTTP, database, and messaging implementations. Application use cases coordinate behavior and I/O through ports; adapters implement external interactions. Wire dependencies at a composition root. Neither a new interface nor a new layer is necessary when an existing seam suffices.
- Entities have persistent identity; value objects compare by value. Put business behavior where its invariants are enforced. Choose aggregate boundaries around transactional invariants and contention, not arbitrary size limits. Reference aggregates through their roots; if using DDD repositories, prefer aggregate-level rather than table-level operations.
- Prefer transactions within one aggregate. If a requirement calls for cross-aggregate atomicity, explicitly justify the transaction or reconsider the aggregate boundary; do not silently substitute eventual consistency. Use events when asynchronous consistency is acceptable, and an outbox when committed state and external event delivery must be reliable together.
- Place ports in the domain or application according to the existing convention, with dependencies pointing inward. Check for infrastructure leaks, domain logic bypassed by adapters, and unnecessary abstractions. Do not introduce CQRS, Event Sourcing, repository interfaces, or separate presentation layers without a specific need.

Deliver the requested model, patch, or review, identifying the affected boundaries and tradeoffs. Validate changed invariants without external infrastructure where practical, and test adapter contracts and transaction/failure behavior where relevant. Follow the repository's verification and review workflow.

## References

Adapted from [upstream clean-ddd-hexagonal](https://github.com/ccheney/robust-skills/blob/f71635ff7ad69b3f4a4851c5361b601bcf666b19/skills/clean-ddd-hexagonal/SKILL.md). Load only the reference needed for the decision. These pinned upstream examples are guidance, not changes to the local architecture.

| Decision | Reference |
| --- | --- |
| Dependencies, layer placement, composition | [LAYERS.md](https://github.com/ccheney/robust-skills/blob/f71635ff7ad69b3f4a4851c5361b601bcf666b19/skills/clean-ddd-hexagonal/references/LAYERS.md) |
| Context boundaries and language | [DDD-STRATEGIC.md](https://github.com/ccheney/robust-skills/blob/f71635ff7ad69b3f4a4851c5361b601bcf666b19/skills/clean-ddd-hexagonal/references/DDD-STRATEGIC.md) |
| Entities, values, aggregates, repositories | [DDD-TACTICAL.md](https://github.com/ccheney/robust-skills/blob/f71635ff7ad69b3f4a4851c5361b601bcf666b19/skills/clean-ddd-hexagonal/references/DDD-TACTICAL.md) |
| Ports and adapters | [HEXAGONAL.md](https://github.com/ccheney/robust-skills/blob/f71635ff7ad69b3f4a4851c5361b601bcf666b19/skills/clean-ddd-hexagonal/references/HEXAGONAL.md) |
| CQRS, events, outbox, sagas | [CQRS-EVENTS.md](https://github.com/ccheney/robust-skills/blob/f71635ff7ad69b3f4a4851c5361b601bcf666b19/skills/clean-ddd-hexagonal/references/CQRS-EVENTS.md) |
| Domain, integration, architecture tests | [TESTING.md](https://github.com/ccheney/robust-skills/blob/f71635ff7ad69b3f4a4851c5361b601bcf666b19/skills/clean-ddd-hexagonal/references/TESTING.md) |
| Pattern lookup | [CHEATSHEET.md](https://github.com/ccheney/robust-skills/blob/f71635ff7ad69b3f4a4851c5361b601bcf666b19/skills/clean-ddd-hexagonal/references/CHEATSHEET.md) |

Foundations: [DDD](https://www.domainlanguage.com/ddd/blue-book/), [Hexagonal Architecture](https://alistair.cockburn.us/hexagonal-architecture/), [Clean Architecture](https://blog.cleancoder.com/uncle-bob/2012/08/13/the-clean-architecture.html).
