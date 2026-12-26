import os
import struct
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "python"))
for cand in [
    ROOT / "target/release/libphlink_c.dylib",
    ROOT / "target/release/libphlink_c.so",
    ROOT / "target/debug/libphlink_c.dylib",
    ROOT / "target/debug/libphlink_c.so",
]:
    if cand.exists():
        os.environ.setdefault("PHLINK_C_LIB", str(cand))
        break

import phlink_rs as P  # noqa: E402


def crc16(data: bytes) -> int:
    crc = 0xFFFF
    for b in data:
        crc ^= b << 8
        for _ in range(8):
            crc = ((crc << 1) ^ 0x1021) & 0xFFFF if crc & 0x8000 else (crc << 1) & 0xFFFF
    return crc


def encode_frame(ty: int, flags: int, seq: int, payload: bytes) -> bytes:
    head = b"PHLK" + struct.pack("<BBBBHH", 2, ty, flags, 0, seq, len(payload)) + payload
    return head + struct.pack("<H", crc16(head))


def rsp_payload(status: int, body: bytes = b"") -> bytes:
    return struct.pack("<H", status) + body


def hello_rsp(seq: int, nonce: int) -> bytes:
    body = struct.pack("<IHBBI", nonce, 1024, 1, 0, 0x3FF) + b"\x05pico2" + b"\x04test"
    return encode_frame(P.T_HELLO, 1, seq, rsp_payload(0, body))


class BindingTests(unittest.TestCase):
    def test_handshake_ping_and_io_read(self):
        now = 0
        with P.Session("usb_vendor", initial_topics=0, peer_silent_ms=0) as s:
            self.assertEqual(s.abi_version, 1)
            self.assertEqual(s.state, P.PHL_STATE_IDLE)
            s.start(now, 0x12345678)
            self.assertEqual(s.state, P.PHL_STATE_HELLO_WAIT)
            raw = s.next_tx()
            self.assertIsNotNone(raw)
            self.assertEqual(raw[:4], b"PHLK")
            seq = struct.unpack_from("<H", raw, 8)[0]
            s.feed_stream(hello_rsp(seq, 0x12345678), 1)
            ev = s.poll_event()
            self.assertEqual(ev["kind"], P.PHL_EV_OPENED)
            self.assertEqual(ev["session_id"], 1)
            self.assertEqual(ev["board"], "pico2")
            self.assertEqual(s.state, P.PHL_STATE_OPEN)
            self.assertEqual(s.peer_max_payload, 1024)

            # PING request/response：payload 必须原样进入帧（防 cffi 临时指针悬空）
            pseq = s.request(P.T_PING, b"abcd", 10)
            raw = s.next_tx()
            self.assertEqual(struct.unpack_from("<H", raw, 8)[0], pseq)
            self.assertEqual(raw[5], P.T_PING)
            self.assertEqual(raw[12:-2], b"abcd")

            s.feed_stream(encode_frame(P.T_PING, 1, pseq, rsp_payload(0, b"abcd")), 20)
            ev = s.poll_event()
            self.assertEqual(ev["kind"], P.PHL_EV_RESPONSE)
            self.assertEqual(ev["msg_type"], P.T_PING)
            self.assertEqual(ev["status"], 0)
            self.assertEqual(ev["data"], b"abcd")

            # IO 读两段（chunk=64）
            data = bytes((i * 13 + 7) & 0xFF for i in range(70))
            io_id = s.io_read(P.IO_WEB_INDEX, None, 30)
            raw = s.next_tx()
            begin = s._io_begin_payload(raw)
            tid = 0x11223344
            s.feed_stream(encode_frame(P.T_IO_BEGIN, 1, begin, rsp_payload(0, struct.pack("<IIH", tid, len(data), 64))), 40)
            raw = s.next_tx()
            read0 = s._io_read_payload(raw)
            req_id, tid2, off, n = read0
            self.assertEqual((tid2, off, n), (tid, 0, 64))
            ev_payload = struct.pack("<BHHII", 1, 4, req_id, tid, 0) + data[:64]
            s.feed_stream(encode_frame(P.T_IO_DATA, 0, 1, ev_payload), 50)
            s.feed_stream(encode_frame(P.T_IO_READ, 1, struct.unpack_from("<H", raw, 8)[0], rsp_payload(0)), 50)
            raw = s.next_tx()
            read1 = s._io_read_payload(raw)
            self.assertEqual((read1[2], read1[3]), (64, 6))
            ev_payload = struct.pack("<BHHII", 1, 4, req_id, tid, 64) + data[64:]
            s.feed_stream(encode_frame(P.T_IO_DATA, 0, 2, ev_payload), 60)
            s.feed_stream(encode_frame(P.T_IO_READ, 1, struct.unpack_from("<H", raw, 8)[0], rsp_payload(0)), 60)
            raw = s.next_tx()
            end_seq = struct.unpack_from("<H", raw, 8)[0]
            self.assertEqual(raw[5], P.T_IO_END)
            s.feed_stream(encode_frame(P.T_IO_END, 1, end_seq, rsp_payload(0)), 70)
            ev = s.poll_event()
            self.assertEqual(ev["kind"], P.PHL_EV_IO_COMPLETED)
            self.assertEqual(ev["seq"], io_id)
            self.assertEqual(ev["status"], 0)
            self.assertEqual(ev["data"], data)

            # API_CALL 7 字节 web 头（防 cffi 传参临时指针悬空）
            api_payload = P.pack_api_call(1, 1)
            aseq = s.request(P.T_API_CALL, api_payload, 75)
            raw = s.next_tx()
            self.assertEqual(struct.unpack_from("<H", raw, 8)[0], aseq)
            self.assertEqual(raw[12:-2], api_payload)

            s.close(80)
            self.assertEqual(s.state, P.PHL_STATE_CLOSED)
            raw = s.next_tx()
            self.assertEqual(raw[5], P.T_GOODBYE)


            # helper 解析（仅测试用）
def _io_begin_payload(self, raw: bytes):
    # 帧 12B 头 + web 头 16B
    payload = raw[12:-2]
    return struct.unpack_from("<H", raw, 8)[0]


def _io_read_payload(self, raw: bytes):
    payload = raw[12:-2]
    return struct.unpack_from("<HHIH", payload, 3)[0], struct.unpack_from("<I", payload, 5)[0], struct.unpack_from("<I", payload, 9)[0], struct.unpack_from("<H", payload, 13)[0]


P.Session._io_begin_payload = _io_begin_payload
P.Session._io_read_payload = _io_read_payload

if __name__ == "__main__":
    unittest.main()
