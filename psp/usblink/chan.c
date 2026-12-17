/*
 * usblink stream channels: TCP connections that PSP code opens through the
 * PC app (see docs/protocol.md, "Stream channels").
 *
 * Programs (aemu's modules, the test EBOOT) call the usblinkSock* functions;
 * the link thread in main.c moves the bytes. Everything shared between the two
 * is protected by g_lock. Program-facing calls never block except
 * usblinkSockOpen and usblinkSockWait.
 *
 * SPDX-License-Identifier: GPL-3.0-or-later
 */
#include <pspkernel.h>
#include <pspsdk.h>
#include <pspsysmem_kernel.h>
#include <string.h>

#include "internal.h"

#define CH_RX_SIZE      USBLINK_CH_WINDOW
#define CH_TX_SIZE      8192
#define CREDIT_BATCH    (USBLINK_CH_WINDOW / 4)
#define DEFAULT_OPEN_US 10000000
/* Waiters re-check at least this often: two threads waiting on one channel can
   clear each other's wake-up, so this bounds that delay. */
#define WAIT_SLICE_US   10000

enum { CH_FREE = 0, CH_CONNECTING, CH_OPEN, CH_CLOSING };

typedef struct Channel {
	int state;
	int gen;            /* handle = (gen << 8) | id */
	int session;        /* g_st.session when opened */
	int open_sent;
	int open_result;    /* 1 = waiting for the PC, 0 = connected, < 0 = USBLINK_ERR_* */
	int peer_closed;    /* the PC sent CLOSE: no more data will arrive */
	int peer_reason;
	int reset;          /* the PC session ended while this channel was in use */
	int close_pending;  /* send CLOSE once tx is drained */
	int close_reason;
	SceUID mem_uid;
	unsigned char *rx;  /* PC -> program */
	int rx_head, rx_len;
	unsigned char *tx;  /* program -> PC */
	int tx_head, tx_len;
	int credit;         /* bytes the program consumed, not yet reported to the PC */
	OpenRequest req;
} Channel;

static Channel g_ch[USBLINK_MAX_CHANNELS + 1]; /* index = channel id; 0 is unused */
static SceUID g_lock = -1;
static SceUID g_chev = -1;  /* bit (id - 1): something changed on channel id */
static int g_gen = 1;
static int g_next_id = 1;
static int g_rr = 1;

static void lock(void)   { sceKernelWaitSema(g_lock, 1, NULL); }
static void unlock(void) { sceKernelSignalSema(g_lock, 1); }

static unsigned int ch_bit(int id) { return 1u << (id - 1); }
static void signal_ch(int id)      { sceKernelSetEventFlag(g_chev, ch_bit(id)); }

void link_kick(void)
{
	if (g_ev >= 0) {
		sceKernelSetEventFlag(g_ev, EV_KICK);
	}
}

int chan_init(void)
{
	memset(g_ch, 0, sizeof(g_ch));
	g_lock = sceKernelCreateSema("usblink_chlock", 0, 1, 1, NULL);
	if (g_lock < 0) {
		return g_lock;
	}
	g_chev = sceKernelCreateEventFlag("usblink_chev", PSP_EVENT_WAITMULTIPLE, 0, NULL);
	return g_chev < 0 ? g_chev : 0;
}

void chan_fini(void)
{
	for (int id = 1; id <= USBLINK_MAX_CHANNELS; id++) {
		if (g_ch[id].mem_uid > 0) {
			sceKernelFreePartitionMemory(g_ch[id].mem_uid);
		}
	}
	memset(g_ch, 0, sizeof(g_ch));
	if (g_chev >= 0) {
		sceKernelDeleteEventFlag(g_chev);
		g_chev = -1;
	}
	if (g_lock >= 0) {
		sceKernelDeleteSema(g_lock);
		g_lock = -1;
	}
}

/* ---- rings ---------------------------------------------------------------- */

static void ring_put(unsigned char *ring, int size, int head, int *len, const unsigned char *src, int n)
{
	int tail = (head + *len) % size;
	int first = size - tail;
	if (first > n) {
		first = n;
	}
	memcpy(ring + tail, src, first);
	if (n > first) {
		memcpy(ring, src + first, n - first);
	}
	*len += n;
}

