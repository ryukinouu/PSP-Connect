// Draws every screen of PSP-Connect's in-game menu on a PC, and checks how it draws.
//
// The menu's own code (psp/aemu/atpro: hud.c with raven/hud_raven.inc, raven/rsui.c) is built
// as it is, with RS_TEST, against stand-ins for the PSP: a block of memory for video memory, a
// made-up game picture in each of the PSP's four pixel formats, and a small player for the
// lists the menu hands to the PSP's graphics chip (the GE), which knows the commands the menu
// uses and stops at any other.
//
// What is checked for each screen:
//   - drawing again changes nothing (the menu is asked several times for one picture),
//   - nothing is written outside the picture,
//   - what changes on a picture that stands still looks as if drawn on a new one.
// Each screen is written as a PPM picture; run.sh turns them into PNG.
//
//     sh tools/hud_preview/run.sh        (in a container with gcc, the repository at /src)

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <pspdisplay.h>
#include <pspge.h>
#include <pspsdk.h>
#include <pspctrl.h>
#include "hud.h"
#include "raven/rsui.h"

// ---- what the plugin and the PSP give the menu ----

int onlinemode = 1;
unsigned int hud_exit_held = 0;
extern int phrasepackage, shownotification, showservernotification;
void setReceptionPercentage(int percentage);

static int standalone = 0;
static s64 now = 60000000;
static int battery = 78;
static int volume = 21;
static int ge_busy = 0;
// The GE draws, but its list is never seen to finish (as with interrupts held back)
static int ge_stuck = 0;
// 0 and 1 are the first two PSPs, with HOME written on the menu's key
static int model = 8;

int is_ark_standalone() { return standalone; }

// The chat in the menu (raven/hud_raven.inc)
extern int raven_chat_open, raven_caps;
const char * raven_test_chat_line(void);
void raven_menu_opening(void);

// The suite's other plugins in the game, and the game's PARAM.SFO (raven/rsmenu.inc)
static int calibrate = 1;	// -1 not there, 0 not calibrated, 1 correcting
static int projector = 1;
int rs_test_module(const char * name) { return strcmp(name, "PSPProjector") == 0 && projector; }
int rs_test_calibrate(void) { return calibrate; }
const char * rs_test_image(void) { return NULL; }
int rs_test_sfo(char * buffer, int size)
{
	// Two entries, DISC_ID and TITLE, with the marks a title often has (they are left out)
	static const char title[] = "Monster Hunter\xC2\xAE Freedom Unite\xE2\x84\xA2";
	static const char id[] = "ULUS10391";
	int keys = 20 + 2 * 16, values = keys + 16, at = values;
	(void)size;
	memset(buffer, 0, 256);
	memcpy(buffer, "\0PSF", 4);
	buffer[4] = 1; buffer[5] = 1;
	buffer[8] = (char)keys; buffer[12] = (char)values; buffer[16] = 2;
	memcpy(buffer + keys, "DISC_ID\0TITLE", 14);
	buffer[20] = 0; buffer[24] = sizeof(id); buffer[32] = 0;
	buffer[36] = 8; buffer[40] = sizeof(title); buffer[48] = (char)(sizeof(id) + 7);
	memcpy(buffer + at, id, sizeof(id));
	memcpy(buffer + at + sizeof(id) + 7, title, sizeof(title));
	return 256;
}
int sceKernelGetSystemTime(SceKernelSysClock * time) { time->low = (u32)now; time->hi = (u32)(now >> 32); return 0; }
s64 sceKernelGetSystemTimeWide(void) { return now; }
int sceKernelGetModel(void) { return model; }
int scePowerIsBatteryExist(void) { return 1; }
int scePowerGetBatteryLifePercent(void) { return battery; }
int sceImposeGetParam(int param) { (void)param; return volume; }
int sceDisplayGetMode(int * mode, int * width, int * height) { *mode = 0; *width = 480; *height = 272; return 0; }
int sceDisplayGetFrameBuf(void ** address, int * width, int * format, int sync) { (void)address; (void)width; (void)format; (void)sync; return -1; }
int sceRtcGetCurrentClockLocalTime(ScePspDateTime * time)
{
	memset(time, 0, sizeof(*time));
	time->hour = 21;
	time->minute = 47;
	return 0;
}

// ---- video memory ----

