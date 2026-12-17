/*
 * PSP-Connect USB Test (EBOOT).
 *
 * Loads usblink.prx, starts the USB link and shows what happens, so the
 * PC tool (pspconnect-usbtest.exe) can measure the link. Once the PC tool
 * relays connections, runs the stream channel tests. Also writes a log to
 * usbtest_log.txt next to the EBOOT.
 *
 * SPDX-License-Identifier: GPL-3.0-or-later
 */
#include <pspkernel.h>
#include <pspdebug.h>
#include <pspdisplay.h>
#include <pspctrl.h>
#include <pspusb.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <kubridge.h>
#include "usblink.h"

PSP_MODULE_INFO("PSPConnectUSBTest", PSP_MODULE_USER, 0, 1);
PSP_MAIN_THREAD_ATTR(PSP_THREAD_ATTR_USER | PSP_THREAD_ATTR_VFPU);
PSP_HEAP_SIZE_KB(1024);

#define printf pspDebugScreenPrintf

static volatile int g_quit = 0;
static char g_dir[256];
static char g_log_path[300];

/* Stream test results (see run_stream_tests) */
static volatile int g_test_state = 0; /* 0 idle, 1 running, 2 done */
static volatile int g_test_failed = 0;
static char g_results[1800];
static int g_results_len = 0;

static int exit_callback(int arg1, int arg2, void *common)
{
	g_quit = 1;
	return 0;
}

static int callback_thread(SceSize args, void *argp)
{
	int cbid = sceKernelCreateCallback("Exit Callback", exit_callback, NULL);
	sceKernelRegisterExitCallback(cbid);
	sceKernelSleepThreadCB();
	return 0;
}

static void setup_callbacks(void)
{
	int thid = sceKernelCreateThread("update_thread", callback_thread, 0x11, 0xFA0, 0, 0);
	if (thid >= 0) {
		sceKernelStartThread(thid, 0, 0);
	}
}

/* "Next to PSP-Projector" (SQUARE): its plugin, loaded before usblink starts. */
static SceUID g_ppj_mod = 0;
static int g_ppj_wait_ms = -1;

static SceUID load_projector(void)
{
	SceUID mod = kuKernelLoadModule("ms0:/SEPLUGINS/psp-projector.prx", 0, NULL);
	if (mod < 0) {
		return mod;
	}
	int status = 0;
	int ret = sceKernelStartModule(mod, 0, NULL, &status, NULL);
	if (ret < 0) {
		return ret;
	}
	/* It brings USB up from its own thread; wait for that, as the game plugin does. */
	g_ppj_wait_ms = 0;
	while (g_ppj_wait_ms < 10000 && !(sceUsbGetState() & PSP_USB_ACTIVATED)) {
		sceKernelDelayThread(100000);
		g_ppj_wait_ms += 100;
	}
	return mod;
}

static void format_steps(const UsbLinkStatus *st, char *out, int cap)
{
	int len = 0;
	unsigned int n = st->step_count < USBLINK_STEP_LOG_SIZE ? st->step_count : USBLINK_STEP_LOG_SIZE;
	out[0] = '\0';
	for (unsigned int i = 0; i < n && len < cap - 1; i++) {
		int r = snprintf(out + len, cap - len, "%s=%X ", st->steps[i].what, st->steps[i].ret);
		if (r < 0) {
			break;
		}
		len += r;
	}
}

static SceUID load_usblink(void)
{
	char path[300];
	snprintf(path, sizeof(path), "%susblink.prx", g_dir);
	SceUID mod = kuKernelLoadModule(path, 0, NULL);
	if (mod < 0) {
		return mod;
	}
	int status = 0;
	int ret = sceKernelStartModule(mod, 0, NULL, &status, NULL);
	return ret < 0 ? ret : mod;
}

static const char *usb_state_text(int state)
{
	if (state & PSP_USB_CONNECTION_ESTABLISHED) {
		return "connected to PC (configured)";
	}
	if (state & PSP_USB_CABLE_CONNECTED) {
		return "cable connected, waiting for PC";
	}
	if (state & PSP_USB_ACTIVATED) {
		return "active, no cable";
	}
	return "inactive";
}