static void ring_get(const unsigned char *ring, int size, int *head, int *len, unsigned char *dst, int n,
                     int consume)
{
	int first = size - *head;
	if (first > n) {
		first = n;
	}
	memcpy(dst, ring + *head, first);
	if (n > first) {
		memcpy(dst + first, ring, n - first);
	}
	if (consume) {
		*head = (*head + n) % size;
		*len -= n;
		if (*len == 0) {
			*head = 0;
		}
	}
}

/* ---- channel table (call with the lock held) ------------------------------ */

static void free_channel(Channel *c)
{
	if (c->mem_uid > 0) {
		sceKernelFreePartitionMemory(c->mem_uid);
	}
	memset(c, 0, sizeof(*c));
	if (g_st.channels_open > 0) {
		g_st.channels_open--;
	}
}

static Channel *lookup(int handle)
{
	int id = handle & 0xFF;
	if (handle <= 0 || id < 1 || id > USBLINK_MAX_CHANNELS) {
		return NULL;
	}
	Channel *c = &g_ch[id];
	if (c->gen != (handle >> 8) || (c->state != CH_CONNECTING && c->state != CH_OPEN)) {
		return NULL;
	}
	return c;
}

static int alloc_channel(void)
{
	for (int k = 0; k < USBLINK_MAX_CHANNELS; k++) {
		int id = ((g_next_id - 1 + k) % USBLINK_MAX_CHANNELS) + 1;
		if (g_ch[id].state == CH_FREE) {
			g_next_id = (id % USBLINK_MAX_CHANNELS) + 1;
			return id;
		}
	}
	return 0;
}

/* The program is done with c (close, or a failed/abandoned open). */
static void begin_close(Channel *c, int reason)
{
	if (c->reset || c->session != g_st.session || (c->state == CH_CONNECTING && !c->open_sent)) {
		/* The PC never knew this channel, or has forgotten it already. */
		free_channel(c);
		return;
	}
	c->state = CH_CLOSING;
	c->close_pending = 1;
	c->close_reason = reason;
	c->rx_len = 0;
	c->rx_head = 0;
	c->credit = 0;
}

static int state_bits(const Channel *c)
{
	int bits = 0;
	if (c->state == CH_CONNECTING) {
		bits |= USBLINK_ST_CONNECTING;
	}
	if (c->state == CH_OPEN) {
		bits |= USBLINK_ST_OPEN;
	}
	if (c->rx_len > 0 || c->peer_closed) {
		bits |= USBLINK_ST_READABLE;
	}
	if (c->state == CH_OPEN && !c->peer_closed && !c->reset && c->tx_len < CH_TX_SIZE) {
		bits |= USBLINK_ST_WRITABLE;
	}
	if (c->peer_closed) {
		bits |= USBLINK_ST_PEER_CLOSED;
	}
	if (c->reset || (c->peer_closed && c->peer_reason < 0)) {
		bits |= USBLINK_ST_ERROR | USBLINK_ST_READABLE;
	}
	return bits;
}

/* ---- link thread side ------------------------------------------------------ */

static int read_i32(const unsigned char *p)
{
	return (int)(p[0] | (p[1] << 8) | (p[2] << 16) | ((unsigned int)p[3] << 24));
}

static void write_i32(unsigned char *p, int v)
{
	p[0] = (unsigned char)v;
	p[1] = (unsigned char)(v >> 8);
	p[2] = (unsigned char)(v >> 16);
	p[3] = (unsigned char)(v >> 24);
}

void chan_on_frame(unsigned char type, unsigned char id, const unsigned char *payload, int len)
{
	if (id < 1 || id > USBLINK_MAX_CHANNELS) {
		g_st.bad_frames++;
		return;
	}
	lock();
	Channel *c = &g_ch[id];
	switch (type) {
	case FRAME_OPEN | FRAME_REPLY:
		if (c->state == CH_CONNECTING && c->open_result == 1 && !c->reset) {
			int r = len >= 4 ? read_i32(payload) : USBLINK_ERR_INVAL;
			if (r == 0) {
				c->state = CH_OPEN;
			}
			c->open_result = r; /* on failure the opener frees the slot; the PC already forgot it */
			signal_ch(id);
		}
		break;
	case FRAME_DATA:
		if (c->state == CH_OPEN && !c->peer_closed && !c->reset && len > 0) {
			int n = len;
			int space = CH_RX_SIZE - c->rx_len;
			if (n > space) {
				g_st.ch_dropped += n - space;
				n = space;
			}
			ring_put(c->rx, CH_RX_SIZE, c->rx_head, &c->rx_len, payload, n);
			g_st.ch_rx_bytes += n;
			signal_ch(id);
		}
		break;
	case FRAME_CLOSE:
		if ((c->state == CH_OPEN || c->state == CH_CONNECTING) && !c->reset) {
			c->peer_closed = 1;
			c->peer_reason = len >= 4 ? read_i32(payload) : 0;
			signal_ch(id);
		}
		break;
	case FRAME_CLOSE | FRAME_REPLY:
		if (c->state == CH_CLOSING) {
			free_channel(c);
		}
		break;
	default:
		g_st.bad_frames++;
		break;
	}
	unlock();
}

