/*
 * usblink.prx: PSP-Connect USB link kernel module.
 *
 * USB device driver (driver.c), link thread and frame parser (here), and
 * stream channels for PSP programs (chan.c).
 *
 * The link thread keeps one receive request pending at all times and sends
 * whenever there is something to send: replies to the PC's requests (staged
 * in g_ctl) and channel frames (OPEN, DATA, CREDIT, CLOSE).
 *
 * SPDX-License-Identifier: GPL-3.0-or-later
 */
#include <pspkernel.h>
#include <pspsdk.h>
#include <pspusb.h>
#include <psploadcore.h>
#include <string.h>

#include "internal.h"

PSP_MODULE_INFO("PSPConnectUSBLink", PSP_MODULE_KERNEL, 0, 2);

#define RX_SIZE   8192
#define TX_CAP    16384
#define CTL_CAP   32768
/* Stop receiving while this much is still waiting to be sent: replies to one
   receive buffer always fit in the rest. */
#define CTL_RX_LIMIT (CTL_CAP - 2 * RX_SIZE)
#define PBUF_SIZE (USBLINK_FRAME_HDR + USBLINK_MAX_FRAME + RX_SIZE)

SceUID g_ev = -1;
UsbLinkStatus g_st;

static SceUID g_thid = -1;
static SceUID g_auto_thid = -1;
static volatile int g_stop = 0;
static volatile int g_auto_stop = 0;
static int g_started = 0;
static int g_bus_started = 0; /* we started the USB bus driver (it was not running) */
static int g_registered = 0;

static unsigned char g_rx[RX_SIZE] __attribute__((aligned(64)));
static unsigned char g_tx[TX_CAP + 64] __attribute__((aligned(64)));
static unsigned char g_ctl[CTL_CAP];
static unsigned char g_pbuf[PBUF_SIZE];
static int g_ctl_len = 0;
static int g_plen = 0;
static int g_rx_busy = 0;
static int g_tx_busy = 0;

static const char BUILD_ID[] = "usblink " __DATE__ " " __TIME__;

/* Disconnected time when the PSP connects again with another set of interfaces. */
#define REENUMERATE_US    300000
/* How long the auto start waits for PSP-Projector to bring USB up. */
#define PROJECTOR_WAIT_MS 20000
/* How long it waits for PSP-Projector's plugin to be loaded at all. */
#define PROJECTOR_GRACE_MS 1500

/* Records a USB call made while starting or stopping (shown by the test app and the PC app). */
static void step(const char *what, int ret)
{
	if (g_st.step_count < USBLINK_STEP_LOG_SIZE) {
		UsbLinkStep *s = &g_st.steps[g_st.step_count];
		strncpy(s->what, what, sizeof(s->what) - 1);
		s->what[sizeof(s->what) - 1] = '\0';
		s->ret = ret;
	}
	g_st.step_count++;
}

void note_error(const char *where, int code)
{
	g_st.last_error = code;
	strncpy(g_st.last_error_where, where, sizeof(g_st.last_error_where) - 1);
	g_st.last_error_where[sizeof(g_st.last_error_where) - 1] = '\0';
}

/*
 * Wait until one of `want` is set. Returns 0 and the bits that were set (which
 * are cleared), -1 if asked to stop, -2 if the USB host detached.
 */
static int wait_events(unsigned int want, unsigned int *got)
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
		bits &= want;
		if (bits) {
			sceKernelClearEventFlag(g_ev, ~bits);
			*got = bits;
			return 0;
		}
	}
	return -1;
}

/* Stage a reply for the PC. Returns -1 if there is no room (the reply is dropped). */
static int tx_frame(unsigned char type, unsigned char chan, const void *payload, int len)
{
	if (len > USBLINK_MAX_FRAME || g_ctl_len + USBLINK_FRAME_HDR + len > CTL_CAP) {
		g_st.bad_frames++;
		return -1;
	}
	unsigned char *p = &g_ctl[g_ctl_len];
	p[0] = type;
	p[1] = chan;
	p[2] = (unsigned char)(len & 0xFF);
	p[3] = (unsigned char)(len >> 8);
	if (len > 0) {
		memcpy(p + USBLINK_FRAME_HDR, payload, len);
	}
	g_ctl_len += USBLINK_FRAME_HDR + len;
	g_st.tx_frames++;
	return 0;
}

