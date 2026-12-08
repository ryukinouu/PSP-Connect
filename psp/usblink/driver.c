/*
 * USB device driver for the PSP's USB bus (sceUsbbd*).
 *
 * Exposes one vendor-specific interface with two bulk endpoints:
 *   0x81 bulk IN  (PSP -> PC)
 *   0x02 bulk OUT (PC -> PSP)
 *
 * Structure follows PSPLink's usbhostfs driver (BSD licensed, pspdev/psplinkusb).
 *
 * SPDX-License-Identifier: GPL-3.0-or-later
 */
#include <pspkernel.h>
#include <pspsdk.h>
#include <pspusb.h>
#include <pspusbbus.h>
#include <string.h>

#include "internal.h"

/* ---- descriptors ------------------------------------------------------- */

static struct DeviceDescriptor devdesc_hi = {
	.bLength = 18, .bDescriptorType = 0x01, .bcdUSB = 0x200,
	.bDeviceClass = 0, .bDeviceSubClass = 0, .bDeviceProtocol = 0,
	.bMaxPacketSize = 64, .idVendor = 0, .idProduct = 0, .bcdDevice = 0x100,
	.iManufacturer = 0, .iProduct = 0, .iSerialNumber = 0, .bNumConfigurations = 1
};

static struct ConfigDescriptor confdesc_hi = {
	.bLength = 9, .bDescriptorType = 2, .wTotalLength = (9 + 9 + 2 * 7),
	.bNumInterfaces = 1, .bConfigurationValue = 1, .iConfiguration = 0,
	.bmAttributes = 0xC0, .bMaxPower = 0
};

static struct InterfaceDescriptor interdesc_hi = {
	.bLength = 9, .bDescriptorType = 4, .bInterfaceNumber = 0, .bAlternateSetting = 0,
	.bNumEndpoints = 2, .bInterfaceClass = 0xFF, .bInterfaceSubClass = 0x00,
	.bInterfaceProtocol = 0x00, .iInterface = 1
};

static struct EndpointDescriptor endpdesc_hi[2] = {
	{ .bLength = 7, .bDescriptorType = 5, .bEndpointAddress = 0x81, .bmAttributes = 2, .wMaxPacketSize = 512, .bInterval = 0 },
	{ .bLength = 7, .bDescriptorType = 5, .bEndpointAddress = 0x02, .bmAttributes = 2, .wMaxPacketSize = 512, .bInterval = 0 },
};

static struct DeviceDescriptor devdesc_full = {
	.bLength = 18, .bDescriptorType = 0x01, .bcdUSB = 0x200,
	.bDeviceClass = 0, .bDeviceSubClass = 0, .bDeviceProtocol = 0,
	.bMaxPacketSize = 64, .idVendor = 0, .idProduct = 0, .bcdDevice = 0x100,
	.iManufacturer = 0, .iProduct = 0, .iSerialNumber = 0, .bNumConfigurations = 1
};

static struct ConfigDescriptor confdesc_full = {
	.bLength = 9, .bDescriptorType = 2, .wTotalLength = (9 + 9 + 2 * 7),
	.bNumInterfaces = 1, .bConfigurationValue = 1, .iConfiguration = 0,
	.bmAttributes = 0xC0, .bMaxPower = 0
};

static struct InterfaceDescriptor interdesc_full = {
	.bLength = 9, .bDescriptorType = 4, .bInterfaceNumber = 0, .bAlternateSetting = 0,
	.bNumEndpoints = 2, .bInterfaceClass = 0xFF, .bInterfaceSubClass = 0x00,
	.bInterfaceProtocol = 0x00, .iInterface = 1
};

static struct EndpointDescriptor endpdesc_full[2] = {
	{ .bLength = 7, .bDescriptorType = 5, .bEndpointAddress = 0x81, .bmAttributes = 2, .wMaxPacketSize = 64, .bInterval = 0 },
	{ .bLength = 7, .bDescriptorType = 5, .bEndpointAddress = 0x02, .bmAttributes = 2, .wMaxPacketSize = 64, .bInterval = 0 },
};

/* Default string descriptor: "PSP-Connect" (UTF-16LE). */
static unsigned char str_name[] __attribute__((aligned(16))) = {
	2 + 2 * 11, 0x03,
	'P', 0, 'S', 0, 'P', 0, '-', 0, 'C', 0, 'o', 0, 'n', 0, 'n', 0, 'e', 0, 'c', 0, 't', 0
};