#define GUARD 4096
#define VIDEO_SIZE (960 * 544 * 2)
static u8 video_block[GUARD + VIDEO_SIZE + GUARD];
#define video (video_block + GUARD)
// Whether the picture counts as lying in video memory (if not, the GE cannot draw on it)
static int in_video_memory = 1;

static int failures = 0;

static void fail(const char * what, const char * where)
{
	printf("FAILED  %s: %s\n", where, what);
	failures++;
}

// Memory the GE is pointed at gets a made-up address, as the PSP's are 32 bits wide
static const void * known[8];
static int known_count = 0;

void * rs_test_pixels(void * buffer) { return buffer; }

u32 rs_test_address(const void * memory)
{
	int i;
	if((const u8 *)memory >= video && (const u8 *)memory < video + VIDEO_SIZE)
		return (in_video_memory ? 0x04000000u : 0x08800000u) + (u32)((const u8 *)memory - video);
	for(i = 0; i < known_count; i++) if(known[i] == memory) return 0x08900000u + i * 0x10000u;
	if(known_count == 8) { fail("too many blocks of memory for the GE", "preview"); exit(1); }
	known[known_count] = memory;
	return 0x08900000u + (known_count++) * 0x10000u;
}

static void guard(const char * where)
{
	int i;
	for(i = 0; i < GUARD; i++)
	{
		if(video_block[i] != 0xA5 || video_block[GUARD + VIDEO_SIZE + i] != 0xA5)
		{
			fail("wrote outside the picture", where);
			memset(video_block, 0xA5, GUARD);
			memset(video_block + GUARD + VIDEO_SIZE, 0xA5, GUARD);
			return;
		}
	}
}

// ---- pixels ----

typedef struct Picture
{
	int format, stride, width, height;	// width and height in the picture's own pixels
} Picture;

static u32 get(const Picture * p, int x, int y)
{
	u32 v, r, g, b;
	if(p->format == PSP_DISPLAY_PIXEL_FORMAT_8888)
	{
		memcpy(&v, video + ((size_t)y * p->stride + x) * 4, 4);
		return ((v & 0xFF) << 16) | (v & 0xFF00) | ((v >> 16) & 0xFF);
	}
	v = video[((size_t)y * p->stride + x) * 2] | (video[((size_t)y * p->stride + x) * 2 + 1] << 8);
	switch(p->format)
	{
		case PSP_DISPLAY_PIXEL_FORMAT_5551:
			r = v & 31; g = (v >> 5) & 31; b = (v >> 10) & 31;
			return (((r << 3) | (r >> 2)) << 16) | (((g << 3) | (g >> 2)) << 8) | ((b << 3) | (b >> 2));
		case PSP_DISPLAY_PIXEL_FORMAT_4444:
			r = v & 15; g = (v >> 4) & 15; b = (v >> 8) & 15;
			return ((r * 17) << 16) | ((g * 17) << 8) | (b * 17);
	}
	r = v & 31; g = (v >> 5) & 63; b = (v >> 11) & 31;
	return (((r << 3) | (r >> 2)) << 16) | (((g << 2) | (g >> 4)) << 8) | ((b << 3) | (b >> 2));
}

// As the GE writes a colour: what the picture has no room for is cut off, and what it keeps
// beside the colours (alpha, which is the stencil) stays
static void put(const Picture * p, int x, int y, u32 rgb)
{
	u32 r = (rgb >> 16) & 0xFF, g = (rgb >> 8) & 0xFF, b = rgb & 0xFF, v;
	u8 * at;
	if(p->format == PSP_DISPLAY_PIXEL_FORMAT_8888)
	{
		at = video + ((size_t)y * p->stride + x) * 4;
		at[0] = (u8)r; at[1] = (u8)g; at[2] = (u8)b;
		return;
	}
	at = video + ((size_t)y * p->stride + x) * 2;
	v = at[0] | (at[1] << 8);
	switch(p->format)
	{
		case PSP_DISPLAY_PIXEL_FORMAT_5551: v = (v & 0x8000) | (r >> 3) | ((g >> 3) << 5) | ((b >> 3) << 10); break;
		case PSP_DISPLAY_PIXEL_FORMAT_4444: v = (v & 0xF000) | (r >> 4) | ((g >> 4) << 4) | ((b >> 4) << 8); break;
		default: v = (r >> 3) | ((g >> 2) << 5) | ((b >> 3) << 11); break;
	}
	at[0] = (u8)v; at[1] = (u8)(v >> 8);
}

