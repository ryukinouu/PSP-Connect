/*
 * This file is part of PSP-Connect.
 *
 * PSP-Connect is free software: you can redistribute it and/or modify
 * it under the terms of the GNU General Public License as published by
 * the Free Software Foundation, either version 3 of the License, or
 * (at your option) any later version.
 *
 * PSP-Connect is distributed in the hope that it will be useful,
 * but WITHOUT ANY WARRANTY; without even the implied warranty of
 * MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the
 * GNU General Public License for more details.
 *
 * You should have received a copy of the GNU General Public License
 * along with PSP-Connect. If not, see <http://www.gnu.org/licenses/>.
 */

// PSP-Connect's in-game menu and its notice of a new message: Raven Suite's menu
// (raven/rsmenu.inc), which PSP-Calibrate shows in other games, with PSP-Connect's chat in the
// middle. This file is part of hud.c (it draws what hud.c keeps: the chat, the line being
// written, the letters on the buttons) and takes the place of aemu's drawInfo and
// drawNotification there. What the buttons do is still in hud.c and main.c; SELECT opens the
// chat while the game is in a room, and the chat closes with the menu.
//
// The menu is asked to draw several times for each picture the game shows, and on pictures it
// has drawn on before (a game that stands still shows the same picture again). rsui.h says how
// that stays right, and who draws what; here it means: every panel lies where marks can tell
// that the menu has been drawn, and nothing is drawn again when nothing has changed.
//
// aemu's own menu (hud.c) is still there, for the one case this one is not made for: a game
// that shows its pictures from within an interrupt, where there is no time to draw much and
// no way to wait for the GE.

#include "rsmenu.inc"

// The colours of the PSP's own buttons, softened
#define BUTTON_TRIANGLE 0x5FD6A8
#define BUTTON_SQUARE 0xF09AC8
#define BUTTON_CROSS 0x7FA8F8
#define BUTTON_CIRCLE 0xF4777A

// Lines of the chat on screen (the newest ones)
#define RAVEN_LINES 7

// How often the GE may be busy when a new picture comes before the menu does without it
#define RAVEN_PATIENCE 8

// How long START has been held towards leaving the game, in microseconds (main.c)
extern unsigned int hud_exit_held;

// Whether the menu is on the buttons L + R + SELECT rather than on the HOME (PS) key (main.c)
extern int is_ark_standalone();

// The chat is open (SELECT, in a room); it closes with the menu (main.c) and when the room is left
int raven_chat_open = 0;

// Capitals in the chat: on for a message's first letter, then off. The Caps key (L + R + CROSS)
// switches them on or off until it is pressed again.
int raven_caps = 1;
static int raven_caps_first = 1;	// on for the first letter only
static int raven_line_was_empty = 1;

// A key of the chat's keyboard other than SPACE: Caps, or what it writes
static void raven_chat_key(int index)
{
	const char * phrase = keyphrases[index];
	int length = strlen(chatline);
	if(strcmp(phrase, "CAPS") == 0)
	{
		raven_caps = !raven_caps;
		raven_caps_first = 0;
		return;
	}
	if(length >= CHAT_TRUNCATE) return;
	strcpy(chatline + length, phrase);
	if(phrase[0] >= 'A' && phrase[0] <= 'Z' && phrase[1] == 0)
	{
		if(!raven_caps) chatline[length] = phrase[0] + ('a' - 'A');
		if(raven_caps_first) raven_caps = raven_caps_first = 0;
	}
}

// After each key: a line that has just been emptied (sent, cleared, deleted) starts again with
// a capital
static void raven_caps_follow(void)
{
	int empty = (chatline[0] == 0);
	if(empty && !raven_line_was_empty) raven_caps = raven_caps_first = 1;
	raven_line_was_empty = empty;
}

#ifdef RS_TEST
const char * raven_test_chat_line(void) { return chatline; }
#endif

// Where things stand
enum
{
	RAVEN_OFFLINE,	// the game plays without PSP-Connect
	RAVEN_WAITING,	// the game has not started its multiplayer mode (or the PC is not there)
	RAVEN_ONLINE,	// at the PC's lobby, in no room
	RAVEN_ROOM,	// in a room: there is somebody to talk to
};