static const char *ctrl_meaning(const UsbLinkCtrlEntry *e)
{
	if (e->bmRequestType == 0x80 && e->bRequest == 6) {
		switch (e->wValue >> 8) {
		case 1: return "GET_DESCRIPTOR device";
		case 2: return "GET_DESCRIPTOR config";
		case 3: return (e->wValue & 0xFF) == 0xEE ? "GET_DESCRIPTOR MS OS string" : "GET_DESCRIPTOR string";
		case 6: return "GET_DESCRIPTOR qualifier";
		case 0x0F: return "GET_DESCRIPTOR BOS";
		}
		return "GET_DESCRIPTOR other";
	}
	if (e->bmRequestType == 0x00 && e->bRequest == 9) return "SET_CONFIGURATION";
	if (e->bmRequestType == 0x00 && e->bRequest == 5) return "SET_ADDRESS";
	if ((e->bmRequestType & 0x60) == 0x40) return "vendor request";
	if ((e->bmRequestType & 0x60) == 0x20) return "class request";
	return "";
}

static void write_log(const UsbLinkStatus *st, SceUID mod, int start_ret)
{
	SceUID fd = sceIoOpen(g_log_path, PSP_O_WRONLY | PSP_O_CREAT | PSP_O_TRUNC, 0777);
	if (fd < 0) {
		return;
	}
	char line[200];
	int n;
#define LOG(...) do { n = snprintf(line, sizeof(line), __VA_ARGS__); sceIoWrite(fd, line, n); } while (0)
	LOG("PSP-Connect USB test log\r\n");
	LOG("module=0x%08X start=0x%08X\r\n", mod, start_ret);
	LOG("mode=%d pid=0x%04X bcd=0x%04X usb_state=0x%03X (%s)\r\n", st->mode, st->pid, st->bcd_device,
	    st->usb_state, usb_state_text(st->usb_state));
	LOG("psp-projector module=0x%08X waited=%d ms; shared=%d interface=%d raw=%08X %08X %08X\r\n",
	    g_ppj_mod, g_ppj_wait_ms, st->shared, st->interface_number, st->interface_raw[0], st->interface_raw[1],
	    st->interface_raw[2]);
	{
		char steps[300];
		format_steps(st, steps, sizeof(steps));
		LOG("steps (%u): %.170s\r\n", st->step_count, steps);
	}
	LOG("attach=%d detach=%d speed=%d hello=%d\r\n", st->attach_count, st->detach_count, st->speed, st->hello_done);
	LOG("rx_bytes=%u tx_bytes=%u rx_frames=%u tx_frames=%u echo=%u bad=%u\r\n", st->rx_bytes, st->tx_bytes,
	    st->rx_frames, st->tx_frames, st->echo_frames, st->bad_frames);
	LOG("last_rx=%d last_tx=%d last_error=0x%08X at %s\r\n", st->last_rx_retcode, st->last_tx_retcode,
	    st->last_error, st->last_error_where);
	LOG("ctrl_total=%u ctrl_sent_done=%d ctrl_sent_retcode=%d\r\n", st->ctrl_total, st->ctrl_sent_done,
	    st->ctrl_sent_retcode);
	LOG("bridge=%d session=%d channels_open=%d opens=%u open_fails=%u ch_rx=%u ch_tx=%u ch_dropped=%u\r\n",
	    st->bridge_up, st->session, st->channels_open, st->opens, st->open_fails, st->ch_rx_bytes,
	    st->ch_tx_bytes, st->ch_dropped);
	unsigned int count = st->ctrl_total < USBLINK_CTRL_LOG_SIZE ? st->ctrl_total : USBLINK_CTRL_LOG_SIZE;
	for (unsigned int i = 0; i < count; i++) {
		const UsbLinkCtrlEntry *e = &st->ctrl[(st->ctrl_total - count + i) % USBLINK_CTRL_LOG_SIZE];
		LOG("ctrl %02X %02X %04X %04X %04X a1=%08X a2=%08X res=%d %s\r\n", e->bmRequestType, e->bRequest,
		    e->wValue, e->wIndex, e->wLength, e->arg1, e->arg2, e->result, ctrl_meaning(e));
	}
	if (g_test_state == 2) {
		LOG("--- stream tests\r\n");
		sceIoWrite(fd, g_results, g_results_len);
	}
#undef LOG
	sceIoClose(fd);
}