static void handle_frame(unsigned char type, unsigned char chan, const unsigned char *payload, int len)
{
	g_st.rx_frames++;

	switch (type) {
	case FRAME_HELLO: {
		/* A new PC session: it knows none of our channels. */
		chan_reset_all();
		g_st.session++;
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
		tx_frame(FRAME_HELLO | FRAME_REPLY, chan, &r, sizeof(r));
		break;
	}
	case FRAME_ECHO:
		g_st.echo_frames++;
		tx_frame(FRAME_ECHO | FRAME_REPLY, chan, payload, len);
		break;

	case FRAME_BRIDGE:
		chan_set_bridge(len >= 1 && payload[0] != 0);
		tx_frame(FRAME_BRIDGE | FRAME_REPLY, chan, NULL, 0);
		break;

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
		tx_frame(FRAME_STATS | FRAME_REPLY, chan, &r, sizeof(r));
		break;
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
		tx_frame(FRAME_CTRL_LOG | FRAME_REPLY, chan, buf, 8 + count * sizeof(CtrlLogEntryWire));
		break;
	}
	case FRAME_OPEN | FRAME_REPLY:
	case FRAME_DATA:
	case FRAME_CLOSE:
	case FRAME_CLOSE | FRAME_REPLY:
		chan_on_frame(type, chan, payload, len);
		break;
	default:
		g_st.bad_frames++;
		break;
	}
}

/* Append received bytes to the parse buffer and handle every complete frame. */
static void rx_process(const unsigned char *data, int len)
{
	if (g_plen + len > PBUF_SIZE) {
		/* Cannot happen with a well-behaved peer; resynchronise. */
		g_st.bad_frames++;
		g_plen = 0;
		return;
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
			return;
		}
		if (g_plen - pos < USBLINK_FRAME_HDR + flen) {
			break;
		}
		handle_frame(g_pbuf[pos], g_pbuf[pos + 1], &g_pbuf[pos + USBLINK_FRAME_HDR], flen);
		pos += USBLINK_FRAME_HDR + flen;
	}
	if (pos > 0) {
		memmove(g_pbuf, &g_pbuf[pos], g_plen - pos);
		g_plen -= pos;
	}
}

/* Start a send if none is running and there is something to send. Returns < 0 on a USB error. */
static int tx_pump(void)
{
	if (g_tx_busy) {
		return 0;
	}
	int len = 0;
	if (g_ctl_len > 0) {
		/* The stream may be split anywhere: frames can span USB transfers. */
		len = g_ctl_len < TX_CAP ? g_ctl_len : TX_CAP;
		memcpy(g_tx, g_ctl, len);
		memmove(g_ctl, g_ctl + len, g_ctl_len - len);
		g_ctl_len -= len;
	}
	len = chan_fill_tx(g_tx, len, TX_CAP);
	if (len == 0) {
		return 0;
	}
	/* Never send a multiple of 64 bytes: the PC must see a short packet. */
	if ((len % 64) == 0) {
		g_tx[len++] = 0x00;
	}
	int ret = drv_send_start(g_tx, len);
	if (ret < 0) {
		note_error("ReqSend", ret);
		return ret;
	}
	g_tx_busy = 1;
	return 0;
}

/* Start a receive if none is running and replies have room. Returns < 0 on a USB error. */
static int rx_pump(void)
{
	if (g_rx_busy || g_ctl_len > CTL_RX_LIMIT) {
		return 0;
	}
	int ret = drv_recv_start(g_rx, RX_SIZE);
	if (ret < 0) {
		note_error("ReqRecv", ret);
		return ret;
	}
	g_rx_busy = 1;
	return 0;
}

