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

// Raven Suite's in-game menu, as PSP-Connect and PSP-Calibrate both show it on the PS (HOME)
// key: the header with the suite's name, a bar for each of the suite's plugins that is in the
// game, a bar with the game and the volume, and the footer with what the buttons do. The
// middle stays empty (PSP-Connect puts its chat there). Each plugin keeps how it draws a
// picture: PSP-Connect in raven/hud_raven.inc, PSP-Calibrate in menu.c.
//
// Which of the two shows: PSP-Connect's while its plugin is in the game (it is there only in a
// game it takes online, and unloads itself in any other), PSP-Calibrate's in every other game.
//
// The same file is in both repositories (PSP-Connect: psp/aemu/atpro/raven/, PSP-Calibrate:
// psp/plugin/raven/), with rsui.c, rsui.h and rsfont.c: a change goes into both.

#include <string.h>
#include <stdio.h>
#include "rsui.h"

// Raven Suite's colours (raven-suite: src/theme.css)
#define INK0 0x07080C
#define INK1 0x0B0D13
#define INK2 0x10131B
#define INK4 0x1E2330
#define LINE 0x21232B		// the theme's line on ink-2
#define LINE2 0x343840		// and the stronger one
#define TEXT 0xEEF0F6
#define TEXT2 0xADB3C4
#define TEXT3 0x7D8498
#define ACCENT 0x8B7CF6		// Raven Suite's violet
#define ACCENT_LIGHT 0xC4B5FD
#define ACCENT_LINE 0x50477A	// four tenths of it on ink
#define ACCENT_SOFT 0x25223C	// a sixth of it on ink
#define OK 0x3DDC97
#define OK_SOFT 0x162F2C
#define WARN 0xF5B942
#define DANGER 0xF4777A
#define QUIET_SOFT 0x1B1E28

// How long START has to be held to leave the game, and from when the menu shows it
#define EXIT_HOLD 3000000
#define EXIT_SHOWN 350000

// What is laid out on the screen
enum
{
	LAYOUT_NONE,
	LAYOUT_MENU,	// header, the plugins, the game and the volume, footer
	LAYOUT_ROOM,	// header, PSP-Connect's chat and the letters, footer
};

// What the footer says the buttons do
enum
{
	RAVEN_KEYS_MENU,	// back to the game
	RAVEN_KEYS_MENU_CHAT,	// back to the game, SELECT opens the chat
	RAVEN_KEYS_CHAT,	// in the chat: back, send, delete
};

typedef struct RavenPlugin
{
	const char * name;
	char label[24];
	u32 dot, soft;	// the colours of its pill
} RavenPlugin;

#define RAVEN_PLUGINS 3

// All that one picture of the menu shows, apart from PSP-Connect's chat
typedef struct RavenMenu
{
	int layout;	// LAYOUT_*
	int keys;	// RAVEN_KEYS_*
	int hour, minute;
	int volume;	// 0 to 30
	int battery;	// in percent, or -1: not shown (a PSP Go)
	unsigned int held;	// START towards leaving, in microseconds
	const char * key;	// the key that opens and closes the menu, as this PSP names it
	const char * game;	// the game's name ("" if it is not known)
	int plugins;
	RavenPlugin plugin[RAVEN_PLUGINS];
} RavenMenu;

typedef struct RavenPanel
{
	short x, y, w, h;
} RavenPanel;

#define PANEL_RADIUS 9
static const RavenPanel raven_header_panel = { 6, 6, 468, 26 };
static const RavenPanel raven_playing_panel = { 6, 217, 468, 22 };
static const RavenPanel raven_footer_panel = { 6, 244, 468, 22 };
// The plugins' bars, one under the other below the header, all as wide as the widest needs
#define PLUGIN_X 6
#define PLUGIN_Y 37
#define PLUGIN_H 22
#define PLUGIN_STEP 27
#define PLUGIN_MIN_W 150

static u32 raven_stamp_add(u32 stamp, u32 value)
{
	return (stamp ^ value) * 16777619u;
}

static u32 raven_stamp_text(u32 stamp, const char * text)
{
	for(; *text != 0; text++) stamp = raven_stamp_add(stamp, (unsigned char)*text);
	return raven_stamp_add(stamp, 0x100);
}

