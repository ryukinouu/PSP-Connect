/*
 * This file is part of PSP-Connect and of PSP-Calibrate.
 *
 * It is free software: you can redistribute it and/or modify it under the terms of the GNU
 * General Public License as published by the Free Software Foundation, either version 3 of
 * the License, or (at your option) any later version.
 *
 * It is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without
 * even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the
 * GNU General Public License for more details.
 *
 * You should have received a copy of the GNU General Public License along with it. If not,
 * see <http://www.gnu.org/licenses/>.
 */

// Drawing in Raven Suite's look, on top of a game's picture. See rsui.h.

#include <string.h>
#include <pspdisplay.h>
#include <pspge.h>
#include "rsui.h"

// The veil leaves this much of the game's light (of 255) and adds VEIL_TINT: ink, a little blue.
#define VEIL_KEEP 0x54
#define VEIL_TINT 0x04050A
// What the veil is where the game's picture is no longer underneath
#define VEIL_SOLID 0x07080C

// ---- the PSP around us ----

// Where the block of memory for the GE is (NULL: none was given)
static const void * ge_memory_at(void);

#ifdef RS_TEST

// A test stands in for the PSP (tools/hud_preview): it says how a picture's memory is reached,
// what the GE would call that memory, and plays the GE.
extern void * rs_test_pixels(void * buffer);
extern u32 rs_test_address(const void * memory);
extern int rs_test_ge_enqueue(const void * list, void * stall, int cbid, PspGeListArgs * arg);
extern int rs_test_ge_list_sync(int id, int mode);
extern int rs_test_ge_draw_sync(int mode);
extern void rs_test_cache(const void * memory, unsigned int size);

#define PIXELS(buffer) rs_test_pixels(buffer)
#define ADDRESS(memory) rs_test_address(memory)
#define KERNEL_K1() 0
#define RESTORE_K1(k1) (void)(k1)
// The clock, in microseconds
extern s64 sceKernelGetSystemTimeWide(void);
#define GE_TIME() ((u32)sceKernelGetSystemTimeWide())

static int (* ge_enqueue)(const void *, void *, int, PspGeListArgs *) = rs_test_ge_enqueue;
static int (* ge_list_sync)(int, int) = rs_test_ge_list_sync;
static int (* ge_draw_sync)(int) = rs_test_ge_draw_sync;
static void (* cache_write)(const void *, unsigned int) = rs_test_cache;

// A test's memory is all of one kind: the block the GE reads is kept here
static u8 ge_test_memory[RS_GE_MEMORY] __attribute__((aligned(64)));

static int ge_found(void)
{
	static int given = 0;
	if(!given)
	{
		given = 1;
		rs_ge_memory(ge_test_memory, sizeof(ge_test_memory));
	}
	return 1;
}

// (a test looks for itself)
static unsigned int ge_log_lines = 0;

static void ge_log(const char * text, u32 a, u32 b, u32 c)
{
	(void)text; (void)a; (void)b; (void)c;
}

#else

#include <stdio.h>
#include <pspsdk.h>
#include <pspthreadman.h>
#include <pspiofilemgr.h>
#include <psputils.h>
#include <psputilsforkernel.h>
#include "systemctrl.h"

// The menu's log (see ge_log)
#ifndef RS_LOG_FILE
#define RS_LOG_FILE "ms0:/pspconnect-menu.log"
#endif

// The game's picture is in video memory, which the GE writes without the processor's cache
// knowing. Reading it back through the cache can give what was there before, so it is read
// and written through the uncached view of the same memory.
#define PIXELS(buffer) ((void *)((((u32)(buffer)) < 0x40000000u) ? (((u32)(buffer)) | 0x40000000u) : ((u32)(buffer))))
#define ADDRESS(memory) ((u32)(memory))
#define KERNEL_K1() pspSdkSetK1(0)
#define RESTORE_K1(k1) pspSdkSetK1(k1)
// The clock, in microseconds
#define GE_TIME() ((u32)sceKernelGetSystemTimeWide())

// The GE's own calls, as games have them, looked up when first needed: so this module needs
// nothing more of the firmware to start than it did, and does without the GE if one is missing.
static int (* ge_enqueue)(const void *, void *, int, PspGeListArgs *) = NULL;
static int (* ge_list_sync)(int, int) = NULL;
static int (* ge_draw_sync)(int) = NULL;
static void (* cache_write)(const void *, unsigned int) = NULL;

// What is left in the processor's cache, written to memory: all of it, if the call for a
// part of memory is not to be had
static void cache_write_all(const void * memory, unsigned int size)
{
	sceKernelDcacheWritebackAll();
}

// What the first lists did, for finding out how a PSP takes them. The lines are written only
// if RS_LOG_FILE is there already (PSP-Connect: ms0:/pspconnect-menu.log): put an empty file of
// that name on the memory stick to get them. Each line is a write to the memory stick, so there are few of them, and
// none between handing a list to the GE and seeing it done.
static int ge_log_left = 40;
static int ge_log_misses = 0;
// How many lines were tried: a picture during which one was written took that much longer
static unsigned int ge_log_lines = 0;