/* Cancel outstanding requests and wait (bounded) for their callbacks before reusing them. */
static void drain_requests(void)
{
	if (!g_rx_busy && !g_tx_busy) {
		return;
	}
	drv_cancel_all();
	for (int i = 0; i < 10 && (g_rx_busy || g_tx_busy); i++) {
		SceUInt timeout = 50000;
		u32 bits = 0;
		if (sceKernelWaitEventFlag(g_ev, EV_RX_DONE | EV_TX_DONE, PSP_EVENT_WAITOR, &bits, &timeout) >= 0) {
			sceKernelClearEventFlag(g_ev, ~(bits & (EV_RX_DONE | EV_TX_DONE)));
			if (bits & EV_RX_DONE) {
				g_rx_busy = 0;
			}
			if (bits & EV_TX_DONE) {
				g_tx_busy = 0;
			}
		}
	}
	g_rx_busy = 0;
	g_tx_busy = 0;
}

/* One connection with the PC, from attach until detach or stop. */
static void run_session(void)
{
	g_plen = 0;
	g_ctl_len = 0;
	g_rx_busy = 0;
	g_tx_busy = 0;
	g_st.hello_done = 0;
	g_st.session++;
	chan_reset_all();

	int errors = 0;
	while (!g_stop) {
		if (rx_pump() < 0 || tx_pump() < 0) {
			/* A request could not be queued: the bus is probably going away. */
			if (++errors > 20 || (sceUsbGetState() & PSP_USB_CONNECTION_ESTABLISHED) == 0) {
				break;
			}
			sceKernelDelayThread(50000);
			continue;
		}
		errors = 0;

		unsigned int bits = 0;
		if (wait_events(EV_RX_DONE | EV_TX_DONE | EV_KICK, &bits) < 0) {
			break;
		}
		if (bits & EV_TX_DONE) {
			g_tx_busy = 0;
			int sent = 0;
			int retcode = drv_send_result(&sent);
			g_st.last_tx_retcode = retcode;
			if (retcode == -3) { /* cancelled: bus reset or detach */
				break;
			}
			if (retcode == 0) {
				g_st.tx_bytes += sent;
			}
		}
		if (bits & EV_RX_DONE) {
			g_rx_busy = 0;
			int got = 0;
			int retcode = drv_recv_result(&got);
			g_st.last_rx_retcode = retcode;
			if (retcode == -3) {
				break;
			}
			if (retcode == 0 && got > 0 && got <= RX_SIZE) {
				g_st.rx_bytes += got;
				/* The receive buffer was invalidated before the transfer. */
				rx_process(g_rx, got);
			} else {
				sceKernelDelayThread(1000);
			}
		}
	}
	drain_requests();
	chan_reset_all();
	g_st.hello_done = 0;
}

static int link_thread(SceSize args, void *argp)
{
	while (!g_stop) {
		unsigned int bits = 0;
		if (wait_events(EV_ATTACH, &bits) < 0) {
			sceKernelClearEventFlag(g_ev, ~EV_DETACH);
			continue;
		}
		sceKernelClearEventFlag(g_ev, ~(EV_DETACH | EV_KICK));
		run_session();
	}
	return 0;
}

static void stop_thread(void)
{
	if (g_thid < 0) {
		return;
	}
	g_stop = 1;
	sceKernelSetEventFlag(g_ev, EV_STOP);
	drv_cancel_all();
	SceUInt timeout = 1000000;
	if (sceKernelWaitThreadEnd(g_thid, &timeout) < 0) {
		sceKernelTerminateThread(g_thid);
	}
	sceKernelDeleteThread(g_thid);
	g_thid = -1;
}

