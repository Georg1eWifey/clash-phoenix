# Native performance measurements

Use an isolated ui-test build for repeatable local measurements. Test homes contain only synthetic fixtures and loopback servers. Never point the harness at the daily client, profile, service, TUN, DNS, proxy settings or a real subscription.

## Build

    cargo build --release --locked -p clash-phoenix --features ui-test

The binary must contain the preview marker and must never be packaged as a release. cargo xtask package rejects a UI test build. Record the exact build, commit, OS, GPU, window size and focus state alongside new results.

## Comparisons

Use the same fixture and warm-up for every build. Compare a usable Home frame, visible rows in a large Rules table, private memory for the process tree and input latency. Report medians and sample counts. Release builds are required. Separate process creation from the first painted product state. A blank or stalled capture is a failed run.

The original WebView adapter is retained only outside the product source for historical comparison. Its results must use a private loopback core and an isolated WebView data directory. Do not report a renderer comparison without listing the renderer, build mode and driver.

## Frame pacing

GPUI normally throttles inactive windows. A preview benchmark can opt into display-paced drawing with CVR_UI_TEST_DISPLAY_PACING=1. This diagnoses input lag and is not a production setting. Record draw and submission time separately from present intervals.

## Cleanup and safety

Use unique fixture names. Stop child cores and the preview process in finally blocks. Check process IDs before capture or termination. Do not include URLs, tokens, node names or credentials in checked-in logs, screenshots or JSON.
