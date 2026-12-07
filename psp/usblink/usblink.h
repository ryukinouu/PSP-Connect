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

#define USBLINK_MODE_PLAIN     0
#define USBLINK_MODE_WCID      1

#define USBLINK_CTRL_LOG_SIZE  16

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
} UsbLinkStatus;

/* Exported to user mode (syscalls). All return < 0 on error. */
int usblinkStart(int mode, unsigned int bcd_device);
int usblinkStop(void);
int usblinkGetStatus(UsbLinkStatus *out);

#ifdef __cplusplus
}
#endif

#endif
