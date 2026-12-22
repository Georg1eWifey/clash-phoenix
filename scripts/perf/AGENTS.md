# Native desktop measurement

The [guide](GUIDE.md) defines the isolated test entry and how to report results.

- Exercise the same views, data paths and window behavior as the desktop application.
  Keep UI fixtures behind the build feature. Production packages must reject test builds.
- Create a new temporary application home. Avoid the user's ordinary configuration,
  core, privileged service, TUN, DNS, proxy settings, OS startup entries and hotkeys.
  Bind only loopback listeners and a unique private controller endpoint. Stop only
  processes started by the test. Keep subscriptions, node secrets, URLs, hostnames
  and network logs out of checked-in measurements.
- Record the exact source revisions, hardware, build flags, core version, window size,
  focus state, workload and completion condition. Measure a usable frame separately
  from window creation. Treat missed frames, errors and timeouts as failures.
- Report focused benchmarks separately from process-tree numbers. Compare release
  builds under equivalent conditions. Use the same data and check outputs.
  Exclude warmup explicitly and report the statistic and sample count.
- Verify both production and test configurations with Cargo and Clippy. Check the
  production package gate and cleanup with local, disposable inputs.