/*
 * Microsoft OS 1.0 descriptors (WCID experiment).
 * If Windows reads string 0xEE and gets "MSFT100" + vendor code, it then asks
 * for the Extended Compat ID descriptor with a vendor request; answering
 * "WINUSB" makes Windows bind its built-in WinUSB driver with no install.
 */
#define WCID_VENDOR_CODE 0x50

static unsigned char ms_os_string[64] __attribute__((aligned(64))) = {
	0x12, 0x03,
	'M', 0, 'S', 0, 'F', 0, 'T', 0, '1', 0, '0', 0, '0', 0,
	WCID_VENDOR_CODE, 0x00
};

static unsigned char ms_compat_id[64] __attribute__((aligned(64))) = {
	/* header: dwLength=40, bcdVersion=0x0100, wIndex=4, bCount=1, 7 reserved */
	0x28, 0x00, 0x00, 0x00, 0x00, 0x01, 0x04, 0x00, 0x01, 0, 0, 0, 0, 0, 0, 0,
	/* function: first interface 0, reserved 1, compatibleID "WINUSB", subCompatibleID 0, 6 reserved */
	0x00, 0x01, 'W', 'I', 'N', 'U', 'S', 'B', 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
};

/*
 * Shared with PSP-Projector (two interfaces): WinUSB for both, so each PC app
 * can open its own interface without a driver install.
 */
static unsigned char ms_compat_id_shared[64] __attribute__((aligned(64))) = {
	/* header: dwLength=64, bcdVersion=0x0100, wIndex=4, bCount=2, 7 reserved */
	0x40, 0x00, 0x00, 0x00, 0x00, 0x01, 0x04, 0x00, 0x02, 0, 0, 0, 0, 0, 0, 0,
	0x00, 0x01, 'W', 'I', 'N', 'U', 'S', 'B', 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
	0x01, 0x01, 'W', 'I', 'N', 'U', 'S', 'B', 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
};

/*
 * Shared mode: Microsoft OS Extended Properties, asked per interface, give each
 * interface a DeviceInterfaceGUID. WinUSB on one interface of a composite device
 * can only be opened through such a GUID. PSP-Projector's app looks for its own.
 */
#define GUID_PSPCONNECT "{3C7A1D58-6E2B-4F94-8B0D-7E5C9A1F2B64}"
#define GUID_PROJECTOR  "{49D89562-EFF4-4CE7-8B19-5002D9D91B00}"

static unsigned char ms_ext_prop[192] __attribute__((aligned(64)));

static void put32(unsigned char *p, unsigned int v)
{
	p[0] = v & 0xFF;
	p[1] = (v >> 8) & 0xFF;
	p[2] = (v >> 16) & 0xFF;
	p[3] = (v >> 24) & 0xFF;
}

/* ASCII to UTF-16LE with the terminating zero; returns the byte count. */
static int put_utf16(unsigned char *p, const char *s)
{
	int n = 0;
	do {
		p[n++] = (unsigned char)*s;
		p[n++] = 0;
	} while (*s++);
	return n;
}

/* One REG_SZ property, DeviceInterfaceGUID = guid. Returns the descriptor's length. */
static int build_ext_prop(const char *guid)
{
	unsigned char *p = ms_ext_prop;
	memset(ms_ext_prop, 0, sizeof(ms_ext_prop));
	/* header: dwLength (below), bcdVersion 1.00, wIndex 5, wCount 1 */
	p[4] = 0x00; p[5] = 0x01; p[6] = 0x05; p[7] = 0x00; p[8] = 0x01; p[9] = 0x00;
	unsigned char *sec = p + 10;
	put32(sec + 4, 1);                                  /* REG_SZ */
	int name_len = put_utf16(sec + 10, "DeviceInterfaceGUID");
	sec[8] = name_len & 0xFF;
	sec[9] = name_len >> 8;
	int data_len = put_utf16(sec + 10 + name_len + 4, guid);
	put32(sec + 10 + name_len, data_len);
	int sec_len = 10 + name_len + 4 + data_len;
	put32(sec, sec_len);
	put32(p, 10 + sec_len);
	return 10 + sec_len;
}

/* ---- driver state ------------------------------------------------------ */

static struct UsbEndpoint g_endp[3] = {
	{ 0, 0, 0 },
	{ 1, 0, 0 },
	{ 2, 0, 0 },
};

static struct UsbInterface g_intp = { 0xFFFFFFFF, 0, 1 };

static struct UsbData g_usbdata[2];

static struct UsbdDeviceReq g_rx_req;
static struct UsbdDeviceReq g_tx_req;
static struct UsbdDeviceReq g_ctrl_req;

static int g_mode = USBLINK_MODE_PLAIN;
static int g_shared = 0;