// All that one picture of the menu shows that is not kept in hud.c
typedef struct RavenView
{
	int state;	// RAVEN_*
	int caret;	// the caret of the line being written shows
	RavenMenu m;	// what Raven Suite's menu shows
} RavenView;

static const RavenPanel raven_chat_panel = { 6, 37, 468, 135 };
static const RavenPanel raven_letters_panel = { 6, 177, 468, 62 };
// The notice: as wide as its longer text and the menu's key need, in the middle
#define NOTICE_Y 238
#define NOTICE_H 24

// The pictures the menu drew on last, and what it showed there
typedef struct RavenDrawn
{
	void * pixels;
	u32 stamp;
} RavenDrawn;

static RavenDrawn raven_drawn[4];
static int raven_drawn_next = 0;

// For as long as the menu stays open: aemu's menu is shown (a picture came in an interrupt)
static int raven_plain = 0;
// The same: the processor draws all of it (pictures come while the GE is busy)
static int raven_processor = 0;
// New pictures in a row for which the GE was busy
static int raven_misses = 0;

#ifdef RS_TEST
#define raven_interrupts_on() 1
#else
// Whether interrupts are let through: not in an interrupt handler, nor where a game shut them
// out (logs.c looks at the processor for its own writing, the same way)
extern int is_cpu_intr_enable(void);
#define raven_interrupts_on() (is_cpu_intr_enable() != 0)
#endif

// For the menu's log (rs_log): how the menu was drawn while it was open, and how many of its
// first pictures have been told about
enum { RAVEN_BY_GE, RAVEN_BY_PROCESSOR, RAVEN_BY_AEMU, RAVEN_MISSED, RAVEN_WAYS };
static unsigned int raven_count[RAVEN_WAYS];
static int raven_told = 0;
// ... and what its pictures took, in microseconds: how many were timed, all of them together,
// the longest; the GE's part of that together, and its longest
enum { TIME_PICTURES, TIME_SUM, TIME_LONGEST, TIME_GE_SUM, TIME_GE_LONGEST, TIME_FIGURES };
static u32 raven_time[TIME_FIGURES];

// The mark of a notice: which of the two rows it is in tells the two notices apart
static int raven_notice_mark(RsScreen * screen, int server, int write)
{
	int y = NOTICE_Y + NOTICE_H - (server ? 3 : 2);
	if(write) rs_mark(screen, RS_WIDTH / 2 - 2, y, INK2);
	return write || rs_marked(screen, RS_WIDTH / 2 - 2, y, INK2);
}

// The key the menu is opened and closed with, as this PSP names it
static const char * raven_menu_key(void)
{
	int model;
	if(is_ark_standalone()) return "L+R+SELECT";
	// HOME is written on the first two PSPs; from the PSP-3000 on the key shows PlayStation's sign
	model = sceKernelGetModel();
	return (model == 0 || model == 1) ? "HOME" : "PS";
}

// The menu is about to open (main.c, in the plugin's own thread): what it shows of the game is
// read now, not while a picture of the game waits for it
void raven_menu_opening(void)
{
	raven_game_read();
}

// PSP-Connect's own bar: where things stand
static void raven_find_connect(RavenMenu * m, int state)
{
	char text[24];
	if(state == RAVEN_ROOM)
	{
		if(usercount > 1) sprintf(text, "%d players", usercount);
		else strcpy(text, "Alone in a room");
		raven_plugin_add(m, "Connect", text, OK, OK_SOFT);
	}
	else if(state == RAVEN_ONLINE) raven_plugin_add(m, "Connect", "Online", ACCENT, ACCENT_SOFT);
	else if(state == RAVEN_WAITING) raven_plugin_add(m, "Connect", "Not online yet", TEXT3, QUIET_SOFT);
	else raven_plugin_add(m, "Connect", "Offline", TEXT3, QUIET_SOFT);
}

// ---- the room: the chat, and the letters on the buttons ----

