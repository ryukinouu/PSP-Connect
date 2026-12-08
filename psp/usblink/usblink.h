/*
 * PSP-Connect usblink: PSP <-> PC link over USB.
 *
 * Kernel module (usblink.prx). User-mode programs call it through the
 * "usblink" syscall library declared in exports.exp.
 *
 * SPDX-License-Identifier: GPL-3.0-or-later
 */
#ifndef PSPCONNECT_USBLINK_H
#define PSPCONNECT_USBLINK_H

#include "protocol.h"

#ifdef __cplusplus
extern "C" {
#endif

/* Sony's vendor ID is filled in by the PSP's USB bus driver; we only pick the product ID. */
#define USBLINK_VID            0x054C
/* Normal mode: the PC app installs Windows' built-in WinUSB driver when needed. */
#define USBLINK_PID_PLAIN      0xC0DE
/* Experiment: answer Microsoft OS descriptor queries so Windows binds WinUSB by itself. */
#define USBLINK_PID_WCID       0xC0DF

/*
 * Shared with PSP-Projector: when another plugin's USB function is already up,
 * usblink adds its own interface next to it and the PSP shows up as one
 * composite device with this product ID; each PC app opens its own interface.
 */
#define USBLINK_PID_SHARED     0xC0E0
#define USBLINK_PID_PROJECTOR  0x01C9
#define USBLINK_PROJECTOR_MODULE "PSPProjector"

#define USBLINK_MODE_PLAIN     0
#define USBLINK_MODE_WCID      1

#define USBLINK_CTRL_LOG_SIZE  16
#define USBLINK_STEP_LOG_SIZE  16

/* One USB call made while starting or stopping, and what it returned. */
typedef struct UsbLinkStep {
	char what[12];
	int ret;
} UsbLinkStep;

/* One USB control request seen by our driver's recvctl callback. */
typedef struct UsbLinkCtrlEntry {
	unsigned char bmRequestType;
	unsigned char bRequest;
	unsigned short wValue;
	unsigned short wIndex;
	unsigned short wLength;
	int arg1;
	int arg2;
	/* 0 = not handled, 1 = response queued, < 0 = error queueing the response */
	int result;
} UsbLinkCtrlEntry;

typedef struct UsbLinkStatus {
	int size;              /* set by caller to sizeof(UsbLinkStatus) */
	int version;           /* USBLINK_PROTO_VERSION */
	int started;
	int mode;
	unsigned int pid;
	unsigned int bcd_device;
	int usb_state;         /* sceUsbGetState() */
	int attach_count;
	int detach_count;
	int speed;             /* from the attach callback: 1 = full speed, 2 = high speed */
	int hello_done;        /* PC app completed the HELLO handshake in this session */
	unsigned int rx_bytes;
	unsigned int tx_bytes;
	unsigned int rx_frames;
	unsigned int tx_frames;
	unsigned int echo_frames;
	unsigned int bad_frames;
	int last_rx_retcode;
	int last_tx_retcode;
	int last_error;        /* last negative return from a USB call */
	char last_error_where[24];
	int ctrl_sent_done;    /* control responses the bus reported as finished */
	int ctrl_sent_retcode; /* retcode of the last finished control response */
	unsigned int ctrl_total;
	UsbLinkCtrlEntry ctrl[USBLINK_CTRL_LOG_SIZE]; /* ring buffer, ctrl_total % SIZE is next slot */
	/* v2: stream channels */
	int bridge_up;         /* the PC app accepts OPEN requests */
	int session;           /* +1 per USB attach and per HELLO */
	int channels_open;     /* channels in use right now */
	unsigned int opens;    /* OPEN requests sent */
	unsigned int open_fails;
	unsigned int ch_rx_bytes;   /* stream bytes from the PC */
	unsigned int ch_tx_bytes;   /* stream bytes to the PC */
	unsigned int ch_dropped;    /* stream bytes the PC sent beyond the window (protocol error) */
	int auto_start;             /* started with "auto" by the game plugin */
	unsigned int start_attempts;
	/* v3: sharing the USB port */
	int shared;                 /* joined another plugin's USB function (PSP-Projector) */
	int interface_number;       /* what the bus driver gave our interface (-1 before attach) */
	int interface_raw[3];       /* the bus driver's UsbInterface for us, as it was at attach */
	int waited_ms;              /* auto start: time spent waiting for PSP-Projector's USB */
	unsigned int step_count;
	UsbLinkStep steps[USBLINK_STEP_LOG_SIZE]; /* the first USBLINK_STEP_LOG_SIZE steps */
} UsbLinkStatus;

/* usblinkSockState bits */
#define USBLINK_ST_READABLE    0x01  /* recv would return data (or 0 for end of stream) */
#define USBLINK_ST_WRITABLE    0x02  /* send would accept at least one byte */
#define USBLINK_ST_PEER_CLOSED 0x04  /* the server closed: recv returns 0 once drained */
#define USBLINK_ST_ERROR       0x08  /* link reset or refused; see usblinkSockRecv's result */
#define USBLINK_ST_CONNECTING  0x10
#define USBLINK_ST_OPEN        0x20

/* usblinkSockRecv flags */
#define USBLINK_RECV_PEEK      0x01

/*
 * Exported to user mode (syscalls) and to kernel modules. All return < 0
 * (USBLINK_ERR_*) on error. Buffers from user mode must be user memory.
 */
int usblinkStart(int mode, unsigned int bcd_device);
int usblinkStop(void);
int usblinkGetStatus(UsbLinkStatus *out);

/* 1 once the PC app has said it relays connections (FRAME_BRIDGE). */
int usblinkIsBridgeUp(void);
/*
 * Opens a TCP connection through the PC app. `ip` is in network byte order,
 * `port` in host order. Blocks up to timeout_us (0 = 10 s). Returns a handle (> 0).
 */
int usblinkSockOpen(unsigned int ip, unsigned int port, unsigned int timeout_us);
/* Non-blocking: bytes accepted (maybe fewer than len), or USBLINK_ERR_AGAIN. */
int usblinkSockSend(int handle, const void *buf, int len);
/* Non-blocking: bytes read, 0 at end of stream, or USBLINK_ERR_AGAIN. */
int usblinkSockRecv(int handle, void *buf, int len, int flags);
int usblinkSockClose(int handle);
/* USBLINK_ST_* bits, or < 0 for a bad handle. */
int usblinkSockState(int handle);
/* Waits until any of `bits` (USBLINK_ST_*) is set or timeout_us passes. Returns the state bits. */
int usblinkSockWait(int handle, int bits, unsigned int timeout_us);

#ifdef __cplusplus
}
#endif

#endif
