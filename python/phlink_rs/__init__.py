"""PHLink v2 Rust 协议核心的 Python 绑定（通过 C ABI + cffi）。

传输（串口/UDP/USB）和 HTTP/WS 壳仍由 Python 负责；协议帧、会话状态机、
请求重试、IO 流（BEGIN/READ/DATA/END）由 Rust `phlink-session` 实现。

库路径查找顺序：
  1. 环境变量 PHLINK_C_LIB
  2. 包目录下的 libphlink_c.(so|dylib) / phlink_c.dll
  3. 仓库 target/{release,debug}/ 下的对应动态库
"""
from __future__ import annotations

import os
import struct
from pathlib import Path
from typing import Any, Dict, Optional

from cffi import FFI

ffi = FFI()
ffi.cdef(
    """
    typedef unsigned char uint8_t;
    typedef unsigned short uint16_t;
    typedef unsigned int uint32_t;
    typedef unsigned long long uint64_t;
    typedef int int32_t;

    typedef struct phl_client_t phl_client_t;

    typedef struct phl_client_config {
        uint32_t abi_version;
        uint32_t struct_size;
        uint8_t  framing;
        uint16_t local_max_payload;
        const char *name;
        const char *version;
        uint32_t initial_topics;
        uint32_t request_rto_ms;
        uint32_t uart_baud;
        uint8_t  max_retries;
        uint32_t keepalive_ms;
        uint32_t hello_rto_ms;
        uint8_t  hello_max_retries;
        uint32_t frame_gap_timeout_ms;
        uint32_t peer_silent_ms;
    } phl_client_config_t;

    typedef struct phl_event {
        uint32_t kind;
        uint16_t seq;
        uint8_t  msg_type;
        uint16_t status;
        uint32_t nonce;
        uint16_t max_payload;
        uint8_t  session_id;
        uint32_t features;
        char     board[33];
        char     fw[33];
        uint32_t data_len;
    } phl_event_t;

    int32_t phl_config_usb_vendor(phl_client_config_t *out);
    int32_t phl_config_udp(phl_client_config_t *out);
    int32_t phl_config_pio_winusb(phl_client_config_t *out);
    int32_t phl_config_uart(phl_client_config_t *out, uint32_t baud);

    uint32_t phl_abi_version(void);

    phl_client_t *phl_client_new(const phl_client_config_t *cfg);
    void phl_client_free(phl_client_t *c);

    int32_t  phl_client_start(phl_client_t *c, uint64_t now_ms, uint32_t nonce);
    uint32_t phl_client_feed_stream(phl_client_t *c, const uint8_t *data, size_t len, uint64_t now_ms);
    int32_t  phl_client_feed_datagram(phl_client_t *c, const uint8_t *data, size_t len, uint64_t now_ms);
    void     phl_client_tick(phl_client_t *c, uint64_t now_ms);

    int32_t phl_client_request(phl_client_t *c, uint8_t msg_type, const uint8_t *payload,
                               size_t len, uint64_t now_ms, uint16_t *out_seq);
    int32_t phl_client_send_event(phl_client_t *c, uint8_t msg_type, const uint8_t *payload,
                                  size_t len, uint64_t now_ms, uint16_t *out_seq);
    int32_t phl_client_subscribe(phl_client_t *c, uint32_t topics, uint64_t now_ms, uint16_t *out_seq);
    int32_t phl_client_ping(phl_client_t *c, const uint8_t *echo, size_t len,
                            uint64_t now_ms, uint16_t *out_seq);
    int32_t phl_client_set_io_chunk_limit(phl_client_t *c, uint16_t limit);
    int32_t phl_client_io_read(phl_client_t *c, uint16_t op, uint8_t slot_idx, uint8_t has_slot,
                               uint64_t now_ms, uint16_t *out_id);
    int32_t phl_client_io_write(phl_client_t *c, uint16_t op, const uint8_t *data, size_t len,
                                uint8_t slot_idx, uint8_t has_slot,
                                uint8_t reload_enable, uint8_t reload_value,
                                uint64_t now_ms, uint16_t *out_id);
    void    phl_client_close(phl_client_t *c, uint64_t now_ms);

    int32_t  phl_client_next_tx(phl_client_t *c, uint8_t *out, size_t cap, size_t *out_len);
    int32_t  phl_client_poll_event(phl_client_t *c, phl_event_t *ev, uint8_t *data, size_t cap);
    int32_t  phl_client_state(const phl_client_t *c);
    uint16_t phl_client_peer_max_payload(const phl_client_t *c);
    """
)

