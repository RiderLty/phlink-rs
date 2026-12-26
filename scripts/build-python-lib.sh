#!/usr/bin/env bash
# 构建 C ABI 动态库并放到 python/phlink_rs/（供本机 Python 绑定直接 dlopen）。
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
if ! command -v cargo >/dev/null 2>&1; then
  for c in "$HOME"/.rustup/toolchains/*/bin/cargo; do
    if [ -x "$c" ]; then
      export PATH="$(dirname "$c"):$PATH"
      break
    fi
  done
fi
cargo build --release -p phlink-c
case "$(uname -s)" in
  Darwin) cp target/release/libphlink_c.dylib python/phlink_rs/ ;;
  Linux)  cp target/release/libphlink_c.so python/phlink_rs/ ;;
  MINGW*|MSYS*|CYGWIN*) cp target/release/phlink_c.dll python/phlink_rs/ ;;
  *) echo "unsupported platform" >&2; exit 1 ;;
esac
echo "copied libphlink_c into python/phlink_rs/"