/* ---- stream channel tests (Phase 1) -------------------------------------------
 * The PC tool runs a small TCP server on 127.0.0.1:TEST_PORT and relays our
 * channels to it. First byte on a connection picks the service:
 *   'E' echo everything back
 *   'C' read u32 n, send n pattern bytes, then close
 *   'R' text report from us; the PC tool prints it
 */
#define TEST_PORT     27399
#define TEST_IP       0x0100007Fu /* 127.0.0.1, network byte order */
#define CHUNK         4096

static void result(const char *fmt, ...)
{
	va_list ap;
	va_start(ap, fmt);
	int n = vsnprintf(g_results + g_results_len, sizeof(g_results) - g_results_len, fmt, ap);
	va_end(ap);
	if (n > 0) {
		g_results_len += n;
		if (g_results_len >= (int)sizeof(g_results)) {
			g_results_len = sizeof(g_results) - 1;
		}
	}
}

static SceUInt64 now_us(void)
{
	return sceKernelGetSystemTimeWide();
}

static unsigned char pattern(int stream, unsigned int pos)
{
	return (unsigned char)(pos * 7 + (pos >> 9) + stream * 31 + 1);
}

static int send_all(int h, const void *buf, int len, unsigned int timeout_us)
{
	const unsigned char *p = buf;
	int done = 0;
	SceUInt64 deadline = now_us() + timeout_us;
	while (done < len) {
		int r = usblinkSockSend(h, p + done, len - done);
		if (r > 0) {
			done += r;
			continue;
		}
		if (r != USBLINK_ERR_AGAIN) {
			return r;
		}
		if (now_us() > deadline) {
			return USBLINK_ERR_TIMEOUT;
		}
		usblinkSockWait(h, USBLINK_ST_WRITABLE | USBLINK_ST_ERROR, 100000);
	}
	return done;
}

/* Reads exactly len bytes unless the stream ends first. Returns bytes read or < 0. */
static int recv_all(int h, void *buf, int len, unsigned int timeout_us)
{
	unsigned char *p = buf;
	int done = 0;
	SceUInt64 deadline = now_us() + timeout_us;
	while (done < len) {
		int r = usblinkSockRecv(h, p + done, len - done, 0);
		if (r > 0) {
			done += r;
			continue;
		}
		if (r == 0) {
			break;
		}
		if (r != USBLINK_ERR_AGAIN) {
			return r;
		}
		if (now_us() > deadline) {
			return USBLINK_ERR_TIMEOUT;
		}
		usblinkSockWait(h, USBLINK_ST_READABLE | USBLINK_ST_ERROR, 100000);
	}
	return done;
}

static int open_service(char service)
{
	int h = usblinkSockOpen(TEST_IP, TEST_PORT, 5000000);
	if (h < 0) {
		return h;
	}
	int r = send_all(h, &service, 1, 2000000);
	if (r < 0) {
		usblinkSockClose(h);
		return r;
	}
	return h;
}

#define CHECK(cond, ...) do { if (!(cond)) { result(__VA_ARGS__); g_test_failed = 1; goto out; } } while (0)

