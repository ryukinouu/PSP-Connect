/*
 * usblink internals shared between driver.c and main.c.
 * SPDX-License-Identifier: GPL-3.0-or-later
 */
#ifndef PSPCONNECT_USBLINK_INTERNAL_H
#define PSPCONNECT_USBLINK_INTERNAL_H

#include <pspkernel.h>
#include "usblink.h"

#define USBLINK_DRIVER_NAME "PSPConnectUSBLink"

/* Event flag bits */
#define EV_ATTACH   0x01
#define EV_DETACH   0x02
#define EV_RX_DONE  0x04
#define EV_TX_DONE  0x08
#define EV_STOP     0x10
#define EV_KICK     0x20   /* a channel has something to send */

extern SceUID g_ev;
extern UsbLinkStatus g_st;     /* live status, owned by the kernel module */

/* chan.c: stream channels */
int  chan_init(void);
void chan_fini(void);
/* Link thread: a stream frame arrived from the PC. */
void chan_on_frame(unsigned char type, unsigned char ch, const unsigned char *payload, int len);
/* Link thread: append pending channel frames to buf; returns the new length. */
int  chan_fill_tx(unsigned char *buf, int len, int cap);
/* Link thread: the PC session ended (detach, stop, or a new HELLO). */
void chan_reset_all(void);
void chan_set_bridge(int up);
/* Kicks the link thread. */
void link_kick(void);

/* driver.c */
int  drv_register(void);
int  drv_unregister(void);
void drv_configure(int mode, unsigned int bcd_device, int shared);
int  drv_recv_start(void *buf, int size);     /* bulk OUT (PC -> PSP) */
int  drv_recv_result(int *recvsize);          /* retcode of the finished recv */
int  drv_send_start(const void *buf, int size); /* bulk IN (PSP -> PC) */
int  drv_send_result(int *sentsize);
void drv_cancel_all(void);

void note_error(const char *where, int code);

#endif
