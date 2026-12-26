#!/usr/bin/env python3
"""用 Rust 协议核心 + Python 串口壳做真机冒烟：
HELLO 握手 → （可选）SET_BAUD 切到目标波特率 → API_CALL GET_VERSION → IO 读 WEB_INDEX → 订阅 LOG 事件。

用法（树莓派，WCH 驱动节点）：
  python3 python/examples/serial_smoke.py --port /dev/ttyCH343USB0 --baud 6000000
"""
from __future__ import annotations

import argparse
import hashlib
import struct
import sys
import time
from pathlib import Path

import serial

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import phlink_rs as P  # noqa: E402

FEAT_SET_BAUD = 1 << 8


class SerialShell:
    def __init__(self, port: str, baud: int):
        self.port = port
        self.baud = baud
        self.ser: serial.Serial | None = None
        self.reopen(baud)

    def reopen(self, baud: int):
        if self.ser is not None:
            try:
                self.ser.close()
            except Exception:
                pass
        self.ser = serial.Serial(self.port, baud, timeout=0, write_timeout=1)
        # 丢弃串口里残留字节
        try:
            self.ser.reset_input_buffer()
        except Exception:
            pass
        self.baud = baud

    def close(self):
        if self.ser is not None:
            try:
                self.ser.close()
            except Exception:
                pass
            self.ser = None

    def drain_tx(self, s: P.Session) -> int:
        n = 0
        while True:
            f = s.next_tx()
            if f is None:
                break
            self.ser.write(f)
            self.ser.flush()
            n += 1
        return n

    def pump(self, s: P.Session, now: int) -> list[dict]:
        # 先把会话当前所有待发帧写出
        self.drain_tx(s)
        waiting = self.ser.in_waiting
        if waiting:
            s.feed_stream(self.ser.read(waiting), now)
        self.drain_tx(s)
        events = []
        while True:
            ev = s.poll_event()
            if ev is None:
                break
            events.append(ev)
        return events


def wait_hello(shell: SerialShell, s: P.Session, nonce: int, timeout_s: float = 3.0) -> dict | None:
    t0 = time.monotonic()
    s.start(int(t0 * 1000), nonce)
    while time.monotonic() - t0 < timeout_s:
        now = int(time.monotonic() * 1000)
        s.tick(now)
        for ev in shell.pump(s, now):
            if ev["kind"] == P.PHL_EV_OPENED:
                return ev
            if ev["kind"] == P.PHL_EV_CLOSED:
                return None
        time.sleep(0.001)
    return None


