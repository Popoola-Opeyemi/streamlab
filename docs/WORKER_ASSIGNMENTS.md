# Worker assignments

| Branch | Owner | Files |
| --- | --- | --- |
| feat/backend-api | Worker 1 | crates/streamlab-server/ |
| feat/streaming-engine | Worker 2 | crates/streamlab-streaming/ |
| feat/frontend | Worker 3 | frontend/ |
| feat/testing-deployment | Worker 4 | scripts/, tests/, README.md, Makefile and deployment files |

The orchestrator owns the workspace manifest, streamlab-core, shared contracts, progress tracking and integration report. Each worker reads the contracts before changing its own files. Propose contract changes to the orchestrator before implementing them. Use the assigned branch and a separate checkout. Commit incrementally, push and open a pull request. Report progress and blockers through the worker task so the shared progress file has a single writer.

Remote workers are limited to lightweight static checks. The Mac runs dependency builds, Rust compilation, browser automation, media jobs and integration tests.