/* n channels echo `bytes` each, sending and receiving interleaved. Returns microseconds or < 0. */
static int echo_streams(int n, int bytes, const char *name)
{
	int h[8];
	unsigned int sent[8], got[8];
	unsigned char buf[CHUNK];
	int opened = 0;
	int ret = -1;
	for (; opened < n; opened++) {
		h[opened] = open_service('E');
		CHECK(h[opened] > 0, "%s: open %d failed 0x%08X\n", name, opened, h[opened]);
		sent[opened] = got[opened] = 0;
	}
	SceUInt64 start = now_us();
	SceUInt64 deadline = start + 30000000;
	int busy = 1;
	while (busy) {
		busy = 0;
		int idle = 1;
		for (int i = 0; i < n; i++) {
			if (sent[i] < (unsigned int)bytes) {
				busy = 1;
				int len = bytes - sent[i] < CHUNK ? bytes - sent[i] : CHUNK;
				for (int k = 0; k < len; k++) {
					buf[k] = pattern(i, sent[i] + k);
				}
				int r = usblinkSockSend(h[i], buf, len);
				CHECK(r > 0 || r == USBLINK_ERR_AGAIN, "%s: send on %d failed 0x%08X\n", name, i, r);
				if (r > 0) {
					sent[i] += r;
					idle = 0;
				}
			}
			if (got[i] < (unsigned int)bytes) {
				busy = 1;
				int r = usblinkSockRecv(h[i], buf, sizeof(buf), 0);
				CHECK(r > 0 || r == USBLINK_ERR_AGAIN, "%s: recv on %d failed 0x%08X at %u\n", name, i, r, got[i]);
				if (r > 0) {
					for (int k = 0; k < r; k++) {
						CHECK(buf[k] == pattern(i, got[i] + k), "%s: wrong byte on %d at %u\n", name, i,
						      got[i] + k);
					}
					got[i] += r;
					idle = 0;
				}
			}
		}
		CHECK(now_us() < deadline, "%s: timed out (sent %u, got %u)\n", name, sent[0], got[0]);
		if (busy && idle) {
			usblinkSockWait(h[0], USBLINK_ST_READABLE | USBLINK_ST_ERROR, 2000);
		}
	}
	ret = (int)(now_us() - start);
out:
	for (int i = 0; i < opened; i++) {
		usblinkSockClose(h[i]);
	}
	return ret;
}

static int cmp_int(const void *a, const void *b)
{
	return *(const int *)a - *(const int *)b;
}