extern struct UsbDriver g_driver;

/* ---- control requests -------------------------------------------------- */

static int ctrl_done(struct UsbdDeviceReq *req, int arg2, int arg3)
{
	g_st.ctrl_sent_done++;
	g_st.ctrl_sent_retcode = req->retcode;
	return 0;
}

static int ctrl_send(void *data, int len, int wLength)
{
	if (len > wLength) {
		len = wLength;
	}
	sceKernelDcacheWritebackRange(data, (len + 63) & ~63);
	memset(&g_ctrl_req, 0, sizeof(g_ctrl_req));
	g_ctrl_req.endp = &g_endp[0];
	g_ctrl_req.data = data;
	g_ctrl_req.size = len;
	g_ctrl_req.func = ctrl_done;
	int ret = sceUsbbdReqSend(&g_ctrl_req);
	return ret < 0 ? ret : 1;
}

static int wcid_handle(struct DeviceRequest *req)
{
	/* GET_DESCRIPTOR(string 0xEE), in case the bus forwards it to us */
	if (req->bmRequestType == 0x80 && req->bRequest == 0x06 && req->wValue == 0x03EE) {
		return ctrl_send(ms_os_string, 0x12, req->wLength);
	}
	/* Vendor request for the Extended Compat ID descriptor */
	if ((req->bmRequestType == 0xC0 || req->bmRequestType == 0xC1) &&
	    req->bRequest == WCID_VENDOR_CODE && req->wIndex == 0x0004) {
		if (g_shared) {
			return ctrl_send(ms_compat_id_shared, 64, req->wLength);
		}
		return ctrl_send(ms_compat_id, 40, req->wLength);
	}
	/* Extended Properties for interface (wValue & 0xFF), shared mode only */
	if (g_shared && (req->bmRequestType == 0xC1 || req->bmRequestType == 0xC0) &&
	    req->bRequest == WCID_VENDOR_CODE && req->wIndex == 0x0005) {
		/* PSP-Projector's function was up first, so it is normally interface 0. */
		int ours = g_st.interface_number >= 0 ? g_st.interface_number : 1;
		int len = build_ext_prop((req->wValue & 0xFF) == ours ? GUID_PSPCONNECT : GUID_PROJECTOR);
		return ctrl_send(ms_ext_prop, len, req->wLength);
	}
	return 0;
}

static int cb_recvctl(int arg1, int arg2, struct DeviceRequest *req)
{
	int result = 0;
	if (g_mode == USBLINK_MODE_WCID || g_shared) {
		result = wcid_handle(req);
	}

	UsbLinkCtrlEntry *e = &g_st.ctrl[g_st.ctrl_total % USBLINK_CTRL_LOG_SIZE];
	e->bmRequestType = req->bmRequestType;
	e->bRequest = req->bRequest;
	e->wValue = req->wValue;
	e->wIndex = req->wIndex;
	e->wLength = req->wLength;
	e->arg1 = arg1;
	e->arg2 = arg2;
	e->result = result;
	g_st.ctrl_total++;

	return 0;
}

static int cb_func28(int arg1, int arg2, int arg3)
{
	return 0;
}

/* Called when the host sets our configuration. speed: 1 = full, 2 = high. */
static int cb_attach(int speed, void *arg2, void *arg3)
{
	/* The bus driver numbers the interfaces of all started drivers. */
	const int *intp = (const int *)&g_intp;
	g_st.interface_number = intp[0];
	g_st.interface_raw[0] = intp[0];
	g_st.interface_raw[1] = intp[1];
	g_st.interface_raw[2] = intp[2];
	g_st.speed = speed;
	g_st.attach_count++;
	sceKernelSetEventFlag(g_ev, EV_ATTACH);
	return 0;
}

static int cb_detach(int arg1, int arg2, int arg3)
{
	g_st.detach_count++;
	sceKernelSetEventFlag(g_ev, EV_DETACH);
	return 0;
}

/* ---- bulk transfers ---------------------------------------------------- */

static int rx_done(struct UsbdDeviceReq *req, int arg2, int arg3)
{
	sceKernelSetEventFlag(g_ev, EV_RX_DONE);
	return 0;
}

static int tx_done(struct UsbdDeviceReq *req, int arg2, int arg3)
{
	sceKernelSetEventFlag(g_ev, EV_TX_DONE);
	return 0;
}