static int put_hdr(unsigned char *p, unsigned char type, int id, int len)
{
	p[0] = type;
	p[1] = (unsigned char)id;
	p[2] = (unsigned char)(len & 0xFF);
	p[3] = (unsigned char)(len >> 8);
	g_st.tx_frames++;
	return USBLINK_FRAME_HDR + len;
}

int chan_fill_tx(unsigned char *buf, int len, int cap)
{
	lock();
	int progress = 1;
	while (progress && cap - len > USBLINK_FRAME_HDR + 8) {
		progress = 0;
		for (int k = 0; k < USBLINK_MAX_CHANNELS; k++) {
			int id = ((g_rr - 1 + k) % USBLINK_MAX_CHANNELS) + 1;
			Channel *c = &g_ch[id];
			if (c->state == CH_FREE || c->reset) {
				continue;
			}
			if (c->state == CH_CONNECTING && !c->open_sent) {
				if (cap - len < USBLINK_FRAME_HDR + (int)sizeof(OpenRequest)) {
					break;
				}
				memcpy(buf + len + USBLINK_FRAME_HDR, &c->req, sizeof(OpenRequest));
				len += put_hdr(buf + len, FRAME_OPEN, id, sizeof(OpenRequest));
				c->open_sent = 1;
				progress = 1;
			}
			if (c->state == CH_OPEN && c->credit > 0 && (c->credit >= CREDIT_BATCH || c->rx_len == 0)) {
				if (cap - len < USBLINK_FRAME_HDR + 4) {
					break;
				}
				write_i32(buf + len + USBLINK_FRAME_HDR, c->credit);
				len += put_hdr(buf + len, FRAME_CREDIT, id, 4);
				c->credit = 0;
				progress = 1;
			}
			if ((c->state == CH_OPEN || c->state == CH_CLOSING) && c->tx_len > 0) {
				int n = cap - len - USBLINK_FRAME_HDR;
				if (n <= 0) {
					break;
				}
				if (n > c->tx_len) {
					n = c->tx_len;
				}
				if (n > USBLINK_MAX_FRAME) {
					n = USBLINK_MAX_FRAME;
				}
				ring_get(c->tx, CH_TX_SIZE, &c->tx_head, &c->tx_len, buf + len + USBLINK_FRAME_HDR, n, 1);
				len += put_hdr(buf + len, FRAME_DATA, id, n);
				g_st.ch_tx_bytes += n;
				signal_ch(id); /* writable again */
				progress = 1;
			}
			if (c->state == CH_CLOSING && c->close_pending && c->tx_len == 0) {
				if (cap - len < USBLINK_FRAME_HDR + 4) {
					break;
				}
				write_i32(buf + len + USBLINK_FRAME_HDR, c->close_reason);
				len += put_hdr(buf + len, FRAME_CLOSE, id, 4);
				c->close_pending = 0;
				progress = 1;
			}
		}
		g_rr = (g_rr % USBLINK_MAX_CHANNELS) + 1;
	}
	unlock();
	return len;
}

void chan_reset_all(void)
{
	if (g_lock < 0) {
		return;
	}
	lock();
	g_st.bridge_up = 0;
	for (int id = 1; id <= USBLINK_MAX_CHANNELS; id++) {
		Channel *c = &g_ch[id];
		if (c->state == CH_FREE) {
			continue;
		}
		if (c->state == CH_CLOSING) {
			free_channel(c); /* nobody waits for it */
			continue;
		}
		c->reset = 1;
		if (c->state == CH_CONNECTING && c->open_result == 1) {
			c->open_result = USBLINK_ERR_RESET;
		}
		signal_ch(id);
	}
	unlock();
}

