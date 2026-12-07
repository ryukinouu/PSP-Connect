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

#define USBLINK_PROTO_VERSION  1
#define USBLINK_MAGIC          0x4E4F4350u /* "PCON" little endian */

#define USBLINK_FRAME_HDR      4
#define USBLINK_MAX_FRAME      8192

/* PC -> PSP requests; the PSP answers with (type | 0x80). */
#define FRAME_HELLO            0x01
#define FRAME_ECHO             0x02
#define FRAME_CTRL_LOG         0x03
#define FRAME_STATS            0x04
#define FRAME_REPLY            0x80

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
