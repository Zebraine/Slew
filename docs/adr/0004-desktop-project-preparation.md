# 0004 — Prepare project loads on a cancellable desktop worker

## Status

Accepted, implemented.

## Context

Decoding a circuit and compiling its external modules on the GPUI thread delays startup and prevents users from cancelling an open. Replacing the document before resolution finishes would also expose an incomplete registry to the simulator.

## Decision

After unsaved navigation is approved, the desktop submits an owned request to one parked file worker. It keeps only the latest waiting request and one result. Completion wakes the foreground through the existing bounded notification channel. The foreground processes pending navigation before accepting a result and checks both the request generation and the document revision.

Startup inspects recovery before opening the CLI or recent path. Recovery acquires a lease on the worker, verifies the observed pair and transfers the lease with the prepared document. Cancellation drops the staged lease. Existing recovery ownership and the running simulator remain with the current document until commit. GPUI installs the new file binding, project and registry in one update, sending ordered reset and configuration commands. Library imports stay additive and undoable.

Up to four threads, including the file worker, resolve distinct dependency rows in place. Each row visits candidate paths in priority order. Repeated paths share one probe within that pass. Every row still checks its saved identity, version and definitions. The existing bounded compiler pool and module cache remain shared.

## Consequences

The current and staged documents can coexist in memory. Cancellation between stages suppresses stale work, including errors. A synchronous compiler call already in progress may delay the next job or shutdown. Closing joins the worker. The headless Agent and file format contracts remain unchanged.

## Verification

Desktop tests cover supersession, cancellation, recovery lock handoff, the dirty-document guard, window close, plugin resolution and snapshot deadlines. Check cold, warm and same-process opens in a release window, including the first frame drawn with an accepted snapshot. Verify that idle windows need no preparation timer.