// All that can be seen of the shared parts, as one number: a picture that shows the same
// number already shows the same
static u32 raven_menu_stamp(u32 stamp, const RavenMenu * m)
{
	int i;
	stamp = raven_stamp_add(stamp, m->layout);
	stamp = raven_stamp_add(stamp, m->keys);
	stamp = raven_stamp_add(stamp, m->hour * 60 + m->minute);
	stamp = raven_stamp_add(stamp, m->volume);
	stamp = raven_stamp_add(stamp, m->battery);
	stamp = raven_stamp_add(stamp, (m->held >= EXIT_SHOWN) ? (m->held >> 16) : 0);
	stamp = raven_stamp_text(stamp, m->game);
	for(i = 0; i < m->plugins; i++) stamp = raven_stamp_text(stamp, m->plugin[i].label);
	return raven_stamp_add(stamp, m->plugins);
}

// The marks of a layout: one in the header, one in the middle, one in the footer, in the last
// row of plain panel colour of each. Written after drawing, or looked for.
static int raven_marks(RsScreen * screen, int layout, int write)
{
	int x[3] = { 40, 236, 440 };
	int y[3] = { 30, 0, 264 };
	int i;
	if(layout == LAYOUT_NONE) return 0;
	y[1] = (layout == LAYOUT_ROOM) ? 170 : 237;
	for(i = 0; i < 3; i++)
	{
		if(write) rs_mark(screen, x[i], y[i], INK2);
		else if(!rs_marked(screen, x[i], y[i], INK2)) return 0;
	}
	return 1;
}

static void raven_panel(RsScreen * screen, const RavenPanel * p)
{
	rs_frame(screen, p->x, p->y, p->w, p->h, PANEL_RADIUS, INK2, LINE, RS_GAME);
}

// A bar that is filled as far as `part` of `whole`
static void raven_meter(RsScreen * screen, int x, int y, int w, int part, int whole, u32 color, u32 under)
{
	int filled;
	if(part < 0) part = 0;
	if(part > whole) part = whole;
	filled = (whole > 0) ? (w * part / whole) : 0;
	rs_box(screen, x, y, w, 6, 3, INK4, under);
	if(filled >= 6) rs_box(screen, x, y, filled, 6, 3, color, INK4);
	else if(filled > 0) rs_box(screen, x, y, 6, 6, 3, color, INK4);
}

// A key's cap with its name. Returns its width.
static int raven_cap(RsScreen * screen, int x, int y, const char * key)
{
	int w = rs_width(&rs_font_bold, key) + 10;
	rs_frame(screen, x, y, w, 16, 5, INK4, LINE2, INK2);
	rs_text(screen, &rs_font_bold, x + 5, y + 2, key, TEXT2, INK4);
	return w;
}

// A pill: a dot and a word, with as much room after the word as before the dot
static int raven_pill_width(const char * label)
{
	return rs_width(&rs_font_text, label) + 26;
}

static void raven_pill(RsScreen * screen, int x, int y, const char * label, u32 dot, u32 soft, u32 under)
{
	rs_box(screen, x, y, raven_pill_width(label), 16, 8, soft, under);
	rs_sign(screen, RS_SIGN_DOT, x + 7, y + 5, dot, soft);
	rs_text(screen, &rs_font_text, x + 18, y + 2, label, TEXT, soft);
}

// ---- the header: the suite, the clock and the battery ----

static void raven_header(RsScreen * screen, const RavenMenu * m)
{
	const RavenPanel * p = &raven_header_panel;
	char text[16];
	int w, right = p->x + p->w - 10;

	raven_panel(screen, p);
	rs_tile_at(screen, p->x + 4, p->y + 3, INK2);
	rs_text(screen, &rs_font_title, p->x + 30, p->y + 4, "Raven Suite", TEXT, INK2);

	if(m->battery >= 0)
	{
		int charge = (m->battery > 100) ? 100 : m->battery;
		sprintf(text, "%d%%", charge);
		right -= rs_width(&rs_font_text, text);
		rs_text(screen, &rs_font_text, right, p->y + 7, text, TEXT2, INK2);
		right -= 26;
		rs_frame(screen, right, p->y + 8, 19, 10, 3, INK2, TEXT3, INK2);
		rs_fill(screen, right + 19, p->y + 11, 2, 4, TEXT3);
		w = (15 * charge + 50) / 100;
		if(w > 0) rs_fill(screen, right + 2, p->y + 10, w, 6, (charge > 20) ? TEXT2 : DANGER);
		right -= 12;
	}

	// The PSP's clock
	sprintf(text, "%02d:%02d", m->hour, m->minute);
	right -= rs_width(&rs_font_bold, text);
	rs_text(screen, &rs_font_bold, right, p->y + 7, text, TEXT, INK2);
}