static void run_stream_tests(void)
{
	g_results_len = 0;
	g_results[0] = '\0';
	g_test_failed = 0;
	int h = -1;
	int many[USBLINK_MAX_CHANNELS];
	int many_open = 0;
	unsigned char buf[CHUNK];

	/* 1. four channels at once, 64 KB each way, checked byte by byte */
	int us = echo_streams(4, 64 * 1024, "4x64K");
	CHECK(us > 0, "4 channels: FAIL\n");
	result("4 channels x 64 KB echo: OK, %d ms\n", us / 1000);

	/* 2. one channel, 1 MB each way */
	us = echo_streams(1, 1024 * 1024, "1M");
	CHECK(us > 0, "throughput: FAIL\n");
	result("1 MB echo: OK, %d.%02d MB/s each way\n", (int)(1048576LL * 1000000 / us / 1000000),
	       (int)((1048576LL * 1000000 / us / 10000) % 100));

	/* 3. latency: 32-byte round trips through the PC's TCP stack */
	{
		static int t[200];
		h = open_service('E');
		CHECK(h > 0, "latency: open failed 0x%08X\n", h);
		for (int i = 0; i < 200; i++) {
			for (int k = 0; k < 32; k++) {
				buf[k] = pattern(i, k);
			}
			SceUInt64 t0 = now_us();
			int r = send_all(h, buf, 32, 2000000);
			CHECK(r == 32, "latency: send failed 0x%08X\n", r);
			r = recv_all(h, buf + 64, 32, 2000000);
			CHECK(r == 32 && memcmp(buf, buf + 64, 32) == 0, "latency: bad echo 0x%08X\n", r);
			t[i] = (int)(now_us() - t0);
		}
		qsort(t, 200, sizeof(int), cmp_int);
		result("Round trip PSP->PC TCP->PSP: median %d us, p99 %d us, max %d us\n", t[100], t[197], t[199]);
		usblinkSockClose(h);
		h = -1;
	}

	/* 4. connecting to a closed port must fail cleanly */
	{
		int r = usblinkSockOpen(TEST_IP, 1, 5000000);
		CHECK(r < 0, "refused: open to port 1 unexpectedly worked\n");
		if (r > 0) {
			usblinkSockClose(r);
		}
		CHECK(r != USBLINK_ERR_TIMEOUT, "refused: timed out instead of failing\n");
		result("Closed port: OK (error %d)\n", r);
	}

	/* 5. the server sends 10000 bytes and closes: all bytes, then end of stream */
	{
		h = open_service('C');
		CHECK(h > 0, "server close: open failed 0x%08X\n", h);
		unsigned int n = 10000;
		CHECK(send_all(h, &n, 4, 2000000) == 4, "server close: send failed\n");
		unsigned int total = 0;
		SceUInt64 deadline = now_us() + 5000000;
		for (;;) {
			int r = usblinkSockRecv(h, buf, sizeof(buf), 0);
			if (r > 0) {
				for (int k = 0; k < r; k++) {
					CHECK(buf[k] == pattern(0, total + k), "server close: wrong byte at %u\n", total + k);
				}
				total += r;
				continue;
			}
			if (r == 0) {
				break;
			}
			CHECK(r == USBLINK_ERR_AGAIN, "server close: recv error 0x%08X\n", r);
			CHECK(now_us() < deadline, "server close: timed out at %u bytes\n", total);
			usblinkSockWait(h, USBLINK_ST_READABLE | USBLINK_ST_ERROR, 100000);
		}
		CHECK(total == n, "server close: got %u of %u bytes\n", total, n);
		CHECK(usblinkSockState(h) & USBLINK_ST_PEER_CLOSED, "server close: state not closed\n");
		usblinkSockClose(h);
		h = -1;
		result("Server closes after 10000 bytes: OK\n");
	}

	/* 6. all channels at once, twice: ids must come back after closing */
	for (int round = 0; round < 2; round++) {
		for (many_open = 0; many_open < 20; many_open++) {
			many[many_open] = open_service('E');
			CHECK(many[many_open] > 0, "20 channels: open %d (round %d) failed 0x%08X\n", many_open, round,
			      many[many_open]);
		}
		for (int i = 0; i < many_open; i++) {
			unsigned char m[8];
			for (int k = 0; k < 8; k++) {
				m[k] = pattern(i, k);
			}
			CHECK(send_all(many[i], m, 8, 2000000) == 8, "20 channels: send %d failed\n", i);
		}
		for (int i = 0; i < many_open; i++) {
			unsigned char m[8];
			CHECK(recv_all(many[i], m, 8, 3000000) == 8 && m[7] == pattern(i, 7), "20 channels: echo %d bad\n", i);
		}
		for (int i = 0; i < many_open; i++) {
			usblinkSockClose(many[i]);
		}
		many_open = 0;
		/* Closed channels are free once the PC confirms. */
		UsbLinkStatus st;
		SceUInt64 deadline = now_us() + 2000000;
		do {
			sceKernelDelayThread(10000);
			st.size = sizeof(st);
			usblinkGetStatus(&st);
		} while (st.channels_open != 0 && now_us() < deadline);
		CHECK(st.channels_open == 0, "20 channels: %d still open after closing\n", st.channels_open);
	}
	result("20 channels at once, twice: OK\n");

out:
	if (h > 0) {
		usblinkSockClose(h);
	}
	for (int i = 0; i < many_open; i++) {
		usblinkSockClose(many[i]);
	}
	{
		UsbLinkStatus st;
		st.size = sizeof(st);
		usblinkGetStatus(&st);
		result("Channel counters: opens %u, failed %u, rx %u B, tx %u B, dropped %u B\n", st.opens,
		       st.open_fails, st.ch_rx_bytes, st.ch_tx_bytes, st.ch_dropped);
	}
	result("STREAM TESTS: %s\n", g_test_failed ? "FAIL" : "PASS");

	/* Send the results to the PC tool for its report. */
	int r = open_service('R');
	if (r > 0) {
		send_all(r, g_results, g_results_len, 3000000);
		usblinkSockClose(r);
	}
}

