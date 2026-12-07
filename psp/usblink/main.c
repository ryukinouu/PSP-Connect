/*
 * usblink.prx: PSP-Connect USB link kernel module.
 *
 * Phase 0/1 scope: USB device driver, link thread, frame parser,
 * HELLO / ECHO / STATS / CTRL_LOG requests from the PC.
 *
 * SPDX-License-Identifier: GPL-3.0-or-later
 */
#include <pspkernel.h>
#include <pspsdk.h>
#include <pspusb.h>
#include <string.h>

#include "internal.h"

PSP_MODULE_INFO("PSPConnectUSBLink", PSP_MODULE_KERNEL, 0, 1);

#define RX_SIZE   8192
#define TX_CAP    16384
#define PBUF_SIZE (USBLINK_FRAME_HDR + USBLINK_MAX_FRAME + RX_SIZE)

SceUID g_ev = -1;
UsbLinkStatus g_st;

static SceUID g_thid = -1;
static volatile int g_stop = 0;
static int g_started = 0;
static int g_registered = 0;

static unsigned char g_rx[RX_SIZE] __attribute__((aligned(64)));
static unsigned char g_tx[TX_CAP + 64] __attribute__((aligned(64)));
static unsigned char g_pbuf[PBUF_SIZE];
static int g_tx_len = 0;
static int g_plen = 0;

static const char BUILD_ID[] = "usblink " __DATE__ " " __TIME__;

void note_error(const char *where, int code)
{
	g_st.last_error = code;
	strncpy(g_st.last_error_where, where, sizeof(g_st.last_error_where) - 1);
	g_st.last_error_where[sizeof(g_st.last_error_where) - 1] = '\0';
}

/*
 * Wait until one of `want` is set. Returns 0 on success, -1 if asked to stop,
 * -2 if the USB host detached.
 */
static int wait_bits(unsigned int want)
{
	while (!g_stop) {
		SceUInt timeout = 200000;
		u32 bits = 0;
		int ret = sceKernelWaitEventFlag(g_ev, want | EV_DETACH | EV_STOP, PSP_EVENT_WAITOR, &bits, &timeout);
		if (ret < 0) {
			continue; /* timeout: re-check g_stop */
		}
		if (bits & EV_STOP) {
			return -1;
		}
		if (bits & EV_DETACH) {
			return -2;
		}
		if (bits & want) {
			sceKernelClearEventFlag(g_ev, ~(bits & want));
			return 0;
		}
	}
	return -1;
}

/* Send everything in g_tx. Returns < 0 if the session should end. */
static int tx_flush(void)
{
	if (g_tx_len == 0) {
		return 0;
	}
	/* Never send a multiple of 64 bytes: the PC must see a short packet. */
	if ((g_tx_len % 64) == 0) {
		g_tx[g_tx_len++] = 0x00;
	}

	int ret = drv_send_start(g_tx, g_tx_len);
	if (ret < 0) {
		note_error("ReqSend", ret);
		g_tx_len = 0;
		return ret;
	}
	ret = wait_bits(EV_TX_DONE);
	if (ret < 0) {
		drv_cancel_all();
		g_tx_len = 0;
		return ret;
	}
	int sent = 0;
	int retcode = drv_send_result(&sent);
	g_st.last_tx_retcode = retcode;
	if (retcode == 0) {
		g_st.tx_bytes += sent;
	}
	g_tx_len = 0;
	return retcode == -3 ? -2 : 0;
}

static int tx_frame(unsigned char type, unsigned char chan, const void *payload, int len)
{
	if (len > USBLINK_MAX_FRAME) {
		return -1;
	}
	if (g_tx_len + USBLINK_FRAME_HDR + len > TX_CAP) {
		int ret = tx_flush();
		if (ret < 0) {
			return ret;
		}
	}
	unsigned char *p = &g_tx[g_tx_len];
	p[0] = type;
	p[1] = chan;
	p[2] = (unsigned char)(len & 0xFF);
	p[3] = (unsigned char)(len >> 8);
	if (len > 0) {
		memcpy(p + USBLINK_FRAME_HDR, payload, len);
	}
	g_tx_len += USBLINK_FRAME_HDR + len;
	g_st.tx_frames++;
	return 0;
}