static void stop_usb(void)
{
	int was_shared = g_st.shared && g_started;
	if (g_started) {
		step("deact", sceUsbDeactivate(g_st.pid));
		g_started = 0;
		g_st.started = 0;
	}
	step("stop", sceUsbStop(USBLINK_DRIVER_NAME, 0, 0));
	if (g_bus_started) {
		sceUsbStop(PSP_USBBUS_DRIVERNAME, 0, 0);
		g_bus_started = 0;
	}
	if (was_shared) {
		/* PSP-Projector's function is still started: give it back its own device. */
		sceKernelDelayThread(REENUMERATE_US);
		step("act(ppj)", sceUsbActivate(USBLINK_PID_PROJECTOR));
	}
}

/*
 * Another plugin's USB function (PSP-Projector's) is up: start ours next to it
 * and connect again under the shared product ID, so the PC sees one device with
 * both interfaces. PSP-Projector notices a disconnect and carries on.
 */
static int join_usb(void)
{
	int ret = sceUsbStart(USBLINK_DRIVER_NAME, 0, 0);
	step("drv", ret);
	if (ret < 0) {
		/* The bus may refuse a new function while connected: disconnect first. */
		step("deact(ppj)", sceUsbDeactivate(USBLINK_PID_PROJECTOR));
		ret = sceUsbStart(USBLINK_DRIVER_NAME, 0, 0);
		step("drv", ret);
		if (ret < 0) {
			note_error("UsbStart(drv,shared)", ret);
			step("act(ppj)", sceUsbActivate(USBLINK_PID_PROJECTOR));
			return ret;
		}
	} else {
		step("deact(ppj)", sceUsbDeactivate(USBLINK_PID_PROJECTOR));
	}
	/* Long enough for the PC to see the device leave before it comes back. */
	sceKernelDelayThread(REENUMERATE_US);
	ret = sceUsbActivate(USBLINK_PID_SHARED);
	step("act", ret);
	if (ret < 0) {
		note_error("UsbActivate(shared)", ret);
		step("stop", sceUsbStop(USBLINK_DRIVER_NAME, 0, 0));
		step("act(ppj)", sceUsbActivate(USBLINK_PID_PROJECTOR));
		return ret;
	}
	return 0;
}

/*
 * Starts the link. Returns 0, or < 0 with nothing left running, so a caller may
 * simply try again later (inside a game the USB bus may not be ready yet).
 */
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

	unsigned int attempts = g_st.start_attempts;
	int auto_start = g_st.auto_start;
	int waited_ms = g_st.waited_ms;
	memset(&g_st, 0, sizeof(g_st));
	g_st.auto_start = auto_start;
	g_st.waited_ms = waited_ms;
	g_st.size = sizeof(g_st);
	g_st.version = USBLINK_PROTO_VERSION;
	g_st.mode = mode;
	g_st.bcd_device = bcd_device;
	g_st.start_attempts = attempts + 1;
	g_st.interface_number = -1;

	/* Someone else's USB function is up (PSP-Projector, normally): share the port. */
	int state = sceUsbGetState();
	step("state", state);
	g_st.shared = (state & PSP_USB_ACTIVATED) != 0;
	if (g_st.shared) {
		g_st.pid = USBLINK_PID_SHARED;
	} else {
		g_st.pid = mode == USBLINK_MODE_WCID ? USBLINK_PID_WCID : USBLINK_PID_PLAIN;
	}

	drv_configure(mode, bcd_device, g_st.shared);
	sceKernelClearEventFlag(g_ev, 0);
	g_stop = 0;

	g_thid = sceKernelCreateThread("usblink_thread", link_thread, 0x11, 0x2000, 0, NULL);
	if (g_thid < 0) {
		note_error("CreateThread", g_thid);
		int err = g_thid;
		g_thid = -1;
		return err;
	}
	sceKernelStartThread(g_thid, 0, NULL);

	int ret = sceUsbStart(PSP_USBBUS_DRIVERNAME, 0, 0);
	step("bus", ret);
	if (ret >= 0) {
		g_bus_started = 1;
	} else {
		/* Already started by someone else (for example USB charging) is fine. */
		note_error("UsbStart(bus)", ret);
	}
	if (g_st.shared) {
		ret = join_usb();
		if (ret < 0) {
			stop_thread();
			if (g_bus_started) {
				sceUsbStop(PSP_USBBUS_DRIVERNAME, 0, 0);
				g_bus_started = 0;
			}
			return ret;
		}
		g_started = 1;
		g_st.started = 1;
		return 0;
	}
	ret = sceUsbStart(USBLINK_DRIVER_NAME, 0, 0);
	step("drv", ret);
	if (ret < 0) {
		note_error("UsbStart(drv)", ret);
		stop_thread();
		stop_usb();
		return ret;
	}
	ret = sceUsbActivate(g_st.pid);
	step("act", ret);
	if (ret < 0) {
		note_error("UsbActivate", ret);
		stop_thread();
		stop_usb();
		return ret;
	}
	g_started = 1;
	g_st.started = 1;
	return 0;
}