void chan_set_bridge(int up)
{
	g_st.bridge_up = up ? 1 : 0;
}

/* ---- exports ------------------------------------------------------------------ */

/* A user-mode caller (k1 != 0) may only pass user memory. */
static int user_range_bad(unsigned int k1, const void *p, int len)
{
	unsigned int a = (unsigned int)p;
	if (len < 0 || (len > 0 && p == NULL)) {
		return 1;
	}
	return k1 && ((a | (a + (unsigned int)len)) & 0x80000000);
}

/* Waits until `ready(handle)` is true or the deadline passes, in WAIT_SLICE_US steps. */
static void wait_channel(int id, unsigned int timeout_us, int (*ready)(int handle, void *arg), int handle,
                         void *arg)
{
	SceUInt64 start = sceKernelGetSystemTimeWide();
	for (;;) {
		sceKernelClearEventFlag(g_chev, ~ch_bit(id));
		if (ready(handle, arg)) {
			return;
		}
		SceUInt64 elapsed = sceKernelGetSystemTimeWide() - start;
		if (elapsed >= timeout_us) {
			return;
		}
		SceUInt slice = (SceUInt)(timeout_us - elapsed);
		if (slice > WAIT_SLICE_US) {
			slice = WAIT_SLICE_US;
		}
		sceKernelWaitEventFlag(g_chev, ch_bit(id), PSP_EVENT_WAITOR, NULL, &slice);
	}
}

static int open_done(int handle, void *arg)
{
	lock();
	Channel *c = lookup(handle);
	int done = c == NULL || c->open_result != 1;
	unlock();
	return done;
}

static int open_channel(unsigned int ip, unsigned int port, unsigned int timeout_us)
{
	if (port == 0 || port > 0xFFFF) {
		return USBLINK_ERR_INVAL;
	}
	if (timeout_us == 0) {
		timeout_us = DEFAULT_OPEN_US;
	}
	SceUInt64 start = sceKernelGetSystemTimeWide();
	/* The PC app may still be starting: wait for it within the timeout. */
	while (!g_st.bridge_up) {
		if (sceKernelGetSystemTimeWide() - start >= timeout_us) {
			return USBLINK_ERR_NOLINK;
		}
		sceKernelDelayThread(WAIT_SLICE_US);
	}

	lock();
	int id = alloc_channel();
	if (id == 0) {
		unlock();
		return USBLINK_ERR_BUSY;
	}
	SceUID uid = sceKernelAllocPartitionMemory(1, "usblink_ch", PSP_SMEM_Low, CH_RX_SIZE + CH_TX_SIZE, NULL);
	if (uid < 0) {
		unlock();
		return USBLINK_ERR_NOMEM;
	}
	Channel *c = &g_ch[id];
	memset(c, 0, sizeof(*c));
	c->mem_uid = uid;
	c->rx = (unsigned char *)sceKernelGetBlockHeadAddr(uid);
	c->tx = c->rx + CH_RX_SIZE;
	c->state = CH_CONNECTING;
	c->gen = g_gen;
	g_gen = g_gen >= 0x7FFF ? 1 : g_gen + 1;
	c->session = g_st.session;
	c->open_result = 1;
	c->req.proto = USBLINK_PROTO_TCP;
	c->req.port = (unsigned short)port;
	c->req.ip = ip;
	int handle = (c->gen << 8) | id;
	g_st.channels_open++;
	g_st.opens++;
	unlock();

	link_kick();
	SceUInt64 used = sceKernelGetSystemTimeWide() - start;
	wait_channel(id, used >= timeout_us ? 0 : (unsigned int)(timeout_us - used), open_done, handle, NULL);

	lock();
	c = lookup(handle);
	int result;
	if (c == NULL) {
		result = USBLINK_ERR_RESET;
	} else if (c->open_result == 0) {
		result = handle;
	} else if (c->open_result == 1) {
		result = USBLINK_ERR_TIMEOUT;
		begin_close(c, USBLINK_ERR_TIMEOUT); /* the PC may still connect: tell it to drop it */
		g_st.open_fails++;
	} else {
		result = c->open_result;
		free_channel(c); /* refused: the PC keeps nothing for it */
		g_st.open_fails++;
	}
	unlock();
	link_kick();
	return result;
}

int usblinkIsBridgeUp(void)
{
	return g_st.bridge_up;
}

