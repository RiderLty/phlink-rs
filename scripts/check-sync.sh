#!/usr/bin/env bash
# 校验本仓库同步的契约与共享向量和 pico-hid-mapper 主仓库一致。
# 主仓库不在（例如独立 CI 环境）时跳过；本地可用 PICO_HID_MAPPER 指定路径。
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
MAPPER="${PICO_HID_MAPPER:-$ROOT/../pico-hid-mapper}"
if [ ! -d "$MAPPER" ]; then
  echo "skip: pico-hid-mapper not found at $MAPPER"
  exit 0
fi
fail=0
for pair in \
  "protocol/phlink.spec.json:$MAPPER/protocol/phlink.spec.json" \
  "protocol/phlink.spec.schema.json:$MAPPER/protocol/phlink.spec.schema.json" \
  "tests/fixtures/phlink_vectors.json:$MAPPER/tests/phlink_vectors.json"
do
  src="${pair%%:*}"
  dst="${pair#*:}"
  if ! cmp -s "$ROOT/$src" "$dst"; then
    echo "out of sync: $src != $dst" >&2
    fail=1
  fi
done
if [ "$fail" -ne 0 ]; then
  echo "请从 pico-hid-mapper 重新同步 protocol/ 与 tests/fixtures/ 后提交" >&2
  exit 1
fi
echo "fixtures in sync with $MAPPER"