static int handle_frame(unsigned char type, unsigned char chan, const unsigned char *payload, int len)
{
	g_st.rx_frames++;

	switch (type) {
	case FRAME_HELLO: {
		HelloReply r;
		memset(&r, 0, sizeof(r));
		r.magic = USBLINK_MAGIC;
		r.proto_version = USBLINK_PROTO_VERSION;
		r.mode = (unsigned char)g_st.mode;
		r.speed = (unsigned char)g_st.speed;
		r.max_frame = USBLINK_MAX_FRAME;
		r.bcd_device = (unsigned short)g_st.bcd_device;
		strncpy(r.build, BUILD_ID, sizeof(r.build) - 1);
		g_st.hello_done = 1;
		return tx_frame(FRAME_HELLO | FRAME_REPLY, chan, &r, sizeof(r));
	}
	case FRAME_ECHO:
		g_st.echo_frames++;
		return tx_frame(FRAME_ECHO | FRAME_REPLY, chan, payload, len);

	case FRAME_STATS: {
		StatsReply r;
		r.rx_bytes = g_st.rx_bytes;
		r.tx_bytes = g_st.tx_bytes;
		r.rx_frames = g_st.rx_frames;
		r.tx_frames = g_st.tx_frames;
		r.echo_frames = g_st.echo_frames;
		r.bad_frames = g_st.bad_frames;
		r.attach_count = g_st.attach_count;
		r.detach_count = g_st.detach_count;
		r.last_rx_retcode = g_st.last_rx_retcode;
		r.last_tx_retcode = g_st.last_tx_retcode;
		r.last_error = g_st.last_error;
		return tx_frame(FRAME_STATS | FRAME_REPLY, chan, &r, sizeof(r));
	}
	case FRAME_CTRL_LOG: {
		unsigned char buf[8 + USBLINK_CTRL_LOG_SIZE * sizeof(CtrlLogEntryWire)];
		unsigned int total = g_st.ctrl_total;
		unsigned int count = total < USBLINK_CTRL_LOG_SIZE ? total : USBLINK_CTRL_LOG_SIZE;
		unsigned int first = total - count;
		memcpy(buf, &total, 4);
		memcpy(buf + 4, &count, 4);
		for (unsigned int i = 0; i < count; i++) {
			const UsbLinkCtrlEntry *e = &g_st.ctrl[(first + i) % USBLINK_CTRL_LOG_SIZE];
			CtrlLogEntryWire w;
			w.bmRequestType = e->bmRequestType;
			w.bRequest = e->bRequest;
			w.wValue = e->wValue;
			w.wIndex = e->wIndex;
			w.wLength = e->wLength;
			w.arg1 = e->arg1;
			w.arg2 = e->arg2;
			w.result = e->result;
			memcpy(buf + 8 + i * sizeof(w), &w, sizeof(w));
		}
		return tx_frame(FRAME_CTRL_LOG | FRAME_REPLY, chan, buf, 8 + count * sizeof(CtrlLogEntryWire));
	}
	default:
		g_st.bad_frames++;
		return 0;
	}
}

/* Append received bytes to the parse buffer and handle every complete frame. */
static int rx_process(const unsigned char *data, int len)
{
	if (g_plen + len > PBUF_SIZE) {
		/* Cannot happen with a well-behaved peer; resynchronise. */
		g_st.bad_frames++;
		g_plen = 0;
		return 0;
	}
	memcpy(&g_pbuf[g_plen], data, len);
	g_plen += len;

	int pos = 0;
	while (pos < g_plen) {
		if (g_pbuf[pos] == 0x00) { /* padding */
			pos++;
			continue;
		}
		if (g_plen - pos < USBLINK_FRAME_HDR) {
			break;
		}
		int flen = g_pbuf[pos + 2] | (g_pbuf[pos + 3] << 8);
		if (flen > USBLINK_MAX_FRAME) {
			g_st.bad_frames++;
			g_plen = 0;
			return 0;
		}
		if (g_plen - pos < USBLINK_FRAME_HDR + flen) {
			break;
		}
		int ret = handle_frame(g_pbuf[pos], g_pbuf[pos + 1], &g_pbuf[pos + USBLINK_FRAME_HDR], flen);
		pos += USBLINK_FRAME_HDR + flen;
		if (ret < 0) {
			g_plen = 0;
			return ret;
		}
	}
	if (pos > 0) {
		memmove(g_pbuf, &g_pbuf[pos], g_plen - pos);
		g_plen -= pos;
	}
	return 0;
}

/* One connection with the PC, from attach until detach or stop. */
static void run_session(void)
{
	g_plen = 0;
	g_tx_len = 0;
	g_st.hello_done = 0;

	while (!g_stop) {
		int ret = drv_recv_start(g_rx, RX_SIZE);
		if (ret < 0) {
			note_error("ReqRecv", ret);
			sceKernelDelayThread(50000);
			if ((sceUsbGetState() & PSP_USB_CONNECTION_ESTABLISHED) == 0) {
				return;
			}
			continue;
		}
		ret = wait_bits(EV_RX_DONE);
		if (ret < 0) {
			drv_cancel_all();
			return;
		}
		int got = 0;
		int retcode = drv_recv_result(&got);
		g_st.last_rx_retcode = retcode;
		if (retcode == -3) { /* cancelled: bus reset or detach */
			return;
		}
		if (retcode != 0 || got <= 0 || got > RX_SIZE) {
			sceKernelDelayThread(1000);
			continue;
		}
		g_st.rx_bytes += got;
		/* The receive buffer was invalidated before the transfer. */
		if (rx_process(g_rx, got) < 0 || tx_flush() < 0) {
			return;
		}
	}
}