int usblinkSockOpen(unsigned int ip, unsigned int port, unsigned int timeout_us)
{
	unsigned int k1 = pspSdkSetK1(0);
	int ret = g_lock < 0 ? USBLINK_ERR_NOLINK : open_channel(ip, port, timeout_us);
	pspSdkSetK1(k1);
	return ret;
}

int usblinkSockSend(int handle, const void *buf, int len)
{
	unsigned int k1 = pspSdkSetK1(0);
	int ret;
	if (user_range_bad(k1, buf, len)) {
		ret = USBLINK_ERR_INVAL;
	} else if (len == 0) {
		ret = 0;
	} else {
		lock();
		Channel *c = lookup(handle);
		if (c == NULL) {
			ret = USBLINK_ERR_BADHANDLE;
		} else if (c->reset) {
			ret = USBLINK_ERR_RESET;
		} else if (c->state == CH_CONNECTING) {
			ret = USBLINK_ERR_AGAIN;
		} else if (c->peer_closed) {
			ret = c->peer_reason < 0 ? c->peer_reason : USBLINK_ERR_CLOSED;
		} else {
			int n = CH_TX_SIZE - c->tx_len;
			if (n > len) {
				n = len;
			}
			if (n == 0) {
				ret = USBLINK_ERR_AGAIN;
			} else {
				ring_put(c->tx, CH_TX_SIZE, c->tx_head, &c->tx_len, buf, n);
				ret = n;
			}
		}
		unlock();
		if (ret > 0) {
			link_kick();
		}
	}
	pspSdkSetK1(k1);
	return ret;
}

int usblinkSockRecv(int handle, void *buf, int len, int flags)
{
	unsigned int k1 = pspSdkSetK1(0);
	int ret;
	int kick = 0;
	if (user_range_bad(k1, buf, len)) {
		ret = USBLINK_ERR_INVAL;
	} else {
		lock();
		Channel *c = lookup(handle);
		if (c == NULL) {
			ret = USBLINK_ERR_BADHANDLE;
		} else if (c->rx_len > 0 && len > 0) {
			int n = c->rx_len < len ? c->rx_len : len;
			int consume = !(flags & USBLINK_RECV_PEEK);
			ring_get(c->rx, CH_RX_SIZE, &c->rx_head, &c->rx_len, buf, n, consume);
			if (consume) {
				c->credit += n;
				kick = c->credit >= CREDIT_BATCH || c->rx_len == 0;
			}
			ret = n;
		} else if (c->reset) {
			ret = USBLINK_ERR_RESET;
		} else if (c->peer_closed) {
			ret = c->peer_reason < 0 ? c->peer_reason : 0;
		} else {
			ret = USBLINK_ERR_AGAIN;
		}
		unlock();
	}
	if (kick) {
		link_kick();
	}
	pspSdkSetK1(k1);
	return ret;
}

int usblinkSockClose(int handle)
{
	unsigned int k1 = pspSdkSetK1(0);
	int ret = 0;
	lock();
	Channel *c = lookup(handle);
	if (c == NULL) {
		ret = USBLINK_ERR_BADHANDLE;
	} else {
		begin_close(c, 0);
	}
	unlock();
	link_kick();
	pspSdkSetK1(k1);
	return ret;
}

int usblinkSockState(int handle)
{
	unsigned int k1 = pspSdkSetK1(0);
	lock();
	Channel *c = lookup(handle);
	int ret = c == NULL ? USBLINK_ERR_BADHANDLE : state_bits(c);
	unlock();
	pspSdkSetK1(k1);
	return ret;
}

static int any_bits(int handle, void *arg)
{
	int want = *(int *)arg;
	lock();
	Channel *c = lookup(handle);
	int ok = c == NULL || (state_bits(c) & want) != 0;
	unlock();
	return ok;
}

int usblinkSockWait(int handle, int bits, unsigned int timeout_us)
{
	unsigned int k1 = pspSdkSetK1(0);
	int ret;
	if (handle <= 0 || (handle & 0xFF) < 1 || (handle & 0xFF) > USBLINK_MAX_CHANNELS) {
		ret = USBLINK_ERR_BADHANDLE;
	} else {
		wait_channel(handle & 0xFF, timeout_us, any_bits, handle, &bits);
		ret = usblinkSockState(handle);
	}
	pspSdkSetK1(k1);
	return ret;
}