static void ge_log(const char * text, u32 a, u32 b, u32 c)
{
	static char line[96];
	u32 k1;
	int file;
	if(ge_log_left <= 0) return;
	ge_log_left--;
	ge_log_lines++;
	k1 = pspSdkSetK1(0);
	file = sceIoOpen(RS_LOG_FILE, PSP_O_WRONLY | PSP_O_APPEND, 0777);
	if(file < 0)
	{
		// No such file: nobody wants to know. (Asked three times: the first line comes when
		// the game starts, and a memory stick may not be ready that early.)
		if(++ge_log_misses >= 3) ge_log_left = 0;
	}
	else
	{
		sprintf(line, "%s %08x %08x %08x\r\n", text, (unsigned int)a, (unsigned int)b, (unsigned int)c);
		sceIoWrite(file, line, strlen(line));
		sceIoClose(file);
	}
	pspSdkSetK1(k1);
}

static int ge_found(void)
{
	static int looked = 0;
	if(!looked)
	{
		looked = 1;
		ge_enqueue = (void *)sctrlHENFindFunction("sceGE_Manager", "sceGe_user", 0xAB49E76A);
		ge_list_sync = (void *)sctrlHENFindFunction("sceGE_Manager", "sceGe_user", 0x03444EB4);
		ge_draw_sync = (void *)sctrlHENFindFunction("sceGE_Manager", "sceGe_user", 0xB287BD61);
		cache_write = (void *)sctrlHENFindFunction("sceSystemMemoryManager", "UtilsForUser", 0x3EE30821);
		ge_log("found: enqueue, list sync, draw sync", (u32)ge_enqueue, (u32)ge_list_sync, (u32)ge_draw_sync);
		ge_log("found: cache write; memory", (u32)cache_write, (u32)ge_memory_at(), 0);
		if(cache_write == NULL) cache_write = cache_write_all;
	}
	return ge_enqueue != NULL && ge_list_sync != NULL && ge_draw_sync != NULL;
}

#endif

// Two 16-bit pixels written as one word
typedef u32 __attribute__((may_alias)) pixel_pair;

// ---- colours ----

// A colour as a pixel of the picture
static u32 native(int format, u32 rgb)
{
	u32 r = (rgb >> 16) & 0xFF, g = (rgb >> 8) & 0xFF, b = rgb & 0xFF;
	switch(format)
	{
		case PSP_DISPLAY_PIXEL_FORMAT_565:
			// Green has one bit more than red and blue. It gets its top bit again as its
			// lowest, so that a grey stays grey: the inks would turn green otherwise.
			g >>= 3;
			return (r >> 3) | (((g << 1) | (g >> 4)) << 5) | ((b >> 3) << 11);
		case PSP_DISPLAY_PIXEL_FORMAT_5551:
			return 0x8000 | (r >> 3) | ((g >> 3) << 5) | ((b >> 3) << 10);
		case PSP_DISPLAY_PIXEL_FORMAT_4444:
			return 0xF000 | (r >> 4) | ((g >> 4) << 4) | ((b >> 4) << 8);
	}
	return 0xFF000000u | (b << 16) | (g << 8) | r;
}

// A colour for the GE (0xAABBGGRR), such that it gives the same pixel as native(): the bits
// the picture has no room for are zero already, so nothing is left to round.
static u32 ge_colour(int format, u32 rgb)
{
	u32 p = native(format, rgb);
	switch(format)
	{
		case PSP_DISPLAY_PIXEL_FORMAT_565:
			return 0xFF000000u | ((p & 0x1F) << 3) | (((p >> 5) & 0x3F) << 10) | (((p >> 11) & 0x1F) << 19);
		case PSP_DISPLAY_PIXEL_FORMAT_5551:
			return 0xFF000000u | ((p & 0x1F) << 3) | (((p >> 5) & 0x1F) << 11) | (((p >> 10) & 0x1F) << 19);
		case PSP_DISPLAY_PIXEL_FORMAT_4444:
			return 0xFF000000u | ((p & 0xF) << 4) | (((p >> 4) & 0xF) << 12) | (((p >> 8) & 0xF) << 20);
	}
	return p;
}

// `part` fifteenths of `over` on `under`
static u32 mix(u32 under, u32 over, int part)
{
	int rest = 15 - part;
	u32 r = (((under >> 16) & 0xFF) * rest + ((over >> 16) & 0xFF) * part + 7) / 15;
	u32 g = (((under >> 8) & 0xFF) * rest + ((over >> 8) & 0xFF) * part + 7) / 15;
	u32 b = ((under & 0xFF) * rest + (over & 0xFF) * part + 7) / 15;
	return (r << 16) | (g << 8) | b;
}

