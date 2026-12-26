# Desktop Integration

- Apply [crate ownership](../crates/AGENTS.md#choose-the-owner-first) before
  editing callers. Fix incorrect inputs or misuse of a correct result here.
  Application use cases decide when to persist, apply or notify.
- The interface, tray and hotkeys call `feat` use cases or their `core` owner
  directly. Use cases validate input and return typed failures. GPUI owns the
  desktop event loop and window state. Dispatch tray and hotkey work on the
  appropriate native thread. Preserve typed notices, status values and the
  service IPC contract.
- `config` owns source configuration, drafts and persistence coordination.
  Storage adapters handle persistence and recovery. Preserve existing files,
  missing-field defaults and migration behavior when changing formats.
- Classify every Verge patch field in the effects layer, including no-op and
  platform-specific fields. Reconcile in dependency order. Before publishing
  async results, verify the target and inputs still match. Publish rollbackable
  state only after persistence and commit. On failure preserve applied runtime
  effects, independent commits, their notifications and the error.
- Acquire configuration-write, configuration-update, Core lifecycle and DNS
  ownership in that order as needed. Preserve independent transactions and
  release synchronous guards before suspension.
- Reuse backend retry policy, preserving attempts, delays and terminal errors.
  Monitor lifetime, condition waits and candidate fallback have separate contracts.