# ---- 常量（与 phlink_proto / C ABI 一致） ----
PHL_OK = 0
PHL_ERR_NULL = -1
PHL_ERR_TOO_SMALL = -2
PHL_ERR_INVALID = -3
PHL_ERR_STATE = -4

PHL_EV_OPENED = 1
PHL_EV_RESPONSE = 2
PHL_EV_EVENT = 3
PHL_EV_TIMEOUT = 4
PHL_EV_CLOSED = 5
PHL_EV_IO_COMPLETED = 6

PHL_STATE_IDLE = 0
PHL_STATE_HELLO_WAIT = 1
PHL_STATE_OPEN = 2
PHL_STATE_CLOSED = 3

T_HELLO = 0x01
T_PING = 0x02
T_GOODBYE = 0x03
T_SUBSCRIBE = 0x04
T_SET_BAUD = 0x05
T_APP_DISPLAY_STATE = 0x20
T_HOST_DISPLAY_OVERRIDE = 0x21
T_POINTER = 0x22
T_TOUCH_LOCK = 0x23
T_DETECT_RESULT = 0x30
T_OCR_RESULT = 0x31
T_TEMPLATE_RESULT = 0x32
T_VISION_PAUSE = 0x40
T_VISION_RESUME = 0x41
T_OCR_REQUEST = 0x42
T_OCR_CONFIG = 0x43
T_TEMPLATE_REQUEST = 0x44
T_INPUT_MOUSE = 0x50
T_INPUT_KEYBOARD = 0x51
T_INPUT_GAMEPAD = 0x52
T_INPUT_TOUCH = 0x53
T_LUA_EVENT = 0x54
T_MAKCU = 0x60
T_MAKCU_EVENT = 0x61
T_FERRUM = 0x62
T_KMBOX = 0x63
T_API_CALL = 0x70
T_LOG_EVENT = 0x71
T_GYRO_EVENT = 0x72
T_IO_BEGIN = 0x73
T_IO_DATA = 0x74
T_IO_END = 0x75
T_IO_READ = 0x76

ST_OK = 0x0000
ST_UNKNOWN_TYPE = 0x0001
ST_INVALID_PAYLOAD = 0x0002
ST_HANDSHAKE_REQUIRED = 0x0003
ST_BUSY = 0x0004
ST_UNSUPPORTED = 0x0005
ST_TOO_LARGE = 0x0006
ST_DUPLICATE = 0x0007
ST_INTERNAL = 0x0008
ST_NOT_FOUND = 0x0009
ST_FORBIDDEN = 0x000A
ST_CONFLICT = 0x000B
ST_UNPROCESSABLE = 0x000C

TOPIC_POINTER = 1 << 0
TOPIC_MAKCU_EVENT = 1 << 1
TOPIC_VISION_CONTROL = 1 << 2
TOPIC_TOUCH_LOCK = 1 << 3
TOPIC_LOG = 1 << 4
TOPIC_GYRO = 1 << 5
TOPIC_ALL = TOPIC_POINTER | TOPIC_MAKCU_EVENT | TOPIC_VISION_CONTROL | TOPIC_TOUCH_LOCK | TOPIC_LOG | TOPIC_GYRO

API_GET_VERSION = 1
WEB_FAMILY = 0x01
WEB_OP_API_CALL = 0x0001