// A line of the chat, for our letters: aemu's letters beyond ASCII made plain, and its heart.
// A sender's name is kept in the letters of aemu's own font (capitals, those letters at
// 0x60 to 0x6C: `font`); a message as it was written, small letters too.
static const char * raven_plain_letters(char * out, const char * in, int size, int font)
{
	static const char plain[] = "EADSZAEANUOS";
	int i;
	for(i = 0; i < size - 1 && in[i] != 0; i++)
	{
		unsigned char c = (unsigned char)in[i];
		if(c >= 0x80 || (font && c >= 0x60 && c <= 0x6C))
		{
			if(c >= 0x80) c = (unsigned char)convertChar(c);
			if(c >= 0x60 && c <= 0x6B) c = plain[c - 0x60];
			else if(c == 0x6C) c = RS_CHAR_HEART;
			else c = '?';
		}
		else if(c < 0x20) c = ' ';
		out[i] = (char)c;
	}
	out[i] = 0;
	return out;
}

static void raven_chat(RsScreen * screen, const RavenView * view)
{
	const RavenPanel * p = &raven_chat_panel;
	char text[CHAT_TRUNCATE + 1];
	int count = 0, i, x, y;
	const char * line = chatline;

	raven_panel(screen, p);

	while(count < CHAT_MAX_LINES && chatlog[count].message[0] != 0) count++;
	if(count == 0)
	{
		const char * head = "No messages yet";
		const char * hint = "Write with the buttons below, and send with START.";
		rs_text(screen, &rs_font_bold, RS_WIDTH / 2 - rs_width(&rs_font_bold, head) / 2, p->y + 42, head, TEXT2, INK2);
		rs_text(screen, &rs_font_text, RS_WIDTH / 2 - rs_width(&rs_font_text, hint) / 2, p->y + 59, hint, TEXT3, INK2);
	}
	for(i = (count > RAVEN_LINES) ? count - RAVEN_LINES : 0, y = p->y + 8; i < count; i++, y += 13)
	{
		const char * name = raven_plain_letters(text, chatlog[i].sender, NICKNAME_TRUNCATE + 1, 1);
		u32 color = ACCENT_LIGHT;
		if(strcmp(name, "ME") == 0) { name = "You"; color = TEXT2; }
		else if(strcmp(name, "SERVER") == 0) { name = "Lobby"; color = WARN; }
		else if(strcmp(name, "SYS") == 0) { name = "Game"; color = TEXT3; }
		rs_text_fit(screen, &rs_font_bold, p->x + 10, y, name, 58, color, INK2);
		rs_text_fit(screen, &rs_font_text, p->x + 74, y, raven_plain_letters(text, chatlog[i].message, sizeof(text), 0), p->w - 74 - 10, TEXT, INK2);
	}

	// The line being written: its end, if it is longer than the field
	x = p->x + 8;
	y = p->y + p->h - 26;
	rs_frame(screen, x, y, p->w - 16, 20, 7, INK1, (chatline[0] != 0) ? ACCENT_LINE : LINE2, INK2);
	x += 9;
	if(chatline[0] == 0) rs_text(screen, &rs_font_text, x + 5, y + 4, "Your message", TEXT3, INK1);
	else
	{
		while(rs_width(&rs_font_text, line) > p->w - 16 - 24) line++;
		x = rs_text(screen, &rs_font_text, x, y + 4, line, TEXT, INK1) + 1;
	}
	if(view->caret) rs_fill(screen, x, y + 4, 1, 12, ACCENT);
}

// One button with what it writes
static void raven_letter(RsScreen * screen, int x, int y, int sign, u32 color, const char * phrase)
{
	rs_frame(screen, x, y, 36, 17, 5, INK4, LINE2, INK2);
	rs_sign(screen, sign, x + 5, y + 4, color, INK4);
	if(strcmp(phrase, "SPACE") == 0)
	{
		// a space bar
		rs_fill(screen, x + 19, y + 7, 1, 4, TEXT);
		rs_fill(screen, x + 19, y + 11, 11, 1, TEXT);
		rs_fill(screen, x + 29, y + 7, 1, 4, TEXT);
	}
	else if(strcmp(phrase, "CAPS") == 0)
	{
		// a Shift arrow, lit while capitals are on
		u32 c = raven_caps ? ACCENT : TEXT;
		int row;
		for(row = 0; row < 5; row++) rs_fill(screen, x + 24 - row, y + 3 + row, 2 * row + 1, 1, c);
		rs_fill(screen, x + 22, y + 8, 5, 5, c);
	}
	else if(phrase[0] >= 'A' && phrase[0] <= 'Z' && phrase[1] == 0 && !raven_caps)
	{
		// the letter as it would be written
		char small[2] = { (char)(phrase[0] + ('a' - 'A')), 0 };
		rs_text_fit(screen, &rs_font_bold, x + 24 - rs_width(&rs_font_bold, small) / 2, y + 2, small, 16, TEXT, INK4);
	}
	else rs_text_fit(screen, &rs_font_bold, x + 24 - rs_width(&rs_font_bold, phrase) / 2, y + 2, phrase, 16, TEXT, INK4);
}

