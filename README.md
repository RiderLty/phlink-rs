# phlink-rs

PHLink v2 二进制协议的平台无关 Rust 实现。协议真源与历史说明在
`pico-hid-mapper` 仓库的 `protocol/phlink.spec.json`、`docs/PHLINK_PROTOCOL.md`；
本仓库的 `protocol/` 与 `tests/fixtures/phlink_vectors.json` 是从主仓库同步的副本，
便于独立构建与后续公开。

## Workspace

| crate | 作用 | 依赖/特性 |
|---|---|---|
| `phlink-proto` | 帧、CRC16/CRC32、流解析/数据报、全部消息 payload、IO 头 | `no_std + alloc`，无 I/O、`forbid(unsafe_code)` |
| `phlink-session` | 客户端会话状态机：HELLO、重试、事件、订阅、保活、静默探测、承载 profile | `no_std + alloc`，调用方驱动，无系统时钟/线程 |
| `phlink-c` | 稳定 C ABI（`include/phlink.h`）：不透明句柄、轮询式事件与发送队列 | 供 C/C++/Python CFFI/C# P-Invoke/JNI 接入 |

## 设计约定

- 帧格式、payload 布局、状态码、主题、features、IO op 以 `protocol/phlink.spec.json` 为准。
- 协议核心不按传输类型分支：承载差异由 `SessionConfig`（`Stream`/`Datagram`、上限、超时）与
  HELLO features/topics 协商提供。
- 时间、随机数、实际 I/O 均由调用方注入/驱动；核心不阻塞、不开线程，方便嵌入任意事件循环。
- 不可信输入返回错误，不 panic；`phlink-proto`/`phlink-session` 使用 `#![forbid(unsafe_code)]`。

## 使用示例（Rust）

```rust
use phlink_proto::*;
use phlink_session::*;

let mut s = ClientSession::new(SessionConfig::usb_vendor().with_topics(TOPIC_POINTER));
s.start(now_ms, nonce)?;              // 发出 HELLO
// 传输层读出字节后喂给会话：
s.feed_stream(&rx_bytes, now_ms);
s.tick(now_ms);                       // 重试/帧间超时/保活/静默探测
while let Some(tx) = s.next_tx() { transport.write(&tx); }
while let Some(ev) = s.poll_event() { /* Opened / Response / Event / Timeout / Closed */ }
```

请求/应答是异步事件式的（多请求可在途）：

```rust
let seq = s.ping(b"1234", now_ms)?;
// 之后通过 Event::Response { seq, status, body, .. } 拿到结果
```

## C ABI

`crates/phlink-c/include/phlink.h` 是对外稳定接口：`phl_config_*` 生成承载 profile，
`phl_client_new/start/feed_stream/feed_datagram/tick/request/next_tx/poll_event/free`。
所有事件/应答 body 由调用方提供缓冲区；`phl_client_next_tx` / `phl_client_poll_event`
在缓冲区不足时返回 `PHL_ERR_TOO_SMALL` 且不消费队列项。

## 测试

```bash
cargo test
```

覆盖：共享帧/字节流/数据报向量、契约常量对账、全部消息与 IO 头往返/边界、会话状态机
（握手/重试/事件/保活/静默探测/帧间超时/数据报）、C ABI 握手与事件流程。

## 后续

- IO 流高层客户端 helper（BEGIN/READ/DATA/END 自动分片与重试）
- Python/Android 绑定与 conformance CLI / 模拟设备