def wait_event(s: P.Session, shell: SerialShell, predicate, timeout_s: float = 5.0) -> dict | None:
    t0 = time.monotonic()
    while time.monotonic() - t0 < timeout_s:
        now = int(time.monotonic() * 1000)
        s.tick(now)
        for ev in shell.pump(s, now):
            if predicate(ev):
                return ev
        time.sleep(0.0005)
    return None


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--port", default="/dev/ttyCH343USB0")
    ap.add_argument("--baud", type=int, default=6_000_000)
    ap.add_argument("--timeout", type=float, default=15.0)
    args = ap.parse_args()

    # 优先在 115200 握手（设备复位默认）；若设备当前已在目标速率则直接试目标速率
    tried = []
    shell = None
    session = None
    nonce = 0x1234ABCD
    for initial in [115200] + ([args.baud] if args.baud != 115200 else []):
        tried.append(initial)
        try:
            sh = SerialShell(args.port, initial)
        except Exception as e:
            print(f"open {args.port}@{initial} failed: {e}", file=sys.stderr)
            continue
        sess = P.Session(
            "uart",
            baud=args.baud,
            initial_topics=0,
            peer_silent_ms=0,
            keepalive_ms=0,
            name="phlink-rs-smoke",
            version="0.1",
        )
        ev = wait_hello(sh, sess, nonce, timeout_s=2.0)
        if ev is not None:
            shell, session = sh, sess
            print(f"HELLO ok @{initial}: fw={ev['fw']} board={ev['board']} sid={ev['session_id']} features=0x{ev['features']:X}")
            break
        sh.close()
        sess.free()
    if shell is None or session is None:
        print(f"HELLO failed at bauds {tried}", file=sys.stderr)
        return 1

    s = session
    try:
        # 切到目标波特率（115200 → 6M）
        if shell.baud != args.baud:
            if (ev["features"] & FEAT_SET_BAUD) == 0:
                print(f"device has no SET_BAUD feature; stay at {shell.baud}", file=sys.stderr)
            else:
                seq = s.request(P.T_SET_BAUD, struct.pack("<I", args.baud), int(time.monotonic() * 1000))
                r = wait_event(s, shell, lambda e: e["kind"] == P.PHL_EV_RESPONSE and e["seq"] == seq, 3.0)
                if r is None or r["status"] != P.ST_OK:
                    print(f"SET_BAUD failed: {r}", file=sys.stderr)
                    return 1
                # 设备：旧速率 OK → 排空 → 50ms 后切换；客户端等保护时间后重开
                time.sleep(0.08)
                shell.reopen(args.baud)
                pseq = s.ping(b"6m!", int(time.monotonic() * 1000))
                pr = wait_event(s, shell, lambda e: e["kind"] == P.PHL_EV_RESPONSE and e["seq"] == pseq, 3.0)
                if pr is None or pr["status"] != P.ST_OK or pr["data"] != b"6m!":
                    print("PING after SET_BAUD failed; waiting device rollback to 115200", file=sys.stderr)
                    time.sleep(1.2)
                    shell.reopen(115200)
                    return 1
                print(f"SET_BAUD ok -> {args.baud}")

        # API_CALL GET_VERSION
        seq = s.request(P.T_API_CALL, P.pack_api_call(1, P.API_GET_VERSION), int(time.monotonic() * 1000))
        r = wait_event(s, shell, lambda e: e["kind"] == P.PHL_EV_RESPONSE and e["seq"] == seq, 3.0)
        if r is None or r["status"] != P.ST_OK:
            print(f"API GET_VERSION failed: {r}", file=sys.stderr)
            return 1
        print(f"API GET_VERSION ok: {r['data'].decode('utf-8', 'replace').strip()}")

        # IO 读 WEB_INDEX
        io_id = s.io_read(P.IO_WEB_INDEX, None, int(time.monotonic() * 1000))
        done = wait_event(
            s, shell,
            lambda e: e["kind"] == P.PHL_EV_IO_COMPLETED and e["seq"] == io_id,
            args.timeout,
        )
        if done is None or done["status"] != P.ST_OK:
            print(f"IO read WEB_INDEX failed: {done}", file=sys.stderr)
            return 1
        html_gz = done["data"]
        print(f"IO WEB_INDEX ok: {len(html_gz)}B sha256={hashlib.sha256(html_gz).hexdigest()[:16]}")

        # 订阅 LOG 事件，等最多 2s 看是否能收到事件（设备可能在无日志时静默）
        s.subscribe(P.TOPIC_LOG, int(time.monotonic() * 1000))
        time.sleep(0.1)
        # 触发一次 API 请求可能产生日志；顺便测试事件路径
        seq = s.request(P.T_API_CALL, P.pack_api_call(2, P.API_GET_VERSION), int(time.monotonic() * 1000))
        got_log = False
        t0 = time.monotonic()
        while time.monotonic() - t0 < 2.0:
            now = int(time.monotonic() * 1000)
            s.tick(now)
            for e in shell.pump(s, now):
                if e["kind"] == P.PHL_EV_EVENT and e["msg_type"] == P.T_LOG_EVENT:
                    print(f"LOG event ok: {e['data'].decode('utf-8', 'replace').strip()[:80]}")
                    got_log = True
            if got_log:
                break
            time.sleep(0.01)
        if not got_log:
            print("LOG event: no log within 2s (device quiet)")

        s.close(int(time.monotonic() * 1000))
        shell.drain_tx(s)
        print("SMOKE OK")
        return 0
    finally:
        shell.close()
        s.free()


if __name__ == "__main__":
    sys.exit(main())
