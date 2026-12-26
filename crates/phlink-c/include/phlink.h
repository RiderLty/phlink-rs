/* PHLink v2 C ABI（客户端会话）。
 * 由 crates/phlink-c 导出；调用方驱动，无内部线程/回调。
 * 事件与应答 body 由调用方提供缓冲区；结构体带 abi_version/struct_size。
 */
#ifndef PHLINK_H
#define PHLINK_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define PHLINK_ABI_VERSION 1u

#define PHL_FRAMING_STREAM   0u
#define PHL_FRAMING_DATAGRAM 1u

#define PHL_OK            0
#define PHL_ERR_NULL     -1
#define PHL_ERR_TOO_SMALL -2
#define PHL_ERR_INVALID  -3
#define PHL_ERR_STATE    -4

#define PHL_EV_OPENED   1u
#define PHL_EV_RESPONSE 2u
#define PHL_EV_EVENT    3u
#define PHL_EV_TIMEOUT  4u
#define PHL_EV_CLOSED   5u
#define PHL_EV_IO_COMPLETED 6u

typedef struct phl_client_t phl_client_t;

typedef struct phl_client_config {
    uint32_t abi_version;
    uint32_t struct_size;
    uint8_t  framing;               /* PHL_FRAMING_STREAM / DATAGRAM */
    uint16_t local_max_payload;     /* UART 512; USB/UDP/PIO 1024 */
    const char *name;               /* 可选；NULL=默认 "phlink-rs-c" */
    const char *version;            /* 可选；NULL=默认库版本 */
    uint32_t initial_topics;
    uint32_t request_rto_ms;        /* USB/UDP 300; PIO 400 */
    uint32_t uart_baud;             /* 0=非 UART；>0 时请求超时按波特率计算 */
    uint8_t  max_retries;
    uint32_t keepalive_ms;
    uint32_t hello_rto_ms;
    uint8_t  hello_max_retries;
    uint32_t frame_gap_timeout_ms;  /* 0=关闭；UART/PIO 50 */
    uint32_t peer_silent_ms;        /* 0=关闭；默认 5000 */
} phl_client_config_t;

typedef struct phl_event {
    uint32_t kind;                  /* PHL_EV_* */
    uint16_t seq;
    uint8_t  msg_type;
    uint16_t status;
    uint32_t nonce;                 /* OPENED */
    uint16_t max_payload;           /* OPENED */
    uint8_t  session_id;            /* OPENED */
    uint32_t features;              /* OPENED */
    char     board[33];             /* OPENED，NUL 结尾 */
    char     fw[33];                /* OPENED，NUL 结尾 */
    uint32_t data_len;              /* 附带 data 字节数（见 poll_event） */
} phl_event_t;

/* profile 预置配置；返回 PHL_OK 或负错误码 */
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

/* 高层 IO 流（异步完成）：返回 PHL_OK 并把 io_id 写入 out_id；
 * 完成时 poll_event 返回 PHL_EV_IO_COMPLETED（seq=io_id、status、data=读内容/写为空）。
 * op 见 phlink_proto::IO_*；slot_idx 仅 SLOT_BLOB 使用（has_slot=0 表示无）；
 * reload 仅 LUA_PARAMS 写方向使用（reload_enable=0 表示默认 1）。 */
/* 限制 IO 分片上限：0=用设备协商 chunk；<=960（串口 cdc_acm 可设 220） */
int32_t phl_client_set_io_chunk_limit(phl_client_t *c, uint16_t limit);
int32_t phl_client_io_read(phl_client_t *c, uint16_t op, uint8_t slot_idx, uint8_t has_slot,
                           uint64_t now_ms, uint16_t *out_id);
int32_t phl_client_io_write(phl_client_t *c, uint16_t op, const uint8_t *data, size_t len,
                            uint8_t slot_idx, uint8_t has_slot,
                            uint8_t reload_enable, uint8_t reload_value,
                            uint64_t now_ms, uint16_t *out_id);
void    phl_client_close(phl_client_t *c, uint64_t now_ms);

/* next_tx: 1=已复制；0=队列空；-2=缓冲区不足（out_len 返回所需长度，帧保留）；-1=参数错误 */
int32_t phl_client_next_tx(phl_client_t *c, uint8_t *out, size_t cap, size_t *out_len);

/* poll_event: 1=已取出；0=无事件；-2=缓冲区不足（data_len 返回所需字节，事件保留）；-1=参数错误
 * data 内容：Response=body；Event=事件 payload；Closed=关闭原因 ASCII；其它为空。 */
int32_t phl_client_poll_event(phl_client_t *c, phl_event_t *ev, uint8_t *data, size_t cap);

/* 状态：0=idle, 1=hello_wait, 2=open, 3=closed；-1=参数错误 */
int32_t phl_client_state(const phl_client_t *c);
uint16_t phl_client_peer_max_payload(const phl_client_t *c);

#ifdef __cplusplus
}
#endif

#endif /* PHLINK_H */