// ---- what the GE draws ----

// A rectangle is two corners. The GE takes them as they lie here: colour, then x, y, z.
typedef struct GeCorner
{
	u32 colour;
	s16 x, y, z, unused;
} GeCorner;

#define GE_VEILS 16
// (the fullest screen of the menu has some 200)
#define GE_FILLS 512
// Commands in a list
#define GE_LIST 48

// All that the GE reads: the rectangles, the list of commands, and where the firmware keeps
// the game's state while the list runs (which it has the GE read back). It lies in the block
// of the game's memory that rs_ge_memory() was given: the GE is not let into the kernel's.
static GeCorner * ge_veils = NULL;
static GeCorner * ge_fills = NULL;
static u32 * ge_list = NULL;
static PspGeContext * ge_state = NULL;
static int ge_veil_count = 0;
static int ge_fill_count = 0;
static int ge_full = 0;

// After a list that was not seen to finish, the GE is left alone
static int ge_never = 0;
// How long the GE took for the last list, in microseconds (0: there was none)
static u32 ge_took = 0;

// How long a list may take before it is given up, in microseconds (it takes under a thousand)
#define GE_PATIENCE 20000

typedef char ge_memory_is_enough[(RS_GE_MEMORY >= sizeof(PspGeContext) + GE_LIST * sizeof(u32) + (GE_VEILS + GE_FILLS) * 2 * sizeof(GeCorner)) ? 1 : -1];

void rs_ge_memory(void * memory, unsigned int size)
{
	u8 * at = memory;
	// (whole lines of the processor's cache, so that writing them out touches nothing else)
	if(memory == NULL || size < RS_GE_MEMORY || ((unsigned long)memory & 63) != 0) return;
	ge_state = (PspGeContext *)at;
	at += sizeof(PspGeContext);
	ge_list = (u32 *)at;
	at += GE_LIST * sizeof(u32);
	ge_veils = (GeCorner *)at;
	at += GE_VEILS * 2 * sizeof(GeCorner);
	ge_fills = (GeCorner *)at;
}

static const void * ge_memory_at(void)
{
	return ge_state;
}

// The GE's commands used here: the command is the top byte of a word, its value the rest.
#define GE(command, value) (((u32)(command) << 24) | ((u32)(value) & 0x00FFFFFF))
#define GE_VADDR 0x01
#define GE_PRIM 0x04
#define GE_END 0x0C
#define GE_FINISH 0x0F
#define GE_BASE 0x10
#define GE_VTYPE 0x12
#define GE_OFFSET_ADDR 0x13
#define GE_REGION1 0x15
#define GE_REGION2 0x16
#define GE_LIGHTING 0x17
#define GE_CLIP 0x1C
#define GE_CULL 0x1D
#define GE_TEXTURE 0x1E
#define GE_FOG 0x1F
#define GE_DITHER 0x20
#define GE_BLEND 0x21
#define GE_ALPHA_TEST 0x22
#define GE_DEPTH_TEST 0x23
#define GE_STENCIL_TEST 0x24
#define GE_ANTIALIAS 0x25
#define GE_COLOUR_TEST 0x27
#define GE_LOGIC_OP 0x28
#define GE_FRAME_POINTER 0x9C
#define GE_FRAME_WIDTH 0x9D
#define GE_FRAME_FORMAT 0xD2
#define GE_CLEAR_MODE 0xD3
#define GE_SCISSOR1 0xD4
#define GE_SCISSOR2 0xD5
#define GE_MIN_DEPTH 0xD6
#define GE_MAX_DEPTH 0xD7
#define GE_BLEND_MODE 0xDF
#define GE_BLEND_FIX_SOURCE 0xE0
#define GE_BLEND_FIX_TARGET 0xE1
#define GE_DEPTH_MASK 0xE7
#define GE_COLOUR_MASK 0xE8
#define GE_ALPHA_MASK 0xE9

// Corners given in screen pixels, each with its colour, 16-bit places
#define GE_CORNERS ((1 << 23) | (7 << 2) | (2 << 7))
// Rectangles
#define GE_RECTANGLES (6 << 16)
// What is drawn times a fixed colour, plus what is there times a fixed colour
#define GE_BLEND_FIXED (10 | (10 << 4))

static void ge_add(GeCorner * corners, int * count, int room, int x, int y, int w, int h, u32 colour)
{
	GeCorner * c;
	if(*count >= room)
	{
		ge_full = 1;
		return;
	}
	c = corners + (*count)++ * 2;
	c[0].colour = colour; c[0].x = x; c[0].y = y; c[0].z = 0; c[0].unused = 0;
	c[1].colour = colour; c[1].x = x + w; c[1].y = y + h; c[1].z = 0; c[1].unused = 0;
}