static void raven_letters(RsScreen * screen)
{
	// UP, LEFT, DOWN, RIGHT, TRIANGLE, SQUARE, CROSS, CIRCLE: as the buttons lie on the PSP
	static const signed char place_x[4] = { -18, -56, -18, 20 };
	static const signed char place_y[4] = { 4, 23, 42, 23 };
	static const unsigned char sign[8] = {
		RS_SIGN_UP, RS_SIGN_LEFT, RS_SIGN_DOWN, RS_SIGN_RIGHT,
		RS_SIGN_TRIANGLE, RS_SIGN_SQUARE, RS_SIGN_CROSS, RS_SIGN_CIRCLE };
	static const u32 color[8] = {
		TEXT3, TEXT3, TEXT3, TEXT3,
		BUTTON_TRIANGLE, BUTTON_SQUARE, BUTTON_CROSS, BUTTON_CIRCLE };
	static const char * const page[2][4] = {
		{ "a - h", "i - p", "q - x", "y z ?!" },
		{ "A - H", "I - P", "Q - X", "Y Z ?!" } };
	static const char * const held[4] = { "", "L", "R", "L + R" };
	const RavenPanel * p = &raven_letters_panel;
	const char * hint = "L, R, L + R: more letters, Caps";
	int i;

	raven_panel(screen, p);
	for(i = 0; i < BUTTON_MAPPINGS_ON_SCREEN; i++)
	{
		int centre = (i < 4) ? 78 : 402;
		raven_letter(screen, centre + place_x[i & 3], p->y + place_y[i & 3], sign[i], color[i], keyphrases[BUTTON_MAPPINGS_ON_SCREEN * phrasepackage + i]);
	}

	// The four sets of letters, and how to get at them
	for(i = 0; i < 4; i++)
	{
		int x = 146 + i * 48, on = (i == phrasepackage);
		const RsFont * font = on ? &rs_font_bold : &rs_font_text;
		rs_box(screen, x, p->y + 6, 44, 17, 6, on ? ACCENT : INK4, INK2);
		const char * label = page[raven_caps][i];
		rs_text(screen, font, x + 22 - rs_width(font, label) / 2, p->y + 8, label, on ? INK0 : TEXT2, on ? ACCENT : INK4);
		rs_text(screen, &rs_font_text, x + 22 - rs_width(&rs_font_text, held[i]) / 2, p->y + 26, held[i], on ? TEXT : TEXT3, INK2);
	}
	rs_text(screen, &rs_font_text, RS_WIDTH / 2 - rs_width(&rs_font_text, hint) / 2, p->y + 43, hint, TEXT3, INK2);
}

// ---- the menu ----

// One pass over all of the menu
static void raven_menu(RsScreen * screen, const RavenView * view)
{
	rs_veil(screen, 0, 0, RS_WIDTH, RS_HEIGHT);
	if(view->m.layout == LAYOUT_ROOM)
	{
		raven_header(screen, &view->m);
		raven_chat(screen, view);
		raven_letters(screen);
		raven_footer(screen, &view->m);
	}
	else raven_menu_parts(screen, &view->m);
}