int drv_recv_start(void *buf, int size)
{
	/* buf must be 64-byte aligned and size a multiple of 64 */
	sceKernelDcacheInvalidateRange(buf, size);
	memset(&g_rx_req, 0, sizeof(g_rx_req));
	g_rx_req.endp = &g_endp[2];
	g_rx_req.data = buf;
	g_rx_req.size = size;
	g_rx_req.func = rx_done;
	sceKernelClearEventFlag(g_ev, ~EV_RX_DONE);
	return sceUsbbdReqRecv(&g_rx_req);
}

int drv_recv_result(int *recvsize)
{
	*recvsize = g_rx_req.recvsize;
	return g_rx_req.retcode;
}

int drv_send_start(const void *buf, int size)
{
	sceKernelDcacheWritebackRange(buf, size);
	memset(&g_tx_req, 0, sizeof(g_tx_req));
	g_tx_req.endp = &g_endp[1];
	g_tx_req.data = (void *)buf;
	g_tx_req.size = size;
	g_tx_req.func = tx_done;
	sceKernelClearEventFlag(g_ev, ~EV_TX_DONE);
	return sceUsbbdReqSend(&g_tx_req);
}

int drv_send_result(int *sentsize)
{
	*sentsize = g_tx_req.recvsize;
	return g_tx_req.retcode;
}

void drv_cancel_all(void)
{
	sceUsbbdReqCancelAll(&g_endp[1]);
	sceUsbbdReqCancelAll(&g_endp[2]);
}

/* ---- driver start/stop (called by sceUsbStart/sceUsbStop) --------------- */

static void fill_usbdata(struct UsbData *d, struct DeviceDescriptor *dev, struct ConfigDescriptor *conf,
                         struct InterfaceDescriptor *inter, struct EndpointDescriptor *endp)
{
	memcpy(d->devdesc, dev, sizeof(*dev));
	d->config.pconfdesc = &d->confdesc;
	d->config.pinterfaces = &d->interfaces;
	d->config.pinterdesc = &d->interdesc;
	d->config.pendp = d->endp;
	memcpy(d->confdesc.desc, conf, sizeof(*conf));
	d->confdesc.pinterfaces = &d->interfaces;
	d->interfaces.pinterdesc[0] = &d->interdesc;
	d->interfaces.intcount = 1;
	memcpy(d->interdesc.desc, inter, sizeof(*inter));
	d->interdesc.pendp = d->endp;
	memcpy(d->endp[0].desc, &endp[0], sizeof(endp[0]));
	memcpy(d->endp[1].desc, &endp[1], sizeof(endp[1]));
}

static int cb_start(int size, void *args)
{
	memset(g_usbdata, 0, sizeof(g_usbdata));
	fill_usbdata(&g_usbdata[0], &devdesc_hi, &confdesc_hi, &interdesc_hi, endpdesc_hi);
	fill_usbdata(&g_usbdata[1], &devdesc_full, &confdesc_full, &interdesc_full, endpdesc_full);

	g_driver.devp_hi = g_usbdata[0].devdesc;
	g_driver.confp_hi = &g_usbdata[0].config;
	g_driver.devp = g_usbdata[1].devdesc;
	g_driver.confp = &g_usbdata[1].config;
	return 0;
}

static int cb_stop(int size, void *args)
{
	return 0;
}

struct UsbDriver g_driver = {
	USBLINK_DRIVER_NAME,
	3,              /* endpoints, including the default control endpoint */
	g_endp,
	&g_intp,
	NULL, NULL, NULL, NULL,
	(struct StringDescriptor *)str_name,
	cb_recvctl, cb_func28, cb_attach, cb_detach,
	0,
	cb_start,
	cb_stop,
	NULL
};

void drv_configure(int mode, unsigned int bcd_device, int shared)
{
	g_mode = mode;
	g_shared = shared;
	if (shared) {
		mode = USBLINK_MODE_WCID; /* answer the MS OS descriptor queries */
	}
	devdesc_hi.bcdDevice = bcd_device;
	devdesc_full.bcdDevice = bcd_device;
	/*
	 * Normal mode reports a fixed serial number ("PSP-Connect", string 1) so that
	 * Windows keeps one device instance, and its driver, across USB ports.
	 * The WCID experiment leaves it out because string 1 is the MS OS string there.
	 */
	devdesc_hi.iSerialNumber = (mode == USBLINK_MODE_WCID) ? 0 : 1;
	devdesc_full.iSerialNumber = devdesc_hi.iSerialNumber;
	g_driver.str = (struct StringDescriptor *)(mode == USBLINK_MODE_WCID ? ms_os_string : str_name);
}

int drv_register(void)
{
	return sceUsbbdRegister(&g_driver);
}

int drv_unregister(void)
{
	return sceUsbbdUnregister(&g_driver);
}