// Where the GE finds memory: the low 24 bits go with the command, the rest before it
static u32 * ge_point(u32 * list, const void * memory)
{
	u32 address = ADDRESS(memory);
	*list++ = GE(GE_BASE, (address >> 8) & 0x0F0000);
	*list++ = GE(GE_VADDR, address);
	return list;
}

// Why the GE is not used, told once each (see ge_log)
static void ge_why_not(int why, u32 a, u32 b)
{
	static int told = 0;
	static const char * const text[4] = {
		"no GE: the picture's size or scale",
		"no GE: the picture is not in video memory",
		"no GE: its calls or the game's memory are missing",
		"GE busy when the picture came; state",
	};
	if(told & (1 << why)) return;
	told |= 1 << why;
	ge_log(text[why], a, b, 0);
}

int rs_ge_begin(RsScreen * screen)
{
	u32 k1;
	int state;
	ge_took = 0;
	if(ge_never) return -1;
	// A picture as the GE draws them: in video memory, of the screen's size
	if(screen->scale != 1 || screen->width != RS_WIDTH || screen->height != RS_HEIGHT)
	{
		ge_why_not(0, screen->scale, (screen->width << 16) | screen->height);
		return -1;
	}
	if((screen->address & 0x1FA00000) != 0x04000000 || (screen->address & 15) != 0)
	{
		ge_why_not(1, screen->address, 0);
		return -1;
	}
	if(!ge_found() || ge_list == NULL)
	{
		ge_why_not(2, (u32)ge_memory_at(), 0);
		return -1;
	}
	// Only between the game's lists: a list of the game that waits for the game to go on
	// would have ours, and the game with it, wait for ever.
	k1 = KERNEL_K1();
	state = ge_draw_sync(1);
	RESTORE_K1(k1);
	if(state != 0)
	{
		ge_why_not(3, state, 0);
		return 0;
	}
	ge_veil_count = 0;
	ge_fill_count = 0;
	ge_full = 0;
	screen->pass = RS_PASS_FILL;
	return 1;
}

int rs_ge_end(RsScreen * screen)
{
	static int told = 0;
	PspGeListArgs with;
	u32 * list = ge_list;
	u32 k1, since, took;
	int id, looks, state = 0, done = 0, tell;

	screen->pass = RS_PASS_ALL;
	if(ge_full) return 0;
	screen->pass = RS_PASS_INK;
	if(ge_veil_count == 0 && ge_fill_count == 0) return 1;

	// The picture, and nothing of what a game may have left switched on
	*list++ = GE(GE_OFFSET_ADDR, 0);
	*list++ = GE(GE_FRAME_POINTER, screen->address & 0x001FFFFF);
	*list++ = GE(GE_FRAME_WIDTH, screen->stride);
	*list++ = GE(GE_FRAME_FORMAT, screen->format);
	*list++ = GE(GE_REGION1, 0);
	*list++ = GE(GE_REGION2, ((RS_HEIGHT - 1) << 10) | (RS_WIDTH - 1));
	*list++ = GE(GE_SCISSOR1, 0);
	*list++ = GE(GE_SCISSOR2, ((RS_HEIGHT - 1) << 10) | (RS_WIDTH - 1));
	*list++ = GE(GE_MIN_DEPTH, 0);
	*list++ = GE(GE_MAX_DEPTH, 0xFFFF);
	*list++ = GE(GE_CLEAR_MODE, 0);
	*list++ = GE(GE_LIGHTING, 0);
	*list++ = GE(GE_CLIP, 0);
	*list++ = GE(GE_CULL, 0);
	*list++ = GE(GE_TEXTURE, 0);
	*list++ = GE(GE_FOG, 0);
	*list++ = GE(GE_DITHER, 0);
	*list++ = GE(GE_ALPHA_TEST, 0);
	*list++ = GE(GE_DEPTH_TEST, 0);
	*list++ = GE(GE_STENCIL_TEST, 0);
	*list++ = GE(GE_ANTIALIAS, 0);
	*list++ = GE(GE_COLOUR_TEST, 0);
	*list++ = GE(GE_LOGIC_OP, 0);
	// The colours are written, what the picture keeps beside them (depth, stencil) is not
	*list++ = GE(GE_DEPTH_MASK, 1);
	*list++ = GE(GE_COLOUR_MASK, 0);
	*list++ = GE(GE_ALPHA_MASK, 0xFF);
	*list++ = GE(GE_VTYPE, GE_CORNERS);
	if(ge_veil_count > 0)
	{
		// The veil: its tint, plus a part of what is there
		*list++ = GE(GE_BLEND, 1);
		*list++ = GE(GE_BLEND_MODE, GE_BLEND_FIXED);
		*list++ = GE(GE_BLEND_FIX_SOURCE, 0xFFFFFF);
		*list++ = GE(GE_BLEND_FIX_TARGET, VEIL_KEEP * 0x010101);
		list = ge_point(list, ge_veils);
		*list++ = GE(GE_PRIM, GE_RECTANGLES | (ge_veil_count * 2));
	}
	*list++ = GE(GE_BLEND, 0);
	if(ge_fill_count > 0)
	{
		list = ge_point(list, ge_fills);
		*list++ = GE(GE_PRIM, GE_RECTANGLES | (ge_fill_count * 2));
	}
	*list++ = GE(GE_FINISH, 0);
	*list++ = GE(GE_END, 0);

	// The first lists are told about, before and after: never while one runs
	tell = (told < 2);
	if(tell)
	{
		told++;
		ge_log("list: picture, format, veils and fills", screen->address, screen->format, (ge_veil_count << 16) | ge_fill_count);
	}

	k1 = KERNEL_K1();
	// The GE reads memory itself: what is still in the processor's cache has to be there
	if(ge_veil_count > 0) cache_write(ge_veils, ge_veil_count * 2 * sizeof(GeCorner));
	if(ge_fill_count > 0) cache_write(ge_fills, ge_fill_count * 2 * sizeof(GeCorner));
	cache_write(ge_list, GE_LIST * sizeof(u32));
	// The GE's state as the game left it is kept in ge_state while the list runs, and put back
	memset(&with, 0, sizeof(with));
	with.size = sizeof(with);
	with.context = ge_state;
	id = ge_enqueue(ge_list, NULL, -1, &with);
	if(id < 0)
	{
		RESTORE_K1(k1);
		ge_log("list: not taken; answer", id, 0, 0);
		screen->pass = RS_PASS_ALL;
		return 0;
	}
	// It is the work of a moment. Looking until it is done, rather than sleeping until then,
	// has an end if a list should ever have none.
	since = GE_TIME();
	for(looks = 0; looks < 2000000; looks++)
	{
		state = ge_list_sync(id, 1);
		if(state == 0 || state == (int)0x80000100)
		{
			done = 1;
			break;
		}
		if((looks & 63) == 63 && (u32)(GE_TIME() - since) > GE_PATIENCE) break;
	}
	took = GE_TIME() - since;
	RESTORE_K1(k1);
	if(!done)
	{
		// Not to be tried again: whatever it is, it would be so for the next list too
		ge_never = 1;
		ge_log("list: NOT done; id, state, microseconds", id, state, took);
		return -1;
	}
	if(tell) ge_log("list: done; id, looks, microseconds", id, looks, took);
	ge_took = took;
	return 1;
}