IO_LUA_IMAGE = 1
IO_WEB_INDEX = 2
IO_WEB_MANIFEST = 3
IO_WEB_SW = 4
IO_SLOT_BLOB = 5
IO_LUA_PARAMS = 6
IO_LUA_PROJECT = 7
IO_LW_MODEL = 8

EVENT_NAMES = {
    PHL_EV_OPENED: "opened",
    PHL_EV_RESPONSE: "response",
    PHL_EV_EVENT: "event",
    PHL_EV_TIMEOUT: "timeout",
    PHL_EV_CLOSED: "closed",
    PHL_EV_IO_COMPLETED: "io_completed",
}


class PhlinkError(RuntimeError):
    def __init__(self, code: int, what: str = ""):
        self.code = code
        super().__init__(f"{what} failed (code {code})")


def _find_lib() -> str:
    env = os.environ.get("PHLINK_C_LIB")
    if env:
        return env
    here = Path(__file__).resolve().parent
    names = ["libphlink_c.so", "libphlink_c.dylib", "phlink_c.dll"]
    candidates = [here / n for n in names]
    root = here.parent.parent
    for sub in ("target/release", "target/debug", "target/aarch64-unknown-linux-gnu/release"):
        candidates.extend(root / sub / n for n in names)
    for p in candidates:
        if p.exists():
            return str(p)
    raise OSError(
        "找不到 phlink_c 动态库；先 `cargo build --release -p phlink-c`，"
        "或设置环境变量 PHLINK_C_LIB"
    )


_lib = None


def _get_lib():
    global _lib
    if _lib is None:
        _lib = ffi.dlopen(_find_lib())
    return _lib


def pack_api_call(req_id: int, api_id: int, args: bytes = b"") -> bytes:
    """T_API_CALL web 请求 payload：family|opcode|req_id|api_id|args。"""
    return struct.pack("<BHHH", WEB_FAMILY, WEB_OP_API_CALL, req_id, api_id) + bytes(args)