// ---- the plugins of the suite that are in this game, each in a bar of its own ----

static void raven_plugin_add(RavenMenu * m, const char * name, const char * label, u32 dot, u32 soft)
{
	RavenPlugin * g;
	if(m->plugins >= RAVEN_PLUGINS) return;
	g = &m->plugin[m->plugins++];
	g->name = name;
	strncpy(g->label, label, sizeof(g->label) - 1);
	g->label[sizeof(g->label) - 1] = 0;
	g->dot = dot;
	g->soft = soft;
}

static void raven_plugin_bars(RsScreen * screen, const RavenMenu * m)
{
	int i, w = PLUGIN_MIN_W;

	for(i = 0; i < m->plugins; i++)
	{
		int need = 10 + rs_width(&rs_font_text, m->plugin[i].name) + 12 + raven_pill_width(m->plugin[i].label) + 3;
		if(need > w) w = need;
	}
	for(i = 0; i < m->plugins; i++)
	{
		const RavenPlugin * g = &m->plugin[i];
		RavenPanel p = { PLUGIN_X, (short)(PLUGIN_Y + i * PLUGIN_STEP), (short)w, PLUGIN_H };
		raven_panel(screen, &p);
		rs_text(screen, &rs_font_text, p.x + 10, p.y + 5, g->name, TEXT, INK2);
		raven_pill(screen, p.x + p.w - 3 - raven_pill_width(g->label), p.y + 3, g->label, g->dot, g->soft, INK2);
	}
}

// ---- the game, and the volume ----

static void raven_playing(RsScreen * screen, const RavenMenu * m)
{
	const RavenPanel * p = &raven_playing_panel;
	char text[8];
	int x = p->x + 10, right = p->x + p->w - 10, meter;

	raven_panel(screen, p);

	// The PSP's volume (0 to 30), at the right
	sprintf(text, "%d", m->volume);
	right -= rs_width(&rs_font_bold, text);
	rs_text(screen, &rs_font_bold, right, p->y + 5, text, TEXT, INK2);
	meter = right - 10 - 130;
	raven_meter(screen, meter, p->y + 8, 130, m->volume, 30, ACCENT, INK2);
	rs_sign(screen, RS_SIGN_SPEAKER, meter - 16, p->y + 7, TEXT2, INK2);

	if(m->game[0] != 0)
	{
		x = rs_text(screen, &rs_font_text, x, p->y + 5, "Playing", TEXT2, INK2) + 5;
		rs_text_fit(screen, &rs_font_bold, x, p->y + 5, m->game, meter - 28 - x, TEXT, INK2);
	}
}

// ---- the footer: what the buttons do here ----

// A key and what it does. Returns where the next one starts.
static int raven_key(RsScreen * screen, int x, const char * key, const char * does)
{
	int y = raven_footer_panel.y;
	x += raven_cap(screen, x, y + 3, key) + 6;
	return rs_text(screen, &rs_font_text, x, y + 5, does, TEXT2, INK2) + 12;
}

