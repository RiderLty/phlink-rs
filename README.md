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
| `phlink-c` | 稳定 C ABI（`include/phlink.h`）：不透明句柄、轮询式事件与发送队列、IO 流 | 供 C/C++/Python CFFI/C# P-Invoke/JNI 接入 |
| `phlink-cli` | conformance 工具与 stdio 模拟设备：`vectors` / `emulate` | 共享向量验证、客户端联调 |
| `python/phlink_rs` | Python 绑定（C ABI + cffi），传输/壳仍在 Python | `Session`、`io_read/io_write`、事件轮询 |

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

## 高层 IO 流

`ClientSession` 已内置 IO 状态机（自动 BEGIN → 分片 READ/IO_DATA 或 DATA → 重试 → END/CRC32）：

```rust
let io_id = session.start_io_read(IO_WEB_INDEX, None, now_ms)?;
session.start_io_write(IO_SLOT_BLOB, data, Some(0), None, now_ms)?;
// 完成后通过 Event::IoCompleted { id, status, data } 取结果
```

## 命令行

```bash
# 跑共享向量（64 帧 / 12 流 / 6 数据报）
cargo run -p phlink-cli -- vectors

# 标准输入输出上的 PHLink 模拟设备（握手/PING/API GET_VERSION/IO 读写）
cargo run -p phlink-cli -- emulate --chunk 480 --read-file some.bin
```

## Python 绑定（C ABI + cffi）

```bash
scripts/build-python-lib.sh          # 生成并复制 libphlink_c 到 python/phlink_rs/
PYTHONPATH=python python3 python/tests/test_binding.py
```

```python
import phlink_rs as P
s = P.Session("uart", baud=6_000_000, initial_topics=0)
s.start(now_ms, nonce)
# 壳循环：串口读写 → s.feed_stream(rx, now)；s.tick(now)；
#          s.next_tx() 写回串口；s.poll_event() 处理 Opened/Response/Event/IoCompleted
s.request(P.T_API_CALL, P.pack_api_call(1, P.API_GET_VERSION), now_ms)
s.io_read(P.IO_WEB_INDEX, None, now_ms)
```

树莓派真实串口冒烟（需 WCH 驱动节点或 cdc_acm 节点）：

```bash
python3 python/examples/serial_smoke.py --port /dev/ttyCH343USB0 --baud 6000000
```

交叉编译 aarch64 Linux 动态库：`cargo zigbuild --release -p phlink-c --target aarch64-unknown-linux-gnu`。

## CI

`.github/workflows/ci.yml` 运行 `cargo fmt --check`、`cargo test --workspace --locked`、
`phlink-cli vectors`，以及（存在同级 `pico-hid-mapper` 时）`scripts/check-sync.sh` 校验契约/向量未漂移。