static int test_thread(SceSize args, void *argp)
{
	run_stream_tests();
	g_test_state = 2;
	return 0;
}

static void start_stream_tests(void)
{
	g_test_state = 1;
	SceUID th = sceKernelCreateThread("stream_tests", test_thread, 0x30, 0x8000, PSP_THREAD_ATTR_USER, NULL);
	if (th < 0) {
		g_test_state = 0;
		return;
	}
	sceKernelStartThread(th, 0, NULL);
}

static void draw(const UsbLinkStatus *st, SceUID mod, int start_ret, int running)
{
	pspDebugScreenSetXY(0, 0);
	pspDebugScreenSetTextColor(0xFFFFFF);
	printf("PSP-Connect USB Test (protocol v%d)\n", USBLINK_PROTO_VERSION);
	printf("------------------------------------------------------------\n");
	if (mod < 0) {
		pspDebugScreenSetTextColor(0x4040FF);
		printf("Could not load usblink.prx: 0x%08X\n", mod);
		printf("Make sure usblink.prx is next to EBOOT.PBP.\n\n");
		pspDebugScreenSetTextColor(0xFFFFFF);
	}
	if (!running) {
		printf("Connect the USB cable to your PC, then press:\n");
		printf("  X      start (normal)\n");
		printf("  O      start (Windows auto-driver experiment)\n");
		printf("  SQUARE start next to PSP-Projector (loads its plugin)\n");
		printf("  START  quit\n\n");
		printf("Then run pspconnect-usbtest.exe on the PC.\n");
		return;
	}

	printf("Mode: %-6s  USB id 054C:%04X  bcdDevice %04X        \n",
	       st->mode == USBLINK_MODE_WCID ? "auto" : "normal", st->pid, st->bcd_device);
	if (start_ret < 0) {
		pspDebugScreenSetTextColor(0x4040FF);
		printf("Start failed: 0x%08X at %s          \n", start_ret, st->last_error_where);
		pspDebugScreenSetTextColor(0xFFFFFF);
	}
	if (g_ppj_mod != 0 || st->shared) {
		char steps[300];
		format_steps(st, steps, sizeof(steps));
		printf("PSP-Projector: %s 0x%08X, waited %d ms; shared %s, interface %d     \n",
		       g_ppj_mod < 0 ? "load failed" : "loaded", g_ppj_mod, g_ppj_wait_ms, st->shared ? "yes" : "no",
		       st->interface_number);
		printf("%-.130s\n", steps);
	}
	printf("USB: %-40s\n", usb_state_text(st->usb_state));
	printf("PC driver: %-50s\n", st->attach_count == 0
	       ? (st->usb_state & PSP_USB_CABLE_CONNECTED ? "not loaded yet (PC tool can install it)" : "-")
	       : (st->speed == 2 ? "loaded (high speed)" : "loaded (full speed)"));
	printf("PC tool: %-30s\n", st->hello_done ? "connected" : "waiting");
	printf("Attach %d  Detach %d                    \n", st->attach_count, st->detach_count);
	printf("RX %u bytes / %u frames   TX %u bytes / %u frames      \n", st->rx_bytes, st->rx_frames,
	       st->tx_bytes, st->tx_frames);
	printf("Echoes %u   Bad frames %u                        \n", st->echo_frames, st->bad_frames);
	printf("Last error: 0x%08X %-24s\n", st->last_error, st->last_error_where);
	printf("Relay: %-4s  channels open %-3d  opens %u  stream rx %u B tx %u B     \n",
	       st->bridge_up ? "up" : "down", st->channels_open, st->opens, st->ch_rx_bytes, st->ch_tx_bytes);
	printf("\nControl requests seen: %u  (responses done %d, rc %d)    \n", st->ctrl_total, st->ctrl_sent_done,
	       st->ctrl_sent_retcode);

	unsigned int count = st->ctrl_total < 4 ? st->ctrl_total : 4;
	for (unsigned int i = 0; i < 4; i++) {
		if (i < count) {
			const UsbLinkCtrlEntry *e = &st->ctrl[(st->ctrl_total - count + i) % USBLINK_CTRL_LOG_SIZE];
			printf(" %02X %02X %04X %04X %04X %-28s\n", e->bmRequestType, e->bRequest, e->wValue, e->wIndex,
			       e->wLength, ctrl_meaning(e));
		} else {
			printf("%-66s\n", "");
		}
	}
	printf("\n");
	if (g_test_state == 0) {
		printf("Stream tests: waiting for the PC tool to relay connections   \n");
	} else if (g_test_state == 1) {
		printf("Stream tests: running...                                     \n");
	} else {
		pspDebugScreenSetTextColor(g_test_failed ? 0x4040FF : 0x40FF40);
		printf("Stream tests: %s   (TRIANGLE: run again)                     \n", g_test_failed ? "FAIL" : "PASS");
		pspDebugScreenSetTextColor(0xFFFFFF);
		printf("%s", g_results);
	}
	printf("\nSTART: stop and quit     Log: usbtest_log.txt\n");
}