static void raven_footer(RsScreen * screen, const RavenMenu * m)
{
	const RavenPanel * p = &raven_footer_panel;
	const char * quit = (m->keys == RAVEN_KEYS_CHAT) ? "Hold START to quit" : "Hold START to quit the game";
	int x = p->x + 8, right;

	raven_panel(screen, p);

	// START is being held: how far it is from leaving the game
	if(m->held >= EXIT_SHOWN)
	{
		x = rs_text(screen, &rs_font_bold, x + 2, p->y + 5, "Keep holding START to quit the game", TEXT, INK2);
		raven_meter(screen, x + 14, p->y + 8, p->x + p->w - 12 - (x + 14), (int)(m->held / 1000), EXIT_HOLD / 1000, DANGER, INK2);
		return;
	}

	if(m->keys == RAVEN_KEYS_CHAT)
	{
		x = raven_key(screen, x, m->key, "Back");
		x = raven_key(screen, x, "START", "Send");
		x = raven_key(screen, x, "SELECT", "Delete");
	}
	else
	{
		x = raven_key(screen, x, m->key, "Back to the game");
		if(m->keys == RAVEN_KEYS_MENU_CHAT) x = raven_key(screen, x, "SELECT", "Chat");
	}

	// How to leave the game, at the right, in the words there is room for
	right = p->x + p->w - 10 - rs_width(&rs_font_text, quit);
	if(right < x)
	{
		quit = "Hold START: quit";
		right = p->x + p->w - 10 - rs_width(&rs_font_text, quit);
	}
	if(right >= x) rs_text(screen, &rs_font_text, right, p->y + 5, quit, TEXT3, INK2);
}

// One pass over the shared parts of a menu with nothing in the middle
static void raven_menu_parts(RsScreen * screen, const RavenMenu * m)
{
	raven_header(screen, m);
	raven_plugin_bars(screen, m);
	raven_playing(screen, m);
	raven_footer(screen, m);
}

// ---- what the menu finds out about the game and the PSP ----

#ifdef RS_TEST
// The preview's stand-ins (tools/hud_preview)
extern int rs_test_module(const char * name);
extern int rs_test_calibrate(void);
extern int rs_test_sfo(char * buffer, int size);
extern const char * rs_test_image(void);
#define raven_module(name) rs_test_module(name)
#else
#include <pspsdk.h>
#include <psploadcore.h>
#include <pspiofilemgr.h>
#include <pspinit.h>
#include "systemctrl.h"

// Whether a module of that name is in memory
static int raven_module(const char * name)
{
	return sceKernelFindModuleByName(name) != NULL;
}
#endif

// What PSP-Calibrate does in this game: -1 it is not there, 0 it is there and corrects
// nothing (no calibration, or none that fits), 1 it corrects the stick. It answers through
// its library RavenSuite (from 0.3.0); one from before is there, and taken to correct.
static int raven_calibrate(void)
{
#ifdef RS_TEST
	return rs_test_calibrate();
#else
	int (* state)(void);
	if(!raven_module("PSPCalibrate")) return -1;
	state = (int (*)(void))sctrlHENFindFunction("PSPCalibrate", "RavenSuite", 0x00000001);
	return (state != NULL) ? (state() != 0) : 1;
#endif
}

// The suite's plugins that are in this game, apart from PSP-Connect (which adds itself): looked
// for at most once a second (`now` in microseconds), as the menu draws many pictures
static int raven_seen_calibrate = -1;
static int raven_seen_project = 0;
static u32 raven_seen_at = 0;
static int raven_seen_once = 0;

static void raven_look_for_plugins(u32 now)
{
#ifndef RS_TEST
	if(raven_seen_once && now - raven_seen_at < 1000000) return;
#endif
	raven_seen_once = 1;
	raven_seen_at = now;
	raven_seen_calibrate = raven_calibrate();
	raven_seen_project = raven_module("PSPProjector");
}

static void raven_find_calibrate(RavenMenu * m)
{
	if(raven_seen_calibrate > 0) raven_plugin_add(m, "Calibrate", "Active", OK, OK_SOFT);
	else if(raven_seen_calibrate == 0) raven_plugin_add(m, "Calibrate", "Not calibrated", TEXT3, QUIET_SOFT);
}

static void raven_find_project(RavenMenu * m)
{
	if(raven_seen_project) raven_plugin_add(m, "Project", "Active", OK, OK_SOFT);
}

// The game's name, from its PARAM.SFO, read once (raven_game_read) and kept
static char raven_game_name[64];
static int raven_game_known = 0;

// The letter at in[*i] (UTF-8), *i moved past it; -1 where the bytes are not one
static int raven_utf8(const unsigned char * in, int length, int * i)
{
	int c = in[*i], more, k;
	if(c < 0x80) { (*i)++; return c; }
	if(c >= 0xC2 && c <= 0xDF) { more = 1; c &= 0x1F; }
	else if(c >= 0xE0 && c <= 0xEF) { more = 2; c &= 0x0F; }
	else if(c >= 0xF0 && c <= 0xF4) { more = 3; c &= 0x07; }
	else return -1;
	if(*i + more >= length) return -1;
	for(k = 1; k <= more; k++)
	{
		if((in[*i + k] & 0xC0) != 0x80) return -1;
		c = (c << 6) | (in[*i + k] & 0x3F);
	}
	*i += 1 + more;
	return c;
}

