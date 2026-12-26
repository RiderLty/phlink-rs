# phlink-rs

PHLink v2 二进制协议的平台无关 Rust 核心（后续用于第三方 SDK、跨语言 FFI 与 conformance 测试）。

协议真源与说明在 `pico-hid-mapper` 仓库的 `protocol/phlink.spec.json`、`docs/PHLINK_PROTOCOL.md`；
本仓库的 `protocol/` 与 `tests/fixtures/phlink_vectors.json` 是从主仓库同步的副本，便于独立构建与公开。

## 当前范围

- `phlink-proto`：纯二进制协议层（`no_std` + `alloc`，无 I/O、无线程、无时钟）
  - 帧编解码（`PHLK` 帧、CRC16/CRC32、flags/长度校验）
  - 字节流解析器（含帧间超时丢 1 字节重扫）与数据报解析
  - 消息常量（类型/状态码/主题/features）
  - 各类消息 payload 的强类型编解码
  - IO 流 web 头/legacy 头与 op 常量
- 后续计划：`phlink-session`（HELLO/请求重试/IO 状态机）、`phlink-c`（C ABI）、绑定与工具

## 测试

```bash
cargo test
```

## 约定

- 帧格式、payload 布局、状态码、能力位均以 `protocol/phlink.spec.json` 为准。
- 库层 `#![forbid(unsafe_code)]`，错误输入不得 panic。