int main(int argc, char *argv[])
{
	setup_callbacks();
	pspDebugScreenInit();
	sceCtrlSetSamplingCycle(0);
	sceCtrlSetSamplingMode(PSP_CTRL_MODE_DIGITAL);

	/* Directory of this EBOOT, e.g. "ms0:/PSP/GAME/PSPConnectUSBTest/" */
	strncpy(g_dir, argc > 0 ? argv[0] : "ms0:/PSP/GAME/PSPConnectUSBTest/EBOOT.PBP", sizeof(g_dir) - 1);
	char *slash = strrchr(g_dir, '/');
	if (slash) {
		slash[1] = '\0';
	}
	snprintf(g_log_path, sizeof(g_log_path), "%susbtest_log.txt", g_dir);

	SceUID mod = load_usblink();
	int running = 0;
	int start_ret = 0;
	unsigned int prev_buttons = 0;
	unsigned int frame = 0;
	int test_session = -1;
	UsbLinkStatus st;
	memset(&st, 0, sizeof(st));

	while (!g_quit) {
		SceCtrlData pad;
		sceCtrlReadBufferPositive(&pad, 1);
		unsigned int pressed = pad.Buttons & ~prev_buttons;
		prev_buttons = pad.Buttons;

		if (pressed & PSP_CTRL_START) {
			break;
		}
		if (!running && mod >= 0 && (pressed & (PSP_CTRL_CROSS | PSP_CTRL_CIRCLE | PSP_CTRL_SQUARE))) {
			int mode = (pressed & PSP_CTRL_CROSS) ? USBLINK_MODE_PLAIN : USBLINK_MODE_WCID;
			if (pressed & PSP_CTRL_SQUARE) {
				pspDebugScreenClear();
				printf("Loading PSP-Projector's plugin and waiting for its USB...\n");
				g_ppj_mod = load_projector();
			}
			start_ret = usblinkStart(mode, 0x0100);
			running = 1;
			pspDebugScreenClear();
		}

		if (running) {
			st.size = sizeof(st);
			usblinkGetStatus(&st);
			/* Once per PC tool run (each HELLO starts a new session), and on TRIANGLE. */
			if (st.bridge_up && g_test_state != 1 &&
			    (st.session != test_session || (pressed & PSP_CTRL_TRIANGLE))) {
				test_session = st.session;
				pspDebugScreenClear();
				start_stream_tests();
			}
			if ((frame % 60) == 0) {
				write_log(&st, mod, start_ret);
			}
		}
		draw(&st, mod, start_ret, running);
		frame++;
		sceDisplayWaitVblankStart();
		sceDisplayWaitVblankStart();
	}

	if (running) {
		usblinkGetStatus(&st);
		write_log(&st, mod, start_ret);
		usblinkStop();
	}
	sceKernelExitGame();
	return 0;
}
