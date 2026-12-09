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

// PSP-Connect's in-game menu and its notice of a new message, in Raven Suite's look: the game
// behind a veil, ink panels, the suite's lettering, Connect's violet. This file is part of
// hud.c (it draws what hud.c keeps: the chat, the line being written, the letters on the
// buttons) and takes the place of aemu's drawInfo and drawNotification there. What the buttons
// do is unchanged, and is still in hud.c and main.c.
//
// The menu is asked to draw several times for each picture the game shows, and on pictures it
// has drawn on before (a game that stands still shows the same picture again). rsui.h says how
// that stays right, and who draws what; here it means: every panel lies where marks can tell
// that the menu has been drawn, and nothing is drawn again when nothing has changed.
//
// aemu's own menu (hud.c) is still there, for the one case this one is not made for: a game
// that shows its pictures from within an interrupt, where there is no time to draw much and
// no way to wait for the GE.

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
#define ACCENT 0xA78BFA		// Connect's violet
#define ACCENT_LIGHT 0xC4B5FD
#define ACCENT_LINE 0x50477A	// four tenths of it on ink
#define ACCENT_SOFT 0x25223C	// a sixth of it on ink
#define OK 0x3DDC97
#define OK_SOFT 0x162F2C
#define WARN 0xF5B942
#define DANGER 0xF4777A
#define QUIET_SOFT 0x1B1E28

// The colours of the PSP's own buttons, softened
#define BUTTON_TRIANGLE 0x5FD6A8
#define BUTTON_SQUARE 0xF09AC8
#define BUTTON_CROSS 0x7FA8F8
#define BUTTON_CIRCLE 0xF4777A

// How long START has to be held to leave the game (main.c), and from when the menu shows it
#define EXIT_HOLD 3000000
#define EXIT_SHOWN 350000

// Lines of the chat on screen (the newest ones)
#define RAVEN_LINES 7

// How often the GE may be busy when a new picture comes before the menu does without it
#define RAVEN_PATIENCE 8

// How long START has been held towards leaving the game, in microseconds (main.c)
extern unsigned int hud_exit_held;

// Whether the menu is on the buttons L + R + SELECT rather than on the HOME (PS) key (main.c)
extern int is_ark_standalone();

// Where things stand
enum
{
	RAVEN_OFFLINE,	// the game plays without PSP-Connect
	RAVEN_WAITING,	// the game has not started its multiplayer mode (or the PC is not there)
	RAVEN_ONLINE,	// at the PC's lobby, in no room
	RAVEN_ROOM,	// in a room: there is somebody to talk to
};

// What is laid out on the screen
enum
{
	LAYOUT_NONE,
	LAYOUT_CARD,	// header, a card in the middle, footer
	LAYOUT_ROOM,	// header, the chat, the letters, footer
};

// All that one picture of the menu shows that is not kept in hud.c
typedef struct RavenView
{
	int state;	// RAVEN_*
	int layout;	// LAYOUT_*
	int hour, minute;
	int volume;	// 0 to 30
	int caret;	// the caret of the line being written shows
	unsigned int held;	// START towards leaving, in microseconds
} RavenView;

typedef struct RavenPanel
{
	short x, y, w, h;
} RavenPanel;

#define PANEL_RADIUS 9
static const RavenPanel raven_header_panel = { 6, 6, 468, 26 };
static const RavenPanel raven_footer_panel = { 6, 244, 468, 22 };
static const RavenPanel raven_card_panel = { 80, 62, 320, 140 };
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

static u32 raven_stamp_add(u32 stamp, u32 value)
{
	return (stamp ^ value) * 16777619u;
}

// The marks of a layout: one in each of its three panels, in a row of plain panel colour.
// Written after drawing, or looked for.
static int raven_marks(RsScreen * screen, int layout, int write)
{
	int x[3] = { 40, 236, 440 };
	int y[3] = { 30, 0, 264 };
	int i;
	if(layout == LAYOUT_NONE) return 0;
	y[1] = (layout == LAYOUT_ROOM) ? 170 : 200;
	for(i = 0; i < 3; i++)
	{
		if(write) rs_mark(screen, x[i], y[i], INK2);
		else if(!rs_marked(screen, x[i], y[i], INK2)) return 0;
	}
	return 1;
}

