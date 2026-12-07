/*
 * PSP-Connect USB Test (EBOOT).
 *
 * Loads usblink.prx, starts the USB link and shows what happens, so the
 * PC tool (pspconnect-usbtest.exe) can measure the link. Also writes a log to
 * usbtest_log.txt next to the EBOOT.
 *
 * SPDX-License-Identifier: GPL-3.0-or-later
 */
#include <pspkernel.h>
#include <pspdebug.h>
#include <pspdisplay.h>
#include <pspctrl.h>
#include <pspusb.h>
#include <stdio.h>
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
	LOG("attach=%d detach=%d speed=%d hello=%d\r\n", st->attach_count, st->detach_count, st->speed, st->hello_done);
	LOG("rx_bytes=%u tx_bytes=%u rx_frames=%u tx_frames=%u echo=%u bad=%u\r\n", st->rx_bytes, st->tx_bytes,
	    st->rx_frames, st->tx_frames, st->echo_frames, st->bad_frames);
	LOG("last_rx=%d last_tx=%d last_error=0x%08X at %s\r\n", st->last_rx_retcode, st->last_tx_retcode,
	    st->last_error, st->last_error_where);
	LOG("ctrl_total=%u ctrl_sent_done=%d ctrl_sent_retcode=%d\r\n", st->ctrl_total, st->ctrl_sent_done,
	    st->ctrl_sent_retcode);
	unsigned int count = st->ctrl_total < USBLINK_CTRL_LOG_SIZE ? st->ctrl_total : USBLINK_CTRL_LOG_SIZE;
	for (unsigned int i = 0; i < count; i++) {
		const UsbLinkCtrlEntry *e = &st->ctrl[(st->ctrl_total - count + i) % USBLINK_CTRL_LOG_SIZE];
		LOG("ctrl %02X %02X %04X %04X %04X a1=%08X a2=%08X res=%d %s\r\n", e->bmRequestType, e->bRequest,
		    e->wValue, e->wIndex, e->wLength, e->arg1, e->arg2, e->result, ctrl_meaning(e));
	}
#undef LOG
	sceIoClose(fd);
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
	printf("\nControl requests seen: %u  (responses done %d, rc %d)    \n", st->ctrl_total, st->ctrl_sent_done,
	       st->ctrl_sent_retcode);

	unsigned int count = st->ctrl_total < 10 ? st->ctrl_total : 10;
	for (unsigned int i = 0; i < 10; i++) {
		if (i < count) {
			const UsbLinkCtrlEntry *e = &st->ctrl[(st->ctrl_total - count + i) % USBLINK_CTRL_LOG_SIZE];
			printf(" %02X %02X %04X %04X %04X %-28s\n", e->bmRequestType, e->bRequest, e->wValue, e->wIndex,
			       e->wLength, ctrl_meaning(e));
		} else {
			printf("%-66s\n", "");
		}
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
		if (!running && mod >= 0 && (pressed & (PSP_CTRL_CROSS | PSP_CTRL_CIRCLE))) {
			int mode = (pressed & PSP_CTRL_CIRCLE) ? USBLINK_MODE_WCID : USBLINK_MODE_PLAIN;
			start_ret = usblinkStart(mode, 0x0100);
			running = 1;
			pspDebugScreenClear();
		}

		if (running) {
			st.size = sizeof(st);
			usblinkGetStatus(&st);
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
