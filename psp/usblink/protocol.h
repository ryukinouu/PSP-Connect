/*
 * PSP-Connect USB link wire protocol (version 1).
 * Mirrored in pc/link/src/frame.rs. Documented in docs/protocol.md.
 *
 * Both bulk directions carry a byte stream of frames:
 *
 *   u8  type     (never 0)
 *   u8  channel
 *   u16 length   (little endian, payload bytes, <= USBLINK_MAX_FRAME)
 *   u8  payload[length]
 *
 * A 0x00 byte where a frame would start is padding and is skipped.
 * Each USB write must not be a multiple of 64 bytes long (so the
 * receiver always sees a short packet and completes its request);
 * the writer appends one 0x00 byte when it would be.
 *
 * SPDX-License-Identifier: GPL-3.0-or-later
 */
#ifndef PSPCONNECT_PROTOCOL_H
#define PSPCONNECT_PROTOCOL_H

#define USBLINK_PROTO_VERSION  2
#define USBLINK_MAGIC          0x4E4F4350u /* "PCON" little endian */

#define USBLINK_FRAME_HDR      4
#define USBLINK_MAX_FRAME      8192

/* PC -> PSP requests; the PSP answers with (type | 0x80). */
#define FRAME_HELLO            0x01
#define FRAME_ECHO             0x02
#define FRAME_CTRL_LOG         0x03
#define FRAME_STATS            0x04
#define FRAME_BRIDGE           0x05  /* u8 up: 1 = the PC accepts OPEN from now on. Reply: empty */
#define FRAME_REPLY            0x80

/*
 * Stream channels (v2): TCP connections that PSP code opens and the PC app
 * relays. The PSP picks the channel id (1..USBLINK_MAX_CHANNELS).
 *
 *   OPEN   PSP -> PC  OpenRequest. The PC answers OPEN|REPLY with an i32:
 *                     0 = connected, < 0 = USBLINK_ERR_* (refused, ...).
 *   DATA   both ways  stream bytes. PC -> PSP never has more than
 *                     USBLINK_CH_WINDOW bytes unconfirmed per channel.
 *   CREDIT PSP -> PC  u32: bytes the PSP program consumed (window refill).
 *   CLOSE  PC -> PSP  i32 reason (0 = the server closed, < 0 = error):
 *                     the TCP connection ended, no more DATA follows.
 *          PSP -> PC  i32 reason: the PSP program closed the channel. The PC
 *                     drops the connection and answers CLOSE|REPLY, after
 *                     which the id may be reused. Neither side sends anything
 *                     else on the channel after that reply.
 *
 * HELLO from the PC resets every channel (a new PC session knows none of them).
 */
#define FRAME_OPEN             0x10
#define FRAME_DATA             0x11
#define FRAME_CLOSE            0x12
#define FRAME_CREDIT           0x13

#define USBLINK_MAX_CHANNELS   24
#define USBLINK_CH_WINDOW      8192

#define USBLINK_PROTO_TCP      1

typedef struct __attribute__((packed)) OpenRequest {
	unsigned char proto;       /* USBLINK_PROTO_TCP */
	unsigned char reserved;
	unsigned short port;       /* little endian */
	unsigned int ip;           /* IPv4 as the PSP program gave it (network byte order) */
} OpenRequest;

/* Error codes: returned by the API and carried in OPEN replies / CLOSE reasons. */
#define USBLINK_ERR_INVAL      (-22)
#define USBLINK_ERR_BADHANDLE  (-9)
#define USBLINK_ERR_AGAIN      (-11)   /* would block */
#define USBLINK_ERR_NOMEM      (-12)
#define USBLINK_ERR_NOLINK     (-107)  /* no PC app connected */
#define USBLINK_ERR_RESET      (-104)  /* USB link or PC app went away */
#define USBLINK_ERR_TIMEOUT    (-110)
#define USBLINK_ERR_REFUSED    (-111)
#define USBLINK_ERR_UNREACH    (-113)  /* the PC could not reach that address */
#define USBLINK_ERR_CLOSED     (-32)   /* sending after the connection ended */
#define USBLINK_ERR_BUSY       (-16)   /* no free channel */

/* HELLO reply payload (little endian, packed) */
typedef struct __attribute__((packed)) HelloReply {
	unsigned int magic;
	unsigned short proto_version;
	unsigned char mode;
	unsigned char speed;
	unsigned short max_frame;
	unsigned short bcd_device;
	char build[32];
} HelloReply;

/* STATS reply payload */
typedef struct __attribute__((packed)) StatsReply {
	unsigned int rx_bytes;
	unsigned int tx_bytes;
	unsigned int rx_frames;
	unsigned int tx_frames;
	unsigned int echo_frames;
	unsigned int bad_frames;
	unsigned int attach_count;
	unsigned int detach_count;
	int last_rx_retcode;
	int last_tx_retcode;
	int last_error;
} StatsReply;

/* CTRL_LOG reply payload: u32 total_seen, u32 count, then count entries */
typedef struct __attribute__((packed)) CtrlLogEntryWire {
	unsigned char bmRequestType;
	unsigned char bRequest;
	unsigned short wValue;
	unsigned short wIndex;
	unsigned short wLength;
	int arg1;
	int arg2;
	int result;
} CtrlLogEntryWire;

#endif
