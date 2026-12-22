#!/usr/bin/env bash
# Prepare a Linux runner to lint the macOS code without Xcode.
#
# Clippy never links, so build scripts only need tools that create the files they
# ask for. The result cannot be built or run; macOS runners own that coverage.
set -euo pipefail

target=x86_64_apple_darwin
root="${RUNNER_TEMP:?}/apple-stubs"
mkdir -p "$root/bin" "$root/sdk"

# This directory joins PATH, and rustc links host build scripts with `cc`, so the
# stand-ins must not use that name.
cat > "$root/bin/apple-cc" <<'STUB'
#!/usr/bin/env bash
out=''
while (($#)); do
  case "$1" in
    # The cc crate preprocesses a probe file to identify the compiler family.
    -E) printf '#define __clang__ 1\nclang\n'; exit ;;
    --version | -v) echo 'clang version 17.0.0'; exit ;;
    -o) out="${2:?}"; shift ;;
  esac
  shift
done
[[ -z "$out" ]] || : > "$out"
STUB

cat > "$root/bin/apple-ar" <<'STUB'
#!/usr/bin/env bash
for arg in "$@"; do
  [[ "$arg" != *.a ]] || printf '!<arch>\n' > "$arg"
done
STUB

cat > "$root/bin/xcrun" <<'STUB'
#!/usr/bin/env bash
echo "$SDKROOT"
STUB

# gpui_platform_apple includes a shader that its build script only writes on macOS.
cat > "$root/bin/rustc-wrapper" <<'STUB'
#!/usr/bin/env bash
if [[ "${CARGO_PKG_NAME:-}" == gpui_platform_apple && -n "${OUT_DIR:-}" ]]; then
  : > "$OUT_DIR/stitched_shaders.metal"
fi
exec "$@"
STUB

chmod +x "$root/bin/"*
echo "$root/bin" >> "${GITHUB_PATH:-/dev/stdout}"
{
  echo "CC_$target=$root/bin/apple-cc"
  echo "CXX_$target=$root/bin/apple-cc"
  echo "AR_$target=$root/bin/apple-ar"
  echo "RANLIB_$target=$root/bin/apple-ar"
  echo "SDKROOT=$root/sdk"
  echo "MACOSX_DEPLOYMENT_TARGET=11.0"
  echo "RUSTC_WRAPPER=$root/bin/rustc-wrapper"
} >> "${GITHUB_ENV:-/dev/stdout}"