// ---- a game's picture ----

static u32 blend(u32 a, u32 b, int t, int of)
{
	u32 r = (((a >> 16) & 0xFF) * (of - t) + ((b >> 16) & 0xFF) * t) / of;
	u32 g = (((a >> 8) & 0xFF) * (of - t) + ((b >> 8) & 0xFF) * t) / of;
	u32 c = ((a & 0xFF) * (of - t) + (b & 0xFF) * t) / of;
	return (r << 16) | (g << 8) | c;
}

// Something bright and busy, as a game is: an evening sky, hills, a road, the game's own bars
static u32 game_colour(int x, int y, int frame)
{
	int sun = (x - 350) * (x - 350) + (y - 70) * (y - 70);
	int hill = 150 - (int)(40.0 * (0.5 + 0.5 * __builtin_sin((x + frame * 3) * 0.021)) + 18.0 * __builtin_sin(x * 0.067 + 1.0));
	int far = 128 - (int)(34.0 * (0.5 + 0.5 * __builtin_sin(x * 0.013 + 2.0)));
	if(y >= 12 && y < 22 && x >= 14 && x < 174) return (x < 14 + 118) ? 0x38D060 : 0x402020;
	if(y >= 26 && y < 32 && x >= 14 && x < 134) return (x < 14 + 70) ? 0x40A0FF : 0x202040;
	if(y >= 12 && y < 32 && x >= 430 && x < 466) return ((x / 4 + y / 4) & 1) ? 0xFFE040 : 0xD08020;
	if(y >= 190)
	{
		// the road, with stripes that come nearer
		int depth = y - 189, centre = 240 + (x - 240) * 60 / (depth + 20);
		int stripe = ((6000 / depth + frame * 4) / 14) & 1;
		if(centre > 180 && centre < 300) return (centre > 236 && centre < 244 && stripe) ? 0xF0F0E0 : blend(0x505860, 0x30363C, depth, 83);
		return stripe ? 0x3C9A48 : 0x348840;
	}
	if(y >= hill) return blend(0x2E7A50, 0x1E5A3C, y - hill, 60);
	if(y >= far) return blend(0x7A6AA8, 0x5A5890, y - far, 70);
	if(sun < 30 * 30) return 0xFFF4C0;
	if(sun < 44 * 44) return blend(0xFFF4C0, blend(0x3A6AD8, 0xFFA860, y, 190), sun - 900, 44 * 44 - 900);
	return blend(0x3A6AD8, 0xFFA860, y, 190);
}

static void game(const Picture * p, int frame)
{
	int x, y, scale = p->width / 480;
	// what a game leaves beside the colours is anything
	memset(video, 0, (size_t)p->stride * p->height * (p->format == PSP_DISPLAY_PIXEL_FORMAT_8888 ? 4 : 2));
	for(y = 0; y < p->height; y++)
		for(x = 0; x < p->width; x++)
			put(p, x, y, game_colour(x / scale, y / scale, frame));
}

static void save(const Picture * p, const char * folder, const char * name)
{
	char path[512];
	FILE * file;
	int x, y;
	snprintf(path, sizeof(path), "%s/%s.ppm", folder, name);
	file = fopen(path, "wb");
	if(file == NULL) { fail("cannot write the picture", path); return; }
	fprintf(file, "P6\n%d %d\n255\n", p->width, p->height);
	for(y = 0; y < p->height; y++)
	{
		for(x = 0; x < p->width; x++)
		{
			u32 c = get(p, x, y);
			fputc((c >> 16) & 0xFF, file); fputc((c >> 8) & 0xFF, file); fputc(c & 0xFF, file);
		}
	}
	fclose(file);
}

// ---- the GE ----

static struct
{
	int lists, veils, fills, area;	// since the last look (area: the pixels the GE was asked to fill)
	u8 after[VIDEO_SIZE];		// video memory as the last list left it
} ge;

static const void * ge_memory(u32 address)
{
	int i = (int)((address - 0x08900000u) >> 16);
	if(address < 0x08900000u || i >= known_count || (address & 0xFFFF) != 0) { fail("the GE is pointed at memory nobody named", "list"); exit(1); }
	return known[i];
}