u32 rs_ge_took(void)
{
	return ge_took;
}

void rs_log(const char * text, u32 a, u32 b, u32 c)
{
	ge_log(text, a, b, c);
}

unsigned int rs_log_lines(void)
{
	return ge_log_lines;
}

// ---- pixels, by the processor ----

// `n` of the menu's pixels in one row, all within the picture
static void run(RsScreen * screen, int x, int y, int n, u32 pixel)
{
	int i, k;
	if(screen->format == PSP_DISPLAY_PIXEL_FORMAT_8888)
	{
		u32 * p = (u32 *)screen->pixels + y * screen->stride + x;
		for(i = 0; i < n; i++) p[i] = pixel;
		return;
	}
	n *= screen->scale;
	for(k = 0; k < screen->scale; k++)
	{
		u16 * p = (u16 *)screen->pixels + (y * screen->scale + k) * screen->stride + x * screen->scale;
		u32 two = pixel | (pixel << 16);
		i = 0;
		// two pixels at a time where they share a word
		if(((unsigned long)p & 2) != 0 && n > 0) p[i++] = (u16)pixel;
		for(; i + 1 < n; i += 2) *(pixel_pair *)(p + i) = two;
		if(i < n) p[i] = (u16)pixel;
	}
}

// The colour of one of the picture's pixels
static u32 colour_at(const RsScreen * screen, int x, int y)
{
	u32 p, r, g, b;
	if(screen->format == PSP_DISPLAY_PIXEL_FORMAT_8888)
	{
		p = ((const u32 *)screen->pixels)[y * screen->stride + x];
		return ((p & 0xFF) << 16) | (p & 0xFF00) | ((p >> 16) & 0xFF);
	}
	p = ((const u16 *)screen->pixels)[y * screen->scale * screen->stride + x * screen->scale];
	switch(screen->format)
	{
		case PSP_DISPLAY_PIXEL_FORMAT_5551:
			r = p & 31; g = (p >> 5) & 31; b = (p >> 10) & 31;
			return (((r << 3) | (r >> 2)) << 16) | (((g << 3) | (g >> 2)) << 8) | ((b << 3) | (b >> 2));
		case PSP_DISPLAY_PIXEL_FORMAT_4444:
			r = p & 15; g = (p >> 4) & 15; b = (p >> 8) & 15;
			return ((r * 17) << 16) | ((g * 17) << 8) | (b * 17);
	}
	r = p & 31; g = (p >> 5) & 63; b = (p >> 11) & 31;
	return (((r << 3) | (r >> 2)) << 16) | (((g << 2) | (g >> 4)) << 8) | ((b << 3) | (b >> 2));
}

