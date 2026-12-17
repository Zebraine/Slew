# Architecture decision records

Record major architectural changes here. Number each record in sequence and use a descriptive lowercase kebab-case filename. Link the record from this index. When a decision changes, add a new record and link it from the superseded one so the original rationale remains available.

| ADR | Status | Decision |
| --- | --- | --- |
| [0001](0001-gpui-backend-migration.md) | Accepted | Migrate the desktop from egui/eframe to standalone GPUI in phases |
| [0002](0002-editor-core-extraction.md) | Accepted | Extract a GUI-free editor behind the existing egui tests first |
| [0003](0003-gpui-rendering-and-platform-architecture.md) | Accepted | Lock GPUI 0.3 rendering, CPU export, Rust 1.100 toolchain and platform crates |

Acceptance records a design choice. The [project README](../../README.md) describes the desktop users can run today.

## Template

```markdown
# NNNN — Decision title

## Status

Proposed, Accepted, Rejected, or Superseded by a linked record.

## Context

What problem, constraints and evidence motivate this change?

## Decision

What will change? Which contracts must remain stable?

## Consequences

What benefits, costs and risks follow? How can the change be rolled back?

## Verification

Which tests and observations establish success?
```