int rs_test_ge_draw_sync(int mode) { (void)mode; return ge_busy ? 2 : 0; }
int rs_test_ge_list_sync(int id, int mode) { (void)id; return !ge_stuck ? 0 : (mode == 0) ? (int)0x800201A7 : 2; }
void rs_test_cache(const void * memory, unsigned int size) { (void)memory; (void)size; }

int rs_test_ge_enqueue(const void * list, void * stall, int cbid, PspGeListArgs * arg)
{
	const u32 * word = list;
	Picture p = { -1, 0, 480, 272 };
	u32 pointer = 0xFFFFFFFF, base = 0, corners = 0, type = 0;
	int blending = 0, mode = 0, keep_source = 0, keep_target = 0, finished = 0, n;
	if(stall != NULL || cbid != -1 || arg == NULL || arg->context == NULL) fail("the list is not handed over as agreed (no stall, no callback, the state kept)", "list");
	if(ge_busy) fail("a list while the GE is busy", "list");
	for(n = 0; n < 64; n++, word++)
	{
		u32 command = *word >> 24, value = *word & 0xFFFFFF;
		switch(command)
		{
			case 0x13: if(value != 0) fail("an offset to addresses", "list"); break;
			case 0x9C: pointer = value; break;
			case 0x9D: p.stride = value & 0xFFFF; if(value >> 16) fail("the picture's address has a top byte", "list"); break;
			case 0xD2: p.format = (int)value; break;
			case 0x15: case 0xD4: if(value != 0) fail("the region does not start at the corner", "list"); break;
			case 0x16: case 0xD5: if(value != ((271 << 10) | 479)) fail("the region is not the screen", "list"); break;
			case 0xD6: if(value != 0) fail("depth range", "list"); break;
			case 0xD7: if(value != 0xFFFF) fail("depth range", "list"); break;
			case 0xD3: case 0x17: case 0x1C: case 0x1D: case 0x1E: case 0x1F: case 0x20:
			case 0x22: case 0x23: case 0x24: case 0x25: case 0x27: case 0x28:
				if(value != 0) fail("something is switched on that should be off", "list");
				break;
			case 0xE7: if(value != 1) fail("depth would be written", "list"); break;
			case 0xE8: if(value != 0) fail("colours are masked", "list"); break;
			case 0xE9: if(value != 0xFF) fail("alpha would be written", "list"); break;
			case 0x12: type = value; break;
			case 0x21: blending = (int)value; break;
			case 0xDF: mode = (int)value; break;
			case 0xE0: keep_source = (int)(value & 0xFF); if(value != (value & 0xFF) * 0x010101u) fail("a coloured blend factor", "list"); break;
			case 0xE1: keep_target = (int)(value & 0xFF); if(value != (value & 0xFF) * 0x010101u) fail("a coloured blend factor", "list"); break;
			case 0x10: base = value; break;
			case 0x01: corners = ((base << 8) & 0xFF000000u) | value; break;
			case 0x04:
			{
				const struct { u32 colour; s16 x, y, z, unused; } * c = ge_memory(corners);
				int count = (int)(value & 0xFFFF), i, x, y;
				if((value >> 16) != 6) { fail("something other than rectangles", "list"); break; }
				if(type != ((1 << 23) | (7 << 2) | (2 << 7))) fail("the corners are not announced as they lie in memory", "list");
				if(p.format < 0 || p.stride < 480 || pointer == 0xFFFFFFFF) { fail("rectangles before the picture is set", "list"); break; }
				if(blending && mode != (10 | (10 << 4))) fail("a blend other than the fixed one", "list");
				// the test's pictures all start where video memory starts
				if(pointer != 0) { fail("the picture is not where it was said to be", "list"); break; }
				if(count & 1) fail("half a rectangle", "list");
				for(i = 0; i + 1 < count; i += 2)
				{
					u32 colour = c[i + 1].colour;
					u32 rgb = ((colour & 0xFF) << 16) | (colour & 0xFF00) | ((colour >> 16) & 0xFF);
					if(c[i].x < 0 || c[i].y < 0 || c[i + 1].x > 480 || c[i + 1].y > 272 || c[i].x >= c[i + 1].x || c[i].y >= c[i + 1].y)
						fail("a rectangle that is empty or leaves the screen", "list");
					if(blending) ge.veils++; else ge.fills++;
					ge.area += (c[i + 1].x - c[i].x) * (c[i + 1].y - c[i].y);
					for(y = c[i].y; y < c[i + 1].y && y < 272; y++)
					{
						for(x = c[i].x; x < c[i + 1].x && x < 480; x++)
						{
							u32 out = rgb;
							if(x < 0 || y < 0) continue;
							if(blending)
							{
								u32 there = get(&p, x, y);
								int k;
								out = 0;
								for(k = 0; k < 24; k += 8)
								{
									u32 v = (((rgb >> k) & 0xFF) * keep_source + ((there >> k) & 0xFF) * keep_target) / 255;
									out |= (v > 255 ? 255 : v) << k;
								}
							}
							put(&p, x, y, out);
						}
					}
				}
				corners += (u32)count * 12;
				break;
			}
			case 0x0F: finished = 1; break;
			case 0x0C:
				if(!finished) fail("the list ends without saying it is finished", "list");
				ge.lists++;
				memcpy(ge.after, video, VIDEO_SIZE);
				return 1;
			default:
				fail("a command the menu was not known to use", "list");
				printf("        command 0x%02X\n", (unsigned)command);
				break;
		}
	}
	fail("the list does not end", "list");
	return -1;
}