// One pixel that is only partly covered (`part` fifteenths). On a solid colour it is that mix.
// On the game's picture it is mixed with what is there, which can be done once only.
static void soft(RsScreen * screen, int x, int y, int part, u32 color, u32 under)
{
	if(x < 0 || y < 0 || x >= screen->width || y >= screen->height) return;
	if(under == RS_GAME)
	{
		if(part < 15)
		{
			if(!screen->fresh) return;
			under = colour_at(screen, x, y);
		}
	}
	run(screen, x, y, 1, native(screen->format, (part >= 15) ? color : mix(under, color, part)));
}

// Cuts a rectangle to the picture. 0 if nothing is left.
static int inside(const RsScreen * screen, int * x, int * y, int * w, int * h)
{
	if(*x < 0) { *w += *x; *x = 0; }
	if(*y < 0) { *h += *y; *y = 0; }
	if(*x + *w > screen->width) *w = screen->width - *x;
	if(*y + *h > screen->height) *h = screen->height - *y;
	return *w > 0 && *h > 0;
}

// ---- the picture ----

int rs_open(RsScreen * screen, const CANVAS * canvas)
{
	if(screen == NULL || canvas == NULL || canvas->buffer == NULL || canvas->lineWidth <= 0) return 0;
	if(canvas->pixelFormat < PSP_DISPLAY_PIXEL_FORMAT_565 || canvas->pixelFormat > PSP_DISPLAY_PIXEL_FORMAT_8888) return 0;
	screen->format = canvas->pixelFormat;
	// A picture of twice the size each way (a 16-bit one, drawn at 960 x 544 by an upscaling plugin)
	screen->scale = (canvas->scale == 2 && canvas->lineWidth >= RS_WIDTH * 2 && screen->format != PSP_DISPLAY_PIXEL_FORMAT_8888) ? 2 : 1;
	screen->stride = canvas->lineWidth;
	screen->width = RS_WIDTH;
	screen->height = RS_HEIGHT;
	if(screen->scale == 1)
	{
		if(canvas->lineWidth < screen->width) screen->width = canvas->lineWidth;
		if(canvas->width > 0 && canvas->width < screen->width) screen->width = canvas->width;
		if(canvas->height > 0 && canvas->height < screen->height) screen->height = canvas->height;
	}
	screen->pixels = PIXELS(canvas->buffer);
	screen->address = ADDRESS(canvas->buffer);
	screen->pass = RS_PASS_ALL;
	screen->fresh = 1;
	screen->cover = 0;
	return 1;
}

void rs_fill(RsScreen * screen, int x, int y, int w, int h, u32 color)
{
	if(screen->pass == RS_PASS_INK || !inside(screen, &x, &y, &w, &h)) return;
	if(screen->pass == RS_PASS_FILL) ge_add(ge_fills, &ge_fill_count, GE_FILLS, x, y, w, h, ge_colour(screen->format, color));
	else
	{
		u32 pixel = native(screen->format, color);
		for(; h > 0; h--, y++) run(screen, x, y, w, pixel);
	}
}

void rs_veil(RsScreen * screen, int x, int y, int w, int h)
{
	// The game's picture can be darkened once. Where it is no longer underneath, the veil is
	// solid if something has to go, and left as it is otherwise.
	if(!screen->fresh)
	{
		if(screen->cover) rs_fill(screen, x, y, w, h, VEIL_SOLID);
		return;
	}
	// It is the GE's work: the processor would need most of a frame to read and write that much.
	if(screen->pass != RS_PASS_FILL || !inside(screen, &x, &y, &w, &h)) return;
	ge_add(ge_veils, &ge_veil_count, GE_VEILS, x, y, w, h, ge_colour(PSP_DISPLAY_PIXEL_FORMAT_8888, VEIL_TINT));
}