// A letter in the menu's letters (ASCII): "" for the marks ™ ® ©, plain quotes and dashes,
// accented letters without their accents, Roman numerals and ∞ spelled out, full-width letters
// as the usual ones. NULL where the menu has nothing for it.
static const char * raven_plain_letter(int c, char * one)
{
	static const char * const roman[12] = { "I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX", "X", "XI", "XII" };
	static const char latin[] = "AAAAAAACEEEEIIIIDNOOOOOxOUUUUYTsaaaaaaaceeeeiiiidnooooo/ouuuuyty";
	one[1] = 0;
	if(c < 0x20 || c == 0x7F || c == 0xA0 || c == 0x3000) return " ";
	if(c < 0x7F) { one[0] = (char)c; return one; }
	if(c == 0xA9 || c == 0xAE || c == 0x2122) return "";
	if(c == 0xC6) return "AE";
	if(c == 0xE6) return "ae";
	if(c == 0xDF) return "ss";
	if(c >= 0xC0 && c <= 0xFF) { one[0] = latin[c - 0xC0]; return one; }
	if(c >= 0x2010 && c <= 0x2015) return "-";
	if(c >= 0x2018 && c <= 0x201B) return "'";
	if(c >= 0x201C && c <= 0x201F) return "\"";
	if(c == 0x2026) return "...";
	if(c >= 0x2160 && c <= 0x216B) return roman[c - 0x2160];
	if(c >= 0x2170 && c <= 0x217B) return roman[c - 0x2170];
	if(c == 0x221E) return " Infinity";
	if(c >= 0xFF01 && c <= 0xFF5E) { one[0] = (char)(c - 0xFEE0); return one; }
	return NULL;
}

// A UTF-8 name in the menu's letters (raven_plain_letter). 0 if a letter is left that the menu
// does not have; with `start`, the part before that letter instead, where it has three letters
// or digits.
static int raven_plain_name(char * out, int size, const unsigned char * in, int length, int start)
{
	int i = 0, n = 0, letters = 0, whole = 1;
	char one[2];
	while(i < length && in[i] != 0)
	{
		int c = raven_utf8(in, length, &i);
		const char * put = (c < 0) ? NULL : raven_plain_letter(c, one);
		if(put == NULL) { whole = 0; break; }
		for(; *put != 0; put++)
		{
			char p = *put;
			if(p == ' ' && (n == 0 || out[n - 1] == ' ')) continue;
			if(n >= size - 1) continue;
			out[n++] = p;
			if((p >= '0' && p <= '9') || ((p | 0x20) >= 'a' && (p | 0x20) <= 'z')) letters++;
		}
	}
	if(!whole)
	{
		// What the cut leaves at the end (BLUE ROSES～妖精… is BLUE ROSES)
		while(n > 0 && strchr(" -~:/([", out[n - 1]) != NULL) n--;
		if(!start || letters < 3) n = 0;
	}
	while(n > 0 && out[n - 1] == ' ') n--;
	out[n] = 0;
	return n > 0;
}

static u32 raven_u32(const unsigned char * p)
{
	return p[0] | (p[1] << 8) | (p[2] << 16) | ((u32)p[3] << 24);
}

// The value of `key` in a PARAM.SFO, and its length; NULL if it has none
static const unsigned char * raven_sfo_value(const unsigned char * sfo, int size, const char * key, int * length)
{
	u32 keys, values, count, i;
	if(size < 20 || sfo[0] != 0 || sfo[1] != 'P' || sfo[2] != 'S' || sfo[3] != 'F') return NULL;
	keys = raven_u32(sfo + 8);
	values = raven_u32(sfo + 12);
	count = raven_u32(sfo + 16);
	if(count > 64 || 20 + count * 16 > (u32)size) return NULL;
	for(i = 0; i < count; i++)
	{
		const unsigned char * e = sfo + 20 + i * 16;
		u32 name = keys + (e[0] | (e[1] << 8)), len = raven_u32(e + 4), at = values + raven_u32(e + 12);
		if(name >= (u32)size || at >= (u32)size || len > (u32)size - at) continue;
		if(strncmp((const char *)sfo + name, key, (u32)size - name) != 0) continue;
		*length = (int)len;
		return sfo + at;
	}
	return NULL;
}