// ---- the menu's buttons ----

static void event(u32 before, u32 after)
{
	handleKeyEvent(before, after);
	now += 30000;
}

static void tap(u32 held, u32 button)
{
	event(held, held | button);
	event(held | button, held);
}

// Writes a text with the buttons, as a player would: the Caps key (L + R + CROSS, '^' here)
// first where a letter is not in the case the keyboard writes
static void type(const char * text)
{
	static const char letters[] = "ABCDEFGHIJKLMNOPQRSTUVWXYZ!?.,^ ";
	static const u32 button[8] = { PSP_CTRL_UP, PSP_CTRL_LEFT, PSP_CTRL_DOWN, PSP_CTRL_RIGHT, PSP_CTRL_TRIANGLE, PSP_CTRL_SQUARE, PSP_CTRL_CROSS, PSP_CTRL_CIRCLE };
	static const u32 held[4] = { 0, PSP_CTRL_LTRIGGER, PSP_CTRL_RTRIGGER, PSP_CTRL_LTRIGGER | PSP_CTRL_RTRIGGER };
	for(; *text != 0; text++)
	{
		char c = *text;
		const char * at;
		if((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z'))
		{
			int capital = (c <= 'Z');
			if(raven_caps != capital) type("^");
			if(!capital) c = (char)(c - ('a' - 'A'));
		}
		at = strchr(letters, c);
		if(at == NULL) continue;
		event(0, held[(at - letters) / 8]);
		tap(held[(at - letters) / 8], button[(at - letters) % 8]);
	}
	event(0, 0);
}

static void clear_line(void)
{
	event(0, PSP_CTRL_SELECT);
	now += 2500000;
	event(PSP_CTRL_SELECT, PSP_CTRL_SELECT);
	event(PSP_CTRL_SELECT, 0);
}

// ---- drawing and checking ----

static const char * folder = ".";

static CANVAS canvas_of(const Picture * p)
{
	CANVAS canvas;
	canvas.width = 480;
	canvas.height = 272;
	canvas.lineWidth = p->stride;
	canvas.pixelFormat = p->format;
	canvas.scale = p->width / 480;
	canvas.buffer = (u32 *)video;
	return canvas;
}

static int pixels_changed(const Picture * p, const u8 * from)
{
	int bytes = (p->format == PSP_DISPLAY_PIXEL_FORMAT_8888) ? 4 : 2, count = 0, i;
	for(i = 0; i < p->stride * p->height; i++) if(memcmp(video + (size_t)i * bytes, from + (size_t)i * bytes, bytes) != 0) count++;
	return count;
}

static u8 before[VIDEO_SIZE];

// One screen: the game's picture, the menu (or the notice) on it, the checks, the file
static void shot(const char * name, int format, int scale, int notice)
{
	static const char * const format_name[4] = { "565", "5551", "4444", "8888" };
	Picture p;
	CANVAS canvas;
	int i, inked;
	p.format = format;
	p.width = 480 * scale;
	p.height = 272 * scale;
	p.stride = (scale == 1) ? 512 : 960;
	canvas = canvas_of(&p);
	game(&p, 0);
	memcpy(before, video, VIDEO_SIZE);
	memset(&ge, 0, sizeof(ge.lists) * 4);
	if(notice) drawNotification(&canvas); else drawInfo(&canvas);
	inked = pixels_changed(&p, ge.lists ? ge.after : before);
	printf("%-22s %-4s x%d  %s  %d veil + %3d fills by the GE (%4.1f screens), %6d pixels by the processor\n", name, format_name[format], scale,
		ge.lists ? "GE       " : "processor", ge.veils, ge.fills, ge.area / (480.0 * 272.0), inked);
	if(ge.lists > 1) fail("more than one list for one picture", name);
	if(!notice && scale == 1 && !ge_busy && in_video_memory)
	{
		// The GE fills what it is asked to, pixel for pixel, also where it has filled before:
		// on a PSP twelve screens of it took 3.3 ms of every picture the game showed.
		if(ge.lists != 1) fail("the GE did not draw the menu (too many rectangles for its list?)", name);
		if(ge.area > 480 * 272 * 5 / 2) fail("the GE is asked to fill more than two and a half screens", name);
	}
	guard(name);
	// Asked again, and again: nothing may change
	memcpy(before, video, VIDEO_SIZE);
	memset(&ge, 0, sizeof(ge.lists) * 4);
	for(i = 0; i < 3; i++) { if(notice) drawNotification(&canvas); else drawInfo(&canvas); }
	if(memcmp(before, video, VIDEO_SIZE) != 0) fail("drawing again changed the picture", name);
	if(ge.lists != 0) fail("drawing again went to the GE", name);
	guard(name);
	save(&p, folder, name);
}

// What changes while the game's picture stands still must look as if drawn on a new picture
static void still(const char * name, void (* change)(void))
{
	static u8 once[VIDEO_SIZE];
	Picture p = { PSP_DISPLAY_PIXEL_FORMAT_8888, 512, 480, 272 };
	CANVAS canvas = canvas_of(&p);
	int i, count = 0, first = -1;
	game(&p, 0);
	drawInfo(&canvas);
	change();
	drawInfo(&canvas);
	memcpy(once, video, VIDEO_SIZE);
	game(&p, 0);
	drawInfo(&canvas);
	// The colours count: what a picture keeps beside them (the fourth byte) is not seen
	for(i = 0; i < 512 * 272; i++)
	{
		if(memcmp(once + i * 4, video + i * 4, 3) == 0) continue;
		if(first < 0) first = i;
		count++;
	}
	if(count != 0)
	{
		fail("a change on a picture that stands still differs from a new picture", name);
		printf("        %d pixels, the first at %d, %d\n", count, first % 512, first / 512);
		{
			char other[64];
			snprintf(other, sizeof(other), "%s-new", name);
			save(&p, folder, other);
		}
		memcpy(before, video, VIDEO_SIZE);
		memcpy(video, once, VIDEO_SIZE);
		save(&p, folder, name);
		memcpy(video, before, VIDEO_SIZE);
	}
	guard(name);
}

static void change_caret(void) { now += 600000; }
static void change_letter(void) { type("K"); }
static void change_message(void) { addChatLog("NOVA", "Back in a minute"); }
static void change_page(void) { event(0, PSP_CTRL_RTRIGGER); }
static void change_hold(void) { hud_exit_held = 1400000; }

static void close_menu(void)
{
	// as main.c does while the menu is closed
	CANVAS none;
	memset(&none, 0, sizeof(none));
	shownotification = 0;
	showservernotification = 0;
	drawNotification(&none);
}

int main(int argc, char ** argv)
{
	Picture p = { PSP_DISPLAY_PIXEL_FORMAT_8888, 512, 480, 272 };
	CANVAS canvas;
	int i;
	if(argc > 1) folder = argv[1];
	memset(video_block, 0xA5, sizeof(video_block));

	// The game alone, to compare with
	game(&p, 0);
	save(&p, folder, "00-game");
	raven_menu_opening();

	// Not in a room
	onlinemode = 0;
	shot("01-offline", PSP_DISPLAY_PIXEL_FORMAT_8888, 1, 0);
	onlinemode = 1;
	setReceptionPercentage(0);
	calibrate = 0;
	shot("02-not-online-yet", PSP_DISPLAY_PIXEL_FORMAT_8888, 1, 0);
	setReceptionPercentage(100);
	calibrate = -1;
	projector = 0;
	shot("03-online", PSP_DISPLAY_PIXEL_FORMAT_8888, 1, 0);
	calibrate = 1;

	// In a room, nothing said yet: the menu, and the chat behind SELECT. Until it is open the
	// buttons write nothing.
	setConnectionStatus(1);
	setUserCount(1);
	shot("04-room", PSP_DISPLAY_PIXEL_FORMAT_8888, 1, 0);
	type("AB");
	if(raven_chat_open) fail("the chat opened without SELECT", "04-room");
	event(0, PSP_CTRL_SELECT);
	event(PSP_CTRL_SELECT, 0);
	if(!raven_chat_open) fail("SELECT did not open the chat", "04-room");
	shot("04b-room-empty", PSP_DISPLAY_PIXEL_FORMAT_8888, 1, 0);

	// Capitals: a message's first letter, then small ones; the Caps key switches them
	tap(0, PSP_CTRL_UP);
	tap(0, PSP_CTRL_UP);
	type("^");
	tap(0, PSP_CTRL_LEFT);
	tap(0, PSP_CTRL_LEFT);
	if(strcmp(raven_test_chat_line(), "AaBB") != 0) fail("not a capital first, then small letters, then the Caps key's", raven_test_chat_line());
	tap(0, PSP_CTRL_SELECT);
	tap(0, PSP_CTRL_SELECT);
	tap(0, PSP_CTRL_LEFT);
	if(strcmp(raven_test_chat_line(), "AaB") != 0) fail("Caps did not stay on", raven_test_chat_line());
	clear_line();
	tap(0, PSP_CTRL_LEFT);
	tap(0, PSP_CTRL_LEFT);
	if(strcmp(raven_test_chat_line(), "Bb") != 0) fail("a cleared line did not start with a capital", raven_test_chat_line());
	tap(0, PSP_CTRL_SELECT);
	tap(0, PSP_CTRL_SELECT);
	type("^");
	tap(0, PSP_CTRL_LEFT);
	tap(0, PSP_CTRL_LEFT);
	if(strcmp(raven_test_chat_line(), "bb") != 0) fail("Caps did not take the first capital away", raven_test_chat_line());
	clear_line();
	type("Give me a sec. OK?");
	if(strcmp(raven_test_chat_line(), "Give me a sec. OK?") != 0) fail("not written as typed", raven_test_chat_line());
	clear_line();
	if(!raven_caps) fail("an emptied line does not start with a capital", "04b-room-empty");

	// Joining a room while the game's picture stands still: what Connect's bar says changes.
	// (Leaving the room closed the chat.)
	setConnectionStatus(0);
	game(&p, 0);
	canvas = canvas_of(&p);
	drawInfo(&canvas);
	if(raven_chat_open) fail("the chat stayed open out of the room", "05-joined-on-a-still-picture");
	setConnectionStatus(1);
	drawInfo(&canvas);
	guard("05-joined-on-a-still-picture");
	save(&p, folder, "05-joined-on-a-still-picture");
	tap(0, PSP_CTRL_SELECT);

	// A chat
	setUserCount(3);
	addChatLog("NOVA", "Ready when you are");
	type("Give me a sec");
	tap(0, PSP_CTRL_START);
	addChatLog("KAI", "I will host. Same room as last time?");
	addChatLog("", "THE LOBBY RESTARTS AT MIDNIGHT");
	addChatLog("NOVA", "Ok \x80");
	addChatLog("SYS", "A NEW PLAYER HAS JOINED THE ROOM. DO YOU WANT TO CONTINUE?");
	type("On my way");
	now = 61000000;
	event(0, PSP_CTRL_LTRIGGER);
	shot("06-room-chat", PSP_DISPLAY_PIXEL_FORMAT_8888, 1, 0);
	shot("07-room-chat-565", PSP_DISPLAY_PIXEL_FORMAT_565, 1, 0);
	shot("08-room-chat-5551", PSP_DISPLAY_PIXEL_FORMAT_5551, 1, 0);
	shot("09-room-chat-4444", PSP_DISPLAY_PIXEL_FORMAT_4444, 1, 0);
	event(0, 0);

	// Changes on a picture that stands still
	still("still-caret", change_caret);
	still("still-letter", change_letter);
	still("still-message", change_message);
	still("still-page", change_page);
	event(0, 0);
	still("still-hold", change_hold);
	hud_exit_held = 0;

	// The last set of letters, a long line, a full chat
	clear_line();
	type("This line is longer than the field it is written in, so its end");
	for(i = 0; i < 4; i++) addChatLog("WWWWWWWW", "WWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWW");
	now = 62000000;
	event(0, PSP_CTRL_LTRIGGER | PSP_CTRL_RTRIGGER);
	battery = 9;
	now += 6000000;
	shot("10-room-full", PSP_DISPLAY_PIXEL_FORMAT_8888, 1, 0);
	event(0, 0);
	battery = 78;
	now += 6000000;

	// START held towards leaving the game, in the chat and out of it
	clear_line();
	hud_exit_held = 1900000;
	shot("11-quitting-chat", PSP_DISPLAY_PIXEL_FORMAT_8888, 1, 0);
	raven_chat_open = 0;
	shot("11-quitting", PSP_DISPLAY_PIXEL_FORMAT_8888, 1, 0);
	hud_exit_held = 0;

	// The menu on L + R + SELECT (ARK as the PSP's only firmware), and on a PSP that names its key HOME
	standalone = 1;
	shot("12-other-menu-key", PSP_DISPLAY_PIXEL_FORMAT_8888, 1, 0);
	standalone = 0;
	model = 1;
	shot("12b-home-key", PSP_DISPLAY_PIXEL_FORMAT_8888, 1, 0);
	model = 8;

	// The GE is busy whenever a new picture comes: the menu waits a few pictures, then the
	// processor draws all of it
	close_menu();
	ge_busy = 1;
	game(&p, 0);
	memcpy(before, video, VIDEO_SIZE);
	canvas = canvas_of(&p);
	for(i = 0; i < 7; i++) drawInfo(&canvas);
	if(memcmp(before, video, VIDEO_SIZE) != 0) fail("drew at once although the GE was only busy", "13-processor");
	shot("13-processor", PSP_DISPLAY_PIXEL_FORMAT_8888, 1, 0);
	shot("14-processor-565", PSP_DISPLAY_PIXEL_FORMAT_565, 1, 0);
	ge_busy = 0;
	close_menu();

	// The GE's list cannot be waited for: that picture is left as it is, and aemu's own menu is
	// shown for as long as the menu stays open
	ge_stuck = 1;
	game(&p, 0);
	canvas = canvas_of(&p);
	drawInfo(&canvas);
	game(&p, 0);
	memcpy(before, video, VIDEO_SIZE);
	memset(&ge, 0, sizeof(ge.lists) * 4);
	canvas = canvas_of(&p);
	drawInfo(&canvas);
	if(ge.lists != 0) fail("went to the GE again after its list could not be waited for", "21-plain");
	if(memcmp(before, video, VIDEO_SIZE) == 0) fail("no menu at all after the GE's list could not be waited for", "21-plain");
	guard("21-plain");
	save(&p, folder, "21-plain");
	ge_stuck = 0;
	close_menu();

	// A picture the GE cannot draw on: one of twice the size (an upscaling plugin), one outside video memory
	shot("15-twice-the-size", PSP_DISPLAY_PIXEL_FORMAT_565, 2, 0);
	close_menu();
	in_video_memory = 0;
	shot("16-not-video-memory", PSP_DISPLAY_PIXEL_FORMAT_8888, 1, 0);
	in_video_memory = 1;
	close_menu();

	// The notices, with the menu closed
	addChatLog("KAI", "ANYONE THERE?");
	showservernotification = 0;
	shot("17-notice", PSP_DISPLAY_PIXEL_FORMAT_8888, 1, 1);
	shot("18-notice-5551", PSP_DISPLAY_PIXEL_FORMAT_5551, 1, 1);
	addChatLog("", "THE LOBBY RESTARTS IN FIVE MINUTES");
	shot("19-notice-lobby", PSP_DISPLAY_PIXEL_FORMAT_8888, 1, 1);
	standalone = 1;
	shot("19b-notice-other-key", PSP_DISPLAY_PIXEL_FORMAT_8888, 1, 1);
	standalone = 0;
	game(&p, 0);
	canvas = canvas_of(&p);
	drawNotification(&canvas);
	// ... and the menu opened on a still picture that has the notice
	canvas = canvas_of(&p);
	drawInfo(&canvas);
	guard("20-menu-over-notice");
	save(&p, folder, "20-menu-over-notice");

	printf(failures ? "\n%d check(s) FAILED\n" : "\nall checks passed\n", failures);
	return failures ? 1 : 0;
}