// Paint HUD Overlay
void drawInfo(CANVAS * canvas)
{
	RsScreen screen;
	static RavenView view;	// (not on the game's small kernel stack)
	ScePspDateTime local_time;
	RavenDrawn * drawn = NULL;
	u32 stamp = 2166136261u, k1, began;
	unsigned int lines;
	int was, i;

	// Not in an interrupt: there aemu's menu is drawn, which is a few letters. And then for as
	// long as the menu is open, so that the two do not take turns.
	if(raven_plain || !raven_interrupts_on())
	{
		raven_plain = 1;
		raven_count[RAVEN_BY_AEMU]++;
		drawInfoPlain(canvas);
		return;
	}

	// Opening the menu answers the notices
	shownotification = 0;
	showservernotification = 0;

	if(!rs_open(&screen, canvas)) return;
	began = (u32)sceKernelGetSystemTimeWide();
	lines = rs_log_lines();

	// The battery, every five seconds
	if((sceKernelGetSystemTimeWide() - lastbatteryquery) > 5000000)
	{
		lastbatteryquery = sceKernelGetSystemTimeWide();
		if(scePowerIsBatteryExist()) batterycharge = scePowerGetBatteryLifePercent();
		else batterycharge = 0;
	}
	k1 = pspSdkSetK1(0);
	sceRtcGetCurrentClockLocalTime(&local_time);
	pspSdkSetK1(k1);

	if(!onlinemode) view.state = RAVEN_OFFLINE;
	else if(connected_to_prometheus) view.state = RAVEN_ROOM;
	else view.state = (reception > 0) ? RAVEN_ONLINE : RAVEN_WAITING;
	if(view.state != RAVEN_ROOM) raven_chat_open = 0;
	memset(&view.m, 0, sizeof(view.m));
	view.m.layout = raven_chat_open ? LAYOUT_ROOM : LAYOUT_MENU;
	view.m.keys = raven_chat_open ? RAVEN_KEYS_CHAT : (view.state == RAVEN_ROOM) ? RAVEN_KEYS_MENU_CHAT : RAVEN_KEYS_MENU;
	view.m.hour = local_time.hour;
	view.m.minute = local_time.minute;
	view.m.volume = sceImposeGetParam(PSP_IMPOSE_MAIN_VOLUME);
	// (a PSP Go's battery is not shown, as before)
	view.m.battery = (sceKernelGetModel() == 4) ? -1 : (batterycharge < 0) ? 0 : batterycharge;
	view.m.held = hud_exit_held;
	view.m.key = raven_menu_key();
	view.m.game = raven_game_name;
	raven_look_for_plugins((u32)sceKernelGetSystemTimeWide());
	raven_find_calibrate(&view.m);
	raven_find_connect(&view.m, view.state);
	raven_find_project(&view.m);
	// The caret shows for half a second of each
	view.caret = (((u32)sceKernelGetSystemTimeWide()) >> 19) & 1;

	// All that can be seen: is it what this picture already shows?
	stamp = raven_menu_stamp(stamp, &view.m);
	if(view.m.layout == LAYOUT_ROOM)
	{
		stamp = raven_stamp_add(stamp, phrasepackage * 2 + view.caret + raven_caps * 8);
		for(i = 0; chatline[i] != 0; i++) stamp = raven_stamp_add(stamp, (unsigned char)chatline[i]);
		for(i = 0; i < CHAT_MAX_LINES; i++)
		{
			const char * c;
			for(c = chatlog[i].sender; *c != 0; c++) stamp = raven_stamp_add(stamp, (unsigned char)*c);
			for(c = chatlog[i].message; *c != 0; c++) stamp = raven_stamp_add(stamp, (unsigned char)*c);
			stamp = raven_stamp_add(stamp, 0x100);
		}
	}

	for(i = 0; i < 4; i++) if(raven_drawn[i].pixels == screen.pixels) drawn = &raven_drawn[i];
	was = raven_marks(&screen, LAYOUT_ROOM, 0) ? LAYOUT_ROOM : raven_marks(&screen, LAYOUT_MENU, 0) ? LAYOUT_MENU : LAYOUT_NONE;
	if(was != LAYOUT_NONE)
	{
		// The menu is on this picture already
		if(was == view.m.layout && drawn != NULL && drawn->stamp == stamp) return;
		screen.fresh = 0;
		screen.cover = (was != view.m.layout);
	}
	else if(raven_notice_mark(&screen, 0, 0) || raven_notice_mark(&screen, 1, 0))
	{
		// A notice is on it: that has to go
		screen.fresh = 0;
		screen.cover = 1;
	}

	// The veil and the fills by the GE, if it is free
	if(!raven_processor)
	{
		int taken = rs_ge_begin(&screen);
		if(taken > 0)
		{
			raven_menu(&screen, &view);
			taken = rs_ge_end(&screen);
			if(taken < 0)
			{
				// The GE was not seen to finish. This picture is left as it is, and aemu's
				// menu is shown for as long as this one stays open.
				raven_plain = 1;
				return;
			}
		}
		if(taken > 0) raven_misses = 0;
		else if(taken == 0 && ++raven_misses < RAVEN_PATIENCE)
		{
			raven_count[RAVEN_MISSED]++;
			return;
		}
		else raven_processor = 1;
	}
	// The lettering, or all of it
	raven_menu(&screen, &view);

	raven_marks(&screen, view.m.layout, 1);
	raven_count[raven_processor ? RAVEN_BY_PROCESSOR : RAVEN_BY_GE]++;
	if(raven_told < 2)
	{
		raven_told++;
		rs_log("menu: drawn; by the processor, layout, state", raven_processor, view.m.layout, view.state);
	}
	if(drawn == NULL)
	{
		drawn = &raven_drawn[raven_drawn_next];
		raven_drawn_next = (raven_drawn_next + 1) & 3;
		drawn->pixels = screen.pixels;
	}
	drawn->stamp = stamp;

	if(rs_log_lines() == lines)
	{
		u32 all = (u32)sceKernelGetSystemTimeWide() - began, ge = raven_processor ? 0 : rs_ge_took();
		raven_time[TIME_PICTURES]++;
		raven_time[TIME_SUM] += all;
		if(all > raven_time[TIME_LONGEST]) raven_time[TIME_LONGEST] = all;
		raven_time[TIME_GE_SUM] += ge;
		if(ge > raven_time[TIME_GE_LONGEST]) raven_time[TIME_GE_LONGEST] = ge;
	}
}