#ifndef RS_TEST
// The running game's PARAM.SFO into `buffer`: a disc's (or a disc image's), or the one in the
// EBOOT.PBP the PSP started. Its size, or 0.
static int raven_read_sfo(char * buffer, int size)
{
	const char * path = sceKernelInitFileName();
	unsigned char head[40];
	int file, n = 0;
	u32 at, end;

	if(path == NULL || strncmp(path, "disc0:", 6) == 0)
	{
		file = sceIoOpen("disc0:/PSP_GAME/PARAM.SFO", PSP_O_RDONLY, 0);
		if(file < 0) return 0;
		n = sceIoRead(file, buffer, size);
		sceIoClose(file);
		return (n > 0) ? n : 0;
	}
	file = sceIoOpen(path, PSP_O_RDONLY, 0);
	if(file < 0) return 0;
	if(sceIoRead(file, head, sizeof(head)) == (int)sizeof(head) && head[1] == 'P' && head[2] == 'B' && head[3] == 'P')
	{
		at = raven_u32(head + 8);
		end = raven_u32(head + 12);
		if(end > at && end - at <= (u32)size && sceIoLseek32(file, (int)at, PSP_SEEK_SET) == (int)at)
			n = sceIoRead(file, buffer, (int)(end - at));
	}
	sceIoClose(file);
	return (n > 0) ? n : 0;
}

// The disc image (ISO) the game runs from, as ARK-4 has it (sctrlSEGetUmdFile); NULL where the
// game is not one
static const char * raven_image(void)
{
	const char * (*get)(void);
	const char * started = sceKernelInitFileName();
	if(started == NULL || strncmp(started, "disc0:", 6) != 0) return NULL;
	get = (const char * (*)(void))sctrlHENFindFunction("SystemControl", "SystemCtrlForKernel", 0x8E9921BA);
	if(get == NULL) get = (const char * (*)(void))sctrlHENFindFunction("SystemControl", "SystemCtrlForKernel", 0x0BB956AC);
	return (get != NULL) ? get() : NULL;
}
#else
#define raven_image() rs_test_image()
#endif

// The disc image's file name, without its folder and file type: the name the game was given,
// for a title the menu cannot show
static int raven_image_name(char * out, int size)
{
	const char * path = raven_image();
	const char * name, * end;
	if(path == NULL || path[0] == 0) return 0;
	name = strrchr(path, '/');
	name = (name != NULL) ? name + 1 : path;
	end = strrchr(name, '.');
	if(end == NULL || end == name) end = name + strlen(name);
	return raven_plain_name(out, size, (const unsigned char *)name, (int)(end - name), 0);
}

// Finds out the game's name, once: from the plugin's own thread, before the menu first shows
// (it reads a file, which can take a moment on a disc). Where the title has letters the menu
// does not have (Japanese), the disc image's file name, else the title's start, else the
// game's disc ID.
static void raven_game_read(void)
{
	static char sfo[4096];
	const unsigned char * value;
	int size, length;

	if(raven_game_known) return;
	raven_game_known = 1;
#ifdef RS_TEST
	size = rs_test_sfo(sfo, sizeof(sfo));
#else
	{
		u32 k1 = pspSdkSetK1(0);
		size = raven_read_sfo(sfo, sizeof(sfo));
		pspSdkSetK1(k1);
	}
#endif
	value = raven_sfo_value((const unsigned char *)sfo, size, "TITLE", &length);
	if(value != NULL && raven_plain_name(raven_game_name, sizeof(raven_game_name), value, length, 0)) return;
	if(raven_image_name(raven_game_name, sizeof(raven_game_name))) return;
	if(value != NULL && raven_plain_name(raven_game_name, sizeof(raven_game_name), value, length, 1)) return;
	value = raven_sfo_value((const unsigned char *)sfo, size, "DISC_ID", &length);
	if(value == NULL || !raven_plain_name(raven_game_name, sizeof(raven_game_name), value, length, 0)) raven_game_name[0] = 0;
}