// A panel with round corners. `hollow`: only its rim is needed, the rest gets drawn over.
static void box(RsScreen * screen, int x, int y, int w, int h, int radius, u32 color, u32 under, int hollow)
{
	const unsigned char * corner;
	int i, j, last = -1, from = 0;
	if(w <= 0 || h <= 0) return;
	if(radius > RS_MAX_RADIUS) radius = RS_MAX_RADIUS;
	if(radius * 2 > w) radius = w / 2;
	if(radius * 2 > h) radius = h / 2;
	if(radius <= 0)
	{
		rs_fill(screen, x, y, w, h, color);
		return;
	}
	corner = rs_corner[radius];
	for(j = 0; j < radius; j++)
	{
		// From the edge inwards a row of a corner is covered more and more
		int full = radius;
		for(i = 0; i < radius; i++)
		{
			int part = corner[j * radius + i];
			if(part >= 15) { full = i; break; }
			if(part == 0 || screen->pass == RS_PASS_FILL) continue;
			soft(screen, x + i, y + j, part, color, under);
			soft(screen, x + w - 1 - i, y + j, part, color, under);
			soft(screen, x + i, y + h - 1 - j, part, color, under);
			soft(screen, x + w - 1 - i, y + h - 1 - j, part, color, under);
		}
		if(screen->pass == RS_PASS_FILL)
		{
			// For the GE, rows of one width are one strip, with its twin at the bottom
			if(full != last)
			{
				if(last >= 0)
				{
					rs_fill(screen, x + last, y + from, w - 2 * last, j - from, color);
					rs_fill(screen, x + last, y + h - j, w - 2 * last, j - from, color);
				}
				last = full;
				from = j;
			}
		}
		else
		{
			rs_fill(screen, x + full, y + j, w - 2 * full, 1, color);
			rs_fill(screen, x + full, y + h - 1 - j, w - 2 * full, 1, color);
		}
	}
	if(screen->pass == RS_PASS_FILL)
	{
		// (the last strips: as wide as the box, they are one with what lies between)
		if(last > 0)
		{
			rs_fill(screen, x + last, y + from, w - 2 * last, radius - from, color);
			rs_fill(screen, x + last, y + h - radius, w - 2 * last, radius - from, color);
			from = radius;
		}
		if(!hollow)
		{
			rs_fill(screen, x, y + from, w, h - 2 * from, color);
			return;
		}
		if(last == 0)
		{
			rs_fill(screen, x, y + from, w, radius - from, color);
			rs_fill(screen, x, y + h - radius, w, radius - from, color);
		}
	}
	else if(!hollow)
	{
		rs_fill(screen, x, y + radius, w, h - 2 * radius, color);
		return;
	}
	// Only the rim is needed: no pixel is written twice that can be helped. The processor takes
	// its time for each, and so does the GE: it fills what it is asked to, also where something
	// was filled before (a panel painted over row by row took it milliseconds on a PSP).
	rs_fill(screen, x, y + radius, 1, h - 2 * radius, color);
	rs_fill(screen, x + w - 1, y + radius, 1, h - 2 * radius, color);
}

void rs_box(RsScreen * screen, int x, int y, int w, int h, int radius, u32 color, u32 under)
{
	box(screen, x, y, w, h, radius, color, under, 0);
}

void rs_frame(RsScreen * screen, int x, int y, int w, int h, int radius, u32 color, u32 line, u32 under)
{
	box(screen, x, y, w, h, radius, line, under, 1);
	box(screen, x + 1, y + 1, w - 2, h - 2, radius - 1, color, line, 0);
}

// ---- lettering ----

// One picture of a font, with its left top at (x, y). `shade` is the sixteen pixels from `under`
// to `color`, or NULL on the game's picture.
static void picture(RsScreen * screen, const RsFont * font, const RsGlyph * glyph, int x, int y, u32 color, u32 under, const u32 * shade)
{
	const unsigned char * bits = font->bits + glyph->at;
	int r, c, k = 0;
	if(shade != NULL && screen->scale == 1 && x >= 0 && y >= 0 && x + glyph->w <= screen->width && y + glyph->h <= screen->height)
	{
		// The usual case: all of it within the picture, on a solid colour
		for(r = 0; r < glyph->h; r++)
		{
			if(screen->format == PSP_DISPLAY_PIXEL_FORMAT_8888)
			{
				u32 * p = (u32 *)screen->pixels + (y + r) * screen->stride + x;
				for(c = 0; c < glyph->w; c++, k++)
				{
					int part = (bits[k >> 1] >> ((k & 1) ? 0 : 4)) & 15;
					if(part) p[c] = shade[part];
				}
			}
			else
			{
				u16 * p = (u16 *)screen->pixels + (y + r) * screen->stride + x;
				for(c = 0; c < glyph->w; c++, k++)
				{
					int part = (bits[k >> 1] >> ((k & 1) ? 0 : 4)) & 15;
					if(part) p[c] = (u16)shade[part];
				}
			}
		}
		return;
	}
	for(r = 0; r < glyph->h; r++)
	{
		for(c = 0; c < glyph->w; c++, k++)
		{
			int part = (bits[k >> 1] >> ((k & 1) ? 0 : 4)) & 15;
			if(part) soft(screen, x + c, y + r, part, color, under);
		}
	}
}

static const RsGlyph * glyph_of(const RsFont * font, unsigned char c)
{
	if(c < font->first || c >= font->first + font->count) c = '?';
	return &font->glyph[c - font->first];
}

// How far the pen moves for a character
static int advance(const RsFont * font, unsigned char c)
{
	if(c == RS_CHAR_HEART) return rs_signs.glyph[RS_SIGN_HEART].w + 1;
	return glyph_of(font, c)->adv;
}