// The mark of a notice: which of the two rows it is in tells the two notices apart
static int raven_notice_mark(RsScreen * screen, int server, int write)
{
	int y = NOTICE_Y + NOTICE_H - (server ? 3 : 2);
	if(write) rs_mark(screen, RS_WIDTH / 2 - 2, y, INK2);
	return write || rs_marked(screen, RS_WIDTH / 2 - 2, y, INK2);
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

// The key the menu is opened and closed with, as this PSP names it
static const char * raven_menu_key(void)
{
	int model;
	if(is_ark_standalone()) return "L+R+SELECT";
	// HOME is written on the first two PSPs; from the PSP-3000 on the key shows PlayStation's sign
	model = sceKernelGetModel();
	return (model == 0 || model == 1) ? "HOME" : "PS";
}

// ---- the header: what this is, where things stand, the clock and the battery ----

static void raven_header(RsScreen * screen, const RavenView * view)
{
	const RavenPanel * p = &raven_header_panel;
	const char * label = "Offline";
	u32 dot = TEXT3, soft = QUIET_SOFT;
	char text[32];
	int x, w, right = p->x + p->w - 10;

	raven_panel(screen, p);
	rs_tile_at(screen, p->x + 4, p->y + 3, INK2);
	x = rs_text(screen, &rs_font_title, p->x + 30, p->y + 4, "PSP-Connect", TEXT, INK2) + 10;

	// Where things stand, as a pill
	if(view->state == RAVEN_ROOM)
	{
		if(usercount > 1) sprintf(text, "%d players in the room", usercount);
		else strcpy(text, "Alone in the room");
		label = text; dot = OK; soft = OK_SOFT;
	}
	else if(view->state == RAVEN_ONLINE) { label = "Online"; dot = ACCENT; soft = ACCENT_SOFT; }
	else if(view->state == RAVEN_WAITING) { label = "Not online yet"; }
	w = rs_width(&rs_font_text, label) + 26;
	rs_box(screen, x, p->y + 5, w, 16, 8, soft, INK2);
	rs_sign(screen, RS_SIGN_DOT, x + 7, p->y + 10, dot, soft);
	rs_text(screen, &rs_font_text, x + 18, p->y + 7, label, TEXT, soft);

	// The battery (a PSP Go's is not shown, as before)
	if(sceKernelGetModel() != 4)
	{
		int charge = (batterycharge < 0) ? 0 : (batterycharge > 100) ? 100 : batterycharge;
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
	sprintf(text, "%02d:%02d", view->hour, view->minute);
	right -= rs_width(&rs_font_bold, text);
	rs_text(screen, &rs_font_bold, right, p->y + 7, text, TEXT, INK2);
}

// ---- the footer: what the buttons do here ----

// A key and what it does. Returns where the next one starts.
static int raven_key(RsScreen * screen, int x, const char * key, const char * does)
{
	int y = raven_footer_panel.y;
	x += raven_cap(screen, x, y + 3, key) + 6;
	return rs_text(screen, &rs_font_text, x, y + 5, does, TEXT2, INK2) + 12;
}

static void raven_footer(RsScreen * screen, const RavenView * view)
{
	const RavenPanel * p = &raven_footer_panel;
	const char * quit = (view->layout == LAYOUT_ROOM) ? "Hold START to quit" : "Hold START to quit the game";
	int x = p->x + 8, right;

	raven_panel(screen, p);

	// START is being held: how far it is from leaving the game
	if(view->held >= EXIT_SHOWN)
	{
		x = rs_text(screen, &rs_font_bold, x + 2, p->y + 5, "Keep holding START to quit the game", TEXT, INK2);
		raven_meter(screen, x + 14, p->y + 8, p->x + p->w - 12 - (x + 14), (int)(view->held / 1000), EXIT_HOLD / 1000, DANGER, INK2);
		return;
	}

	if(view->layout == LAYOUT_ROOM)
	{
		x = raven_key(screen, x, raven_menu_key(), "Back");
		x = raven_key(screen, x, "START", "Send");
		x = raven_key(screen, x, "SELECT", "Delete");
	}
	else x = raven_key(screen, x, raven_menu_key(), "Back to the game");

	// How to leave the game, at the right, in the words there is room for
	right = p->x + p->w - 10 - rs_width(&rs_font_text, quit);
	if(right < x)
	{
		quit = "Hold START: quit";
		right = p->x + p->w - 10 - rs_width(&rs_font_text, quit);
	}
	if(right >= x) rs_text(screen, &rs_font_text, right, p->y + 5, quit, TEXT3, INK2);
}

// ---- the card: there is nobody to talk to yet ----

static void raven_card(RsScreen * screen, const RavenView * view)
{
	const RavenPanel * p = &raven_card_panel;
	const char * head = "Offline";
	const char * first = "This game is playing without PSP-Connect.";
	const char * second = "";
	char text[16];
	int x = p->x + 18;

	if(view->state == RAVEN_WAITING)
	{
		head = "Not online yet";
		first = "PSP-Connect joins in when the game starts";
		second = "its multiplayer mode.";
	}
	else if(view->state == RAVEN_ONLINE)
	{
		head = "Online";
		first = "Create or join a room in the game to play";
		second = "and chat with your friends.";
	}

	raven_panel(screen, p);
	rs_text(screen, &rs_font_title, x, p->y + 16, head, TEXT, INK2);
	rs_text(screen, &rs_font_text, x, p->y + 42, first, TEXT2, INK2);
	rs_text(screen, &rs_font_text, x, p->y + 57, second, TEXT2, INK2);
	rs_fill(screen, x, p->y + 86, p->w - 36, 1, LINE);

	// The PSP's volume (0 to 30)
	rs_sign(screen, RS_SIGN_SPEAKER, x, p->y + 107, TEXT2, INK2);
	rs_text(screen, &rs_font_text, x + 16, p->y + 105, "Volume", TEXT2, INK2);
	raven_meter(screen, x + 70, p->y + 108, 180, view->volume, 30, ACCENT, INK2);
	sprintf(text, "%d", view->volume);
	rs_text(screen, &rs_font_bold, p->x + p->w - 18 - rs_width(&rs_font_bold, text), p->y + 105, text, TEXT, INK2);
}

// ---- the room: the chat, and the letters on the buttons ----

// A line of the chat as hud.c keeps it (in the letters of aemu's own font), for ours
static const char * raven_plain_letters(char * out, const char * in, int size)
{
	static const char plain[] = "EADSZAEANUOS";
	int i;
	for(i = 0; i < size - 1 && in[i] != 0; i++)
	{
		unsigned char c = (unsigned char)in[i];
		if(c >= 0x60 && c <= 0x6B) c = plain[c - 0x60];
		else if(c == 0x6C) c = RS_CHAR_HEART;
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
		const char * name = raven_plain_letters(text, chatlog[i].sender, NICKNAME_TRUNCATE + 1);
		u32 color = ACCENT_LIGHT;
		if(strcmp(name, "ME") == 0) { name = "You"; color = TEXT2; }
		else if(strcmp(name, "SERVER") == 0) { name = "Lobby"; color = WARN; }
		else if(strcmp(name, "SYS") == 0) { name = "Game"; color = TEXT3; }
		rs_text_fit(screen, &rs_font_bold, p->x + 10, y, name, 58, color, INK2);
		rs_text_fit(screen, &rs_font_text, p->x + 74, y, raven_plain_letters(text, chatlog[i].message, sizeof(text)), p->w - 74 - 10, TEXT, INK2);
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
	static const char * const page[4] = { "A - H", "I - P", "Q - X", "Y Z ?!" };
	static const char * const held[4] = { "", "L", "R", "L + R" };
	const RavenPanel * p = &raven_letters_panel;
	const char * hint = "Hold L or R for more letters";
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
		rs_text(screen, font, x + 22 - rs_width(font, page[i]) / 2, p->y + 8, page[i], on ? INK0 : TEXT2, on ? ACCENT : INK4);
		rs_text(screen, &rs_font_text, x + 22 - rs_width(&rs_font_text, held[i]) / 2, p->y + 26, held[i], on ? TEXT : TEXT3, INK2);
	}
	rs_text(screen, &rs_font_text, RS_WIDTH / 2 - rs_width(&rs_font_text, hint) / 2, p->y + 43, hint, TEXT3, INK2);
}

// ---- the menu ----

// One pass over all of the menu
static void raven_menu(RsScreen * screen, const RavenView * view)
{
	rs_veil(screen, 0, 0, RS_WIDTH, RS_HEIGHT);
	raven_header(screen, view);
	if(view->layout == LAYOUT_ROOM)
	{
		raven_chat(screen, view);
		raven_letters(screen);
	}
	else raven_card(screen, view);
	raven_footer(screen, view);
}

// Paint HUD Overlay
void drawInfo(CANVAS * canvas)
{
	RsScreen screen;
	RavenView view;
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
	view.layout = (view.state == RAVEN_ROOM) ? LAYOUT_ROOM : LAYOUT_CARD;
	view.hour = local_time.hour;
	view.minute = local_time.minute;
	view.volume = sceImposeGetParam(PSP_IMPOSE_MAIN_VOLUME);
	// The caret shows for half a second of each
	view.caret = (((u32)sceKernelGetSystemTimeWide()) >> 19) & 1;
	view.held = hud_exit_held;

	// All that can be seen: is it what this picture already shows?
	stamp = raven_stamp_add(stamp, view.state);
	stamp = raven_stamp_add(stamp, usercount);
	stamp = raven_stamp_add(stamp, batterycharge);
	stamp = raven_stamp_add(stamp, view.volume);
	stamp = raven_stamp_add(stamp, view.hour * 60 + view.minute);
	stamp = raven_stamp_add(stamp, (view.held >= EXIT_SHOWN) ? (view.held >> 16) : 0);
	if(view.layout == LAYOUT_ROOM)
	{
		stamp = raven_stamp_add(stamp, phrasepackage * 2 + view.caret);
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
	was = raven_marks(&screen, LAYOUT_ROOM, 0) ? LAYOUT_ROOM : raven_marks(&screen, LAYOUT_CARD, 0) ? LAYOUT_CARD : LAYOUT_NONE;
	if(was != LAYOUT_NONE)
	{
		// The menu is on this picture already
		if(was == view.layout && drawn != NULL && drawn->stamp == stamp) return;
		screen.fresh = 0;
		screen.cover = (was != view.layout);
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

	raven_marks(&screen, view.layout, 1);
	raven_count[raven_processor ? RAVEN_BY_PROCESSOR : RAVEN_BY_GE]++;
	if(raven_told < 2)
	{
		raven_told++;
		rs_log("menu: drawn; by the processor, layout, state", raven_processor, view.layout, view.state);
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