class Session:
    """PHLink 客户端会话（Rust 核心）。"""

    def __init__(
        self,
        profile: str = "usb_vendor",
        *,
        baud: Optional[int] = None,
        name: Optional[str] = None,
        version: Optional[str] = None,
        initial_topics: Optional[int] = None,
        peer_silent_ms: Optional[int] = None,
        keepalive_ms: Optional[int] = None,
        max_retries: Optional[int] = None,
        io_chunk_limit: Optional[int] = None,
    ):
        lib = _get_lib()
        cfg = ffi.new("phl_client_config_t *")
        p = profile.lower()
        if p in ("usb", "usb_vendor"):
            _check(lib.phl_config_usb_vendor(cfg), "config_usb_vendor")
        elif p == "udp":
            _check(lib.phl_config_udp(cfg), "config_udp")
        elif p in ("pio", "pio_winusb"):
            _check(lib.phl_config_pio_winusb(cfg), "config_pio_winusb")
        elif p in ("uart", "serial"):
            if baud is None:
                baud = 115200
            _check(lib.phl_config_uart(cfg, int(baud)), "config_uart")
        else:
            raise ValueError(f"unknown PHLink profile: {profile}")

        if initial_topics is not None:
            cfg.initial_topics = int(initial_topics)
        if peer_silent_ms is not None:
            cfg.peer_silent_ms = int(peer_silent_ms)
        if keepalive_ms is not None:
            cfg.keepalive_ms = int(keepalive_ms)
        if max_retries is not None:
            cfg.max_retries = int(max_retries)

        keepalive_refs = []
        if name is not None:
            b = ffi.new("char[]", name.encode("utf-8"))
            keepalive_refs.append(b)
            cfg.name = b
        if version is not None:
            b = ffi.new("char[]", version.encode("utf-8"))
            keepalive_refs.append(b)
            cfg.version = b

        ptr = lib.phl_client_new(cfg)
        if ptr == ffi.NULL:
            raise PhlinkError(PHL_ERR_INVALID, "client_new")
        self._lib = lib
        self._ptr = ptr
        self._freed = False
        if io_chunk_limit is not None:
            _check(lib.phl_client_set_io_chunk_limit(ptr, int(io_chunk_limit)), "set_io_chunk_limit")

    # ------------------------------------------------------------------ 生命周期

    def start(self, now_ms: int, nonce: int) -> None:
        _check(self._lib.phl_client_start(self._ptr, int(now_ms), int(nonce)), "start")

    def tick(self, now_ms: int) -> None:
        self._lib.phl_client_tick(self._ptr, int(now_ms))

    def set_io_chunk_limit(self, limit: int) -> None:
        _check(self._lib.phl_client_set_io_chunk_limit(self._ptr, int(limit)), "set_io_chunk_limit")

    def close(self, now_ms: int) -> None:
        self._lib.phl_client_close(self._ptr, int(now_ms))

    def free(self) -> None:
        if not self._freed:
            self._lib.phl_client_free(self._ptr)
            self._freed = True
            self._ptr = ffi.NULL

    def __enter__(self):
        return self

    def __exit__(self, exc_type, exc, tb):
        self.free()

    def __del__(self):
        try:
            self.free()
        except Exception:
            pass

    # ------------------------------------------------------------------ 输入/输出

    def feed_stream(self, data: bytes, now_ms: int) -> int:
        data = bytes(data)
        if data:
            buf = ffi.new("uint8_t[]", data)
            ptr = ffi.cast("const uint8_t *", buf)
            return int(self._lib.phl_client_feed_stream(self._ptr, ptr, len(data), int(now_ms)))
        return int(self._lib.phl_client_feed_stream(self._ptr, ffi.NULL, 0, int(now_ms)))

    def feed_datagram(self, data: bytes, now_ms: int) -> bool:
        data = bytes(data)
        if data:
            buf = ffi.new("uint8_t[]", data)
            ptr = ffi.cast("const uint8_t *", buf)
            rc = int(self._lib.phl_client_feed_datagram(self._ptr, ptr, len(data), int(now_ms)))
        else:
            rc = int(self._lib.phl_client_feed_datagram(self._ptr, ffi.NULL, 0, int(now_ms)))
        if rc < 0:
            raise PhlinkError(rc, "feed_datagram")
        return rc == 1

    def next_tx(self) -> Optional[bytes]:
        need = ffi.new("size_t *")
        rc = int(self._lib.phl_client_next_tx(self._ptr, ffi.NULL, 0, need))
        if rc == 0:
            return None
        if rc not in (PHL_ERR_TOO_SMALL, 1):
            raise PhlinkError(rc, "next_tx")
        n = int(need[0])
        if n == 0:
            return None
        buf = ffi.new("uint8_t[]", n)
        rc = int(self._lib.phl_client_next_tx(self._ptr, buf, n, need))
        if rc != 1:
            raise PhlinkError(rc, "next_tx")
        return bytes(ffi.buffer(buf, int(need[0])))

    def _buf_arg(self, data: bytes):
        """返回 (keepalive, ptr, len)；调用方必须持有 keepalive 直到 C 调用返回。"""
        if not data:
            return None, ffi.NULL, 0
        buf = ffi.new("uint8_t[]", data)
        return buf, ffi.cast("const uint8_t *", buf), len(data)

    def request(self, msg_type: int, payload: bytes = b"", now_ms: int = 0) -> int:
        out = ffi.new("uint16_t *")
        _buf, ptr, n = self._buf_arg(bytes(payload))
        _check(self._lib.phl_client_request(self._ptr, int(msg_type), ptr, n, int(now_ms), out), "request")
        return int(out[0])

    def send_event(self, msg_type: int, payload: bytes = b"", now_ms: int = 0) -> int:
        out = ffi.new("uint16_t *")
        _buf, ptr, n = self._buf_arg(bytes(payload))
        _check(self._lib.phl_client_send_event(self._ptr, int(msg_type), ptr, n, int(now_ms), out), "send_event")
        return int(out[0])

    def subscribe(self, topics: int, now_ms: int = 0) -> int:
        out = ffi.new("uint16_t *")
        _check(self._lib.phl_client_subscribe(self._ptr, int(topics), int(now_ms), out), "subscribe")
        return int(out[0])

    def ping(self, echo: bytes = b"", now_ms: int = 0) -> int:
        out = ffi.new("uint16_t *")
        _buf, ptr, n = self._buf_arg(bytes(echo))
        _check(self._lib.phl_client_ping(self._ptr, ptr, n, int(now_ms), out), "ping")
        return int(out[0])

    def io_read(self, op: int, slot_idx: Optional[int] = None, now_ms: int = 0) -> int:
        out = ffi.new("uint16_t *")
        has = 1 if slot_idx is not None else 0
        _check(
            self._lib.phl_client_io_read(self._ptr, int(op), int(slot_idx or 0), has, int(now_ms), out),
            "io_read",
        )
        return int(out[0])

    def io_write(
        self,
        op: int,
        data: bytes,
        slot_idx: Optional[int] = None,
        reload: Optional[int] = None,
        now_ms: int = 0,
    ) -> int:
        out = ffi.new("uint16_t *")
        _buf, ptr, n = self._buf_arg(bytes(data))
        has_slot = 1 if slot_idx is not None else 0
        has_reload = 1 if reload is not None else 0
        _check(
            self._lib.phl_client_io_write(
                self._ptr,
                int(op),
                ptr,
                n,
                int(slot_idx or 0),
                has_slot,
                has_reload,
                int(reload or 0),
                int(now_ms),
                out,
            ),
            "io_write",
        )
        return int(out[0])

    # ------------------------------------------------------------------ 事件

    def poll_event(self) -> Optional[Dict[str, Any]]:
        ev = ffi.new("phl_event_t *")
        cap = 2048
        buf = ffi.new("uint8_t[]", cap)
        rc = int(self._lib.phl_client_poll_event(self._ptr, ev, buf, cap))
        if rc == 0:
            return None
        if rc == PHL_ERR_TOO_SMALL:
            cap = int(ev.data_len)
            buf = ffi.new("uint8_t[]", max(cap, 1))
            rc = int(self._lib.phl_client_poll_event(self._ptr, ev, buf, cap))
        if rc != 1:
            raise PhlinkError(rc, "poll_event")
        n = int(ev.data_len)
        data = bytes(ffi.buffer(buf, n)) if n else b""
        kind = int(ev.kind)
        out: Dict[str, Any] = {
            "kind": kind,
            "name": EVENT_NAMES.get(kind, f"unknown({kind})"),
            "seq": int(ev.seq),
            "msg_type": int(ev.msg_type),
            "status": int(ev.status),
            "data": data,
        }
        if kind == PHL_EV_OPENED:
            out.update(
                nonce=int(ev.nonce),
                max_payload=int(ev.max_payload),
                session_id=int(ev.session_id),
                features=int(ev.features),
                board=_cstr(ev.board),
                fw=_cstr(ev.fw),
            )
        elif kind == PHL_EV_CLOSED:
            out["reason"] = data.decode("ascii", errors="replace")
        return out

    # ------------------------------------------------------------------ 只读状态

    @property
    def state(self) -> int:
        return int(self._lib.phl_client_state(self._ptr))

    @property
    def peer_max_payload(self) -> int:
        return int(self._lib.phl_client_peer_max_payload(self._ptr))

    @property
    def abi_version(self) -> int:
        return int(self._lib.phl_abi_version())


def _cstr(arr) -> str:
    raw = bytes(ffi.buffer(arr, len(arr)))
    return raw.split(b"\x00", 1)[0].decode("utf-8", errors="replace")


def _check(rc: int, what: str) -> None:
    if int(rc) != PHL_OK:
        raise PhlinkError(int(rc), what)