static int link_thread(SceSize args, void *argp)
{
	while (!g_stop) {
		if (wait_bits(EV_ATTACH) < 0) {
			sceKernelClearEventFlag(g_ev, ~EV_DETACH);
			continue;
		}
		sceKernelClearEventFlag(g_ev, ~EV_DETACH);
		run_session();
	}
	return 0;
}

static int link_start(int mode, unsigned int bcd_device)
{
	if (g_started) {
		return 0;
	}
	if (!g_registered || g_ev < 0) {
		return -2; /* see last_error in the status */
	}
	if (mode != USBLINK_MODE_PLAIN && mode != USBLINK_MODE_WCID) {
		return -1;
	}
	if (bcd_device == 0 || bcd_device > 0xFFFF) {
		bcd_device = 0x0100;
	}

	memset(&g_st, 0, sizeof(g_st));
	g_st.size = sizeof(g_st);
	g_st.version = USBLINK_PROTO_VERSION;
	g_st.mode = mode;
	g_st.pid = mode == USBLINK_MODE_WCID ? USBLINK_PID_WCID : USBLINK_PID_PLAIN;
	g_st.bcd_device = bcd_device;

	drv_configure(mode, bcd_device);
	sceKernelClearEventFlag(g_ev, 0);
	g_stop = 0;

	g_thid = sceKernelCreateThread("usblink_thread", link_thread, 0x11, 0x2000, 0, NULL);
	if (g_thid < 0) {
		note_error("CreateThread", g_thid);
		return g_thid;
	}
	sceKernelStartThread(g_thid, 0, NULL);

	int ret = sceUsbStart(PSP_USBBUS_DRIVERNAME, 0, 0);
	if (ret < 0) {
		/* Already started by someone else is fine; anything else is recorded. */
		note_error("UsbStart(bus)", ret);
	}
	ret = sceUsbStart(USBLINK_DRIVER_NAME, 0, 0);
	if (ret < 0) {
		note_error("UsbStart(drv)", ret);
		return ret;
	}
	ret = sceUsbActivate(g_st.pid);
	if (ret < 0) {
		note_error("UsbActivate", ret);
		return ret;
	}
	g_started = 1;
	g_st.started = 1;
	return 0;
}

static int link_stop(void)
{
	if (g_thid >= 0) {
		g_stop = 1;
		sceKernelSetEventFlag(g_ev, EV_STOP);
		drv_cancel_all();
	}
	if (g_started) {
		sceUsbDeactivate(g_st.pid);
		sceUsbStop(USBLINK_DRIVER_NAME, 0, 0);
		sceUsbStop(PSP_USBBUS_DRIVERNAME, 0, 0);
		g_started = 0;
		g_st.started = 0;
	}
	if (g_thid >= 0) {
		SceUInt timeout = 1000000;
		if (sceKernelWaitThreadEnd(g_thid, &timeout) < 0) {
			sceKernelTerminateThread(g_thid);
		}
		sceKernelDeleteThread(g_thid);
		g_thid = -1;
	}
	return 0;
}

/* ---- syscall exports ---------------------------------------------------- */

int usblinkStart(int mode, unsigned int bcd_device)
{
	unsigned int k1 = pspSdkSetK1(0);
	int ret = link_start(mode, bcd_device);
	pspSdkSetK1(k1);
	return ret;
}

int usblinkStop(void)
{
	unsigned int k1 = pspSdkSetK1(0);
	int ret = link_stop();
	pspSdkSetK1(k1);
	return ret;
}

int usblinkGetStatus(UsbLinkStatus *out)
{
	unsigned int k1 = pspSdkSetK1(0);
	/* Called from user mode: the buffer must be user memory. */
	if (out == NULL || (k1 && (((unsigned int)out & 0x80000000) ||
	                           (((unsigned int)out + sizeof(*out)) & 0x80000000)))) {
		pspSdkSetK1(k1);
		return -1;
	}
	g_st.usb_state = sceUsbGetState();
	memcpy(out, &g_st, sizeof(g_st));
	pspSdkSetK1(k1);
	return 0;
}

/* ---- module entry -------------------------------------------------------- */

int module_start(SceSize args, void *argp)
{
	/* Always stay resident so callers can read the error through usblinkGetStatus. */
	memset(&g_st, 0, sizeof(g_st));
	g_ev = sceKernelCreateEventFlag("usblink_ev", PSP_EVENT_WAITMULTIPLE, 0, NULL);
	if (g_ev < 0) {
		note_error("CreateEventFlag", g_ev);
		return 0;
	}
	int ret = drv_register();
	if (ret < 0) {
		note_error("UsbbdRegister", ret);
		return 0;
	}
	g_registered = 1;
	return 0;
}

int module_stop(SceSize args, void *argp)
{
	link_stop();
	if (g_registered) {
		drv_unregister();
		g_registered = 0;
	}
	if (g_ev >= 0) {
		sceKernelDeleteEventFlag(g_ev);
		g_ev = -1;
	}
	return 0;
}
