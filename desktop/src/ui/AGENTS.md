# GPUI views

- GPUI owns live entities, windows, focus and user interaction. Keep OS
  integration in [desktop.rs](../desktop.rs). Dispatch asynchronous I/O to
  Tokio and return through the owning entity's context. Use a generation or
  cancellation guard if a result can outlive its target.
- Config and core state are authoritative. `Snapshot` reconciles live events
  and reads. Keep editable drafts separate. `Store` is for UI preferences.
  Apply each mutation and its notification once and preserve reported
  failures.
- Create input state and subscriptions once per owner. Release tasks when
  their page becomes inactive or when a resource is replaced. Avoid work
  during render that belongs to data loading, filtering or persistence.
- Virtualize long lists, avoid cloning network snapshots for each row and
  keep updates local. Use the [measurement guide](../../../scripts/perf/GUIDE.md)
  for latency and memory comparisons.
- Use the active theme, localized labels and existing navigation model.
  Check keyboard use, high DPI, 520 × 520 layouts, the usual dashboard
  size, each palette and the offline state. Preserve the user's own tray
  artwork when changing the defaults.
