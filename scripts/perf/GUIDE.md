# Native performance measurements

Use an isolated ui-test build for repeatable local measurements. Test homes contain only synthetic fixtures and loopback servers. Never point the harness at the daily client, profile, service, TUN, DNS, proxy settings or a real subscription.

## Build

    cargo build --release --locked -p clash-phoenix --features ui-test

The binary must contain the preview marker and must never be packaged as a release. cargo xtask package rejects a UI test build. Record the exact build, commit, OS, GPU, window size and focus state alongside new results.

## Comparisons

Use the same fixture and warm-up for every build. Compare a usable Home frame, visible rows in a large Rules table, private memory for the process tree and input latency. Report medians and sample counts. Release builds are required. Separate process creation from the first painted product state. A blank or stalled capture is a failed run.

The original WebView adapter is retained only outside the product source for historical comparison. Its results must use a private loopback core and an isolated WebView data directory. Do not report a renderer comparison without listing the renderer, build mode and driver.

## Frame pacing

The main window sets `inactive_frame_interval: None` so hover and chart inspection work without activating the window while GPUI still draws on demand and applies power and thermal limits. Build with `--features frame-metrics` (which enables `ui-test` and `gpui/profiler`) to record GPUI frame timings in preview mode without requesting extra frames. On exit, the profiler stops and writes `frames.csv` (`present_us,draw_us,submit_us,invalidations`) inside the test app home directory so disk I/O does not add latency to the render loop. Record draw and submission time separately from present intervals.

## Cleanup and safety

Use unique fixture names. Stop child cores and the preview process in finally blocks. Check process IDs before capture or termination. Do not include URLs, tokens, node names or credentials in checked-in logs, screenshots or JSON.