// The sixteen pixels from `under` to `color` (NULL on the game's picture)
static const u32 * shades(const RsScreen * screen, u32 * shade, u32 color, u32 under)
{
	int i;
	if(under == RS_GAME) return NULL;
	shade[0] = 0;
	for(i = 1; i < 16; i++) shade[i] = native(screen->format, mix(under, color, i));
	return shade;
}

// The first `count` characters of a text (all of it if `count` is negative)
static int letters(RsScreen * screen, const RsFont * font, int x, int y, const char * text, int count, u32 color, u32 under)
{
	// (not on the stack, which is the game's thread's small one in the kernel; one thread
	// at a time draws the menu)
	static u32 shade[16];
	const u32 * use = NULL;
	int draw = (screen->pass != RS_PASS_FILL);
	if(text == NULL) return x;
	if(draw) use = shades(screen, shade, color, under);
	for(; *text != 0 && count != 0; text++, count--)
	{
		unsigned char c = (unsigned char)*text;
		if(!draw) { }
		else if(c == RS_CHAR_HEART)
		{
			const RsGlyph * heart = &rs_signs.glyph[RS_SIGN_HEART];
			picture(screen, &rs_signs, heart, x, y + font->rise - heart->h, color, under, use);
		}
		else
		{
			const RsGlyph * glyph = glyph_of(font, c);
			if(glyph->w != 0) picture(screen, font, glyph, x + glyph->dx, y + glyph->dy, color, under, use);
		}
		x += advance(font, c);
	}
	return x;
}

int rs_width(const RsFont * font, const char * text)
{
	int width = 0;
	if(text == NULL) return 0;
	for(; *text != 0; text++) width += advance(font, (unsigned char)*text);
	return width;
}

int rs_text(RsScreen * screen, const RsFont * font, int x, int y, const char * text, u32 color, u32 under)
{
	return letters(screen, font, x, y, text, -1, color, under);
}

int rs_text_fit(RsScreen * screen, const RsFont * font, int x, int y, const char * text, int room, u32 color, u32 under)
{
	int count = 0, width = 0;
	if(text == NULL) return x;
	if(rs_width(font, text) <= room) return letters(screen, font, x, y, text, -1, color, under);
	room -= rs_width(font, "...");
	while(text[count] != 0 && width + advance(font, (unsigned char)text[count]) <= room)
	{
		width += advance(font, (unsigned char)text[count]);
		count++;
	}
	x = letters(screen, font, x, y, text, count, color, under);
	return letters(screen, font, x, y, "...", -1, color, under);
}

void rs_sign(RsScreen * screen, int sign, int x, int y, u32 color, u32 under)
{
	static u32 shade[16];
	if(screen->pass == RS_PASS_FILL || sign < 0 || sign >= rs_signs.count) return;
	picture(screen, &rs_signs, &rs_signs.glyph[sign], x, y, color, under, shades(screen, shade, color, under));
}

void rs_tile_at(RsScreen * screen, int x, int y, u32 under)
{
	int i, j;
	if(screen->pass == RS_PASS_FILL) return;
	for(j = 0; j < RS_TILE; j++)
	{
		for(i = 0; i < RS_TILE; i++)
		{
			const unsigned char * p = rs_tile + (j * RS_TILE + i) * 4;
			int part = p[3] >> 4;
			if(part) soft(screen, x + i, y + j, part, ((u32)p[0] << 16) | ((u32)p[1] << 8) | p[2], under);
		}
	}
}

// ---- marks ----

void rs_mark(RsScreen * screen, int x, int y, u32 color)
{
	u32 pixel = native(screen->format, color);
	int i;
	if(screen->pass == RS_PASS_FILL || x < 0 || y < 0 || x + 4 > screen->width || y >= screen->height) return;
	if(screen->format == PSP_DISPLAY_PIXEL_FORMAT_8888)
	{
		u32 * p = (u32 *)screen->pixels + y * screen->stride + x;
		for(i = 0; i < 4; i++) p[i] = pixel ^ (i & 1);
	}
	else
	{
		u16 * p = (u16 *)screen->pixels + y * screen->scale * screen->stride + x * screen->scale;
		for(i = 0; i < 4; i++) p[i] = (u16)(pixel ^ (i & 1));
	}
}

int rs_marked(const RsScreen * screen, int x, int y, u32 color)
{
	u32 pixel = native(screen->format, color);
	int i;
	if(x < 0 || y < 0 || x + 4 > screen->width || y >= screen->height) return 0;
	if(screen->format == PSP_DISPLAY_PIXEL_FORMAT_8888)
	{
		const u32 * p = (const u32 *)screen->pixels + y * screen->stride + x;
		for(i = 0; i < 4; i++) if(p[i] != (pixel ^ (i & 1))) return 0;
	}
	else
	{
		const u16 * p = (const u16 *)screen->pixels + y * screen->scale * screen->stride + x * screen->scale;
		for(i = 0; i < 4; i++) if(p[i] != (u16)(pixel ^ (i & 1))) return 0;
	}
	return 1;
}