// Paint Notification Overlay
void drawNotification(CANVAS * canvas)
{
	static const char * const notice[2] = { "New message", "Notice from the lobby" };
	RsScreen screen;
	int server = showservernotification, key, w, x;

	// The menu is closed: what held while it was open is over
	raven_plain = 0;
	raven_processor = 0;
	raven_misses = 0;

	if(!raven_interrupts_on())
	{
		if(showservernotification || shownotification) drawNotificationPlain(canvas);
		return;
	}
	if(raven_count[RAVEN_BY_GE] | raven_count[RAVEN_BY_PROCESSOR] | raven_count[RAVEN_BY_AEMU])
	{
		rs_log("menu: closed; pictures by the GE, the processor, as aemu's", raven_count[RAVEN_BY_GE], raven_count[RAVEN_BY_PROCESSOR], raven_count[RAVEN_BY_AEMU]);
		if(raven_time[TIME_PICTURES] != 0)
		{
			rs_log("menu: time; pictures, average us, longest us", raven_time[TIME_PICTURES], raven_time[TIME_SUM] / raven_time[TIME_PICTURES], raven_time[TIME_LONGEST]);
			rs_log("menu: GE; missed, average us, longest us", raven_count[RAVEN_MISSED], raven_time[TIME_GE_SUM] / raven_time[TIME_PICTURES], raven_time[TIME_GE_LONGEST]);
		}
		memset(raven_time, 0, sizeof(raven_time));
		memset(raven_count, 0, sizeof(raven_count));
	}
	if(!showservernotification && !shownotification) return;
	if(!rs_open(&screen, canvas)) return;

	// Small enough for the processor, and so drawn in one way wherever it is asked for
	if(raven_notice_mark(&screen, server, 0)) return;
	screen.fresh = !raven_notice_mark(&screen, !server, 0);

	// Both notices are of one size, so that one covers the other
	key = rs_width(&rs_font_bold, raven_menu_key()) + 10;
	w = 24 + rs_width(&rs_font_bold, notice[1]) + 12 + key + 8;
	x = RS_WIDTH / 2 - w / 2;
	rs_frame(&screen, x, NOTICE_Y, w, NOTICE_H, 10, INK2, LINE2, RS_GAME);
	rs_sign(&screen, RS_SIGN_DOT, x + 12, NOTICE_Y + 9, server ? WARN : ACCENT, INK2);
	rs_text(&screen, &rs_font_bold, x + 24, NOTICE_Y + 6, notice[server ? 1 : 0], TEXT, INK2);
	raven_cap(&screen, x + w - 8 - key, NOTICE_Y + 4, raven_menu_key());
	raven_notice_mark(&screen, server, 1);
}
