# Repository scripts

Group scripts by domain. Preserve commands on moves; update workflows, sparse
checkouts and generated headers together.

## Validation

`cargo xtask check` owns local validation, Git hooks and the CI scope. Run
`cargo xtask check --help` for its commands. Workflows and hooks call it
instead of repeating Cargo flags or path rules.

- `xtask/src/checks/plan.rs` classifies paths and plans work deterministically,
  separate from execution. Hooks, local runs and CI share its result.
- `xtask/src/checks/hooks.rs` owns Git ref and stdin handling. Hooks inspect
  the index and never modify it. `pre-push` validates commits other than HEAD
  in a temporary worktree.
- `xtask/src/checks/guardrails.rs` holds source and locale rules the compiler
  cannot express.
- When adding a scope, cover a matching change, an unrelated change and a
  cross-scope move in the planner tests. Verify that subprocess failures block
  the operation. Never report a required check as passed when nothing ran.