static int link_stop(void)
{
	stop_thread();
	stop_usb();
	chan_reset_all(); /* wakes programs waiting on channels */
	return 0;
}

/*
 * Started with the argument "auto" (by the PSP-Connect game plugin): keep
 * trying to start the link in WCID mode until it works. Inside a game the
 * USB bus may be busy or not ready yet while the game is still loading.
 */
static int auto_thread(SceSize args, void *argp)
{
	SceUInt delay = 250000;
	/*
	 * PSP-Projector only starts its USB function on a bus nobody else has
	 * started, and never tries to share. If it is loaded, let it go first and
	 * join it (see link_start); it brings USB up as soon as the game loads.
	 */
	int waited = 0;
	while (!g_auto_stop && waited < PROJECTOR_WAIT_MS) {
		int loaded = sceKernelFindModuleByName(USBLINK_PROJECTOR_MODULE) != NULL;
		/* Not loaded after a moment (it may come after us in PLUGINS.TXT): not installed. */
		if (!loaded && waited >= PROJECTOR_GRACE_MS) {
			break;
		}
		if (loaded && (sceUsbGetState() & PSP_USB_ACTIVATED)) {
			break;
		}
		sceKernelDelayThread(250000);
		waited += 250;
		g_st.waited_ms = waited;
	}
	while (!g_auto_stop) {
		if (link_start(USBLINK_MODE_WCID, 0x0100) == 0) {
			break;
		}
		sceKernelDelayThread(delay);
		if (delay < 4000000) {
			delay *= 2;
		}
	}
	return 0;
}

static void start_auto(void)
{
	g_auto_stop = 0;
	g_auto_thid = sceKernelCreateThread("usblink_auto", auto_thread, 0x20, 0x1000, 0, NULL);
	if (g_auto_thid < 0) {
		note_error("CreateThread(auto)", g_auto_thid);
		return;
	}
	sceKernelStartThread(g_auto_thid, 0, NULL);
}

static void stop_auto(void)
{
	if (g_auto_thid < 0) {
		return;
	}
	g_auto_stop = 1;
	SceUInt timeout = 5000000;
	if (sceKernelWaitThreadEnd(g_auto_thid, &timeout) < 0) {
		sceKernelTerminateThread(g_auto_thid);
	}
	sceKernelDeleteThread(g_auto_thid);
	g_auto_thid = -1;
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
	int ret = chan_init();
	if (ret < 0) {
		note_error("chan_init", ret);
		return 0;
	}
	ret = drv_register();
	if (ret < 0) {
		note_error("UsbbdRegister", ret);
		return 0;
	}
	g_registered = 1;
	if (args >= 4 && argp != NULL && memcmp(argp, "auto", 4) == 0) {
		g_st.auto_start = 1;
		start_auto();
	}
	return 0;
}

int module_stop(SceSize args, void *argp)
{
	stop_auto();
	link_stop();
	if (g_registered) {
		drv_unregister();
		g_registered = 0;
	}
	chan_fini();
	if (g_ev >= 0) {
		sceKernelDeleteEventFlag(g_ev);
		g_ev = -1;
	}
	return 0;
}
