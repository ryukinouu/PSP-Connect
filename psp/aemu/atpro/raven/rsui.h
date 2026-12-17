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

// Drawing in Raven Suite's look, on top of a game's picture: a veil over the game, panels with
// round corners, smooth lettering. Used by the in-game menu (hud_raven.inc).
//
// Everything goes straight into the picture the game is about to show, in whichever of the
// PSP's four pixel formats that is.
//
// Who draws. Writing video memory from the processor is slow on a PSP (some tens of
// nanoseconds for each pixel, so a full screen costs most of a frame), and a menu that covers
// the screen would slow the game down. So the big, flat things (the veil, the panels, every
// filled box) are handed to the PSP's graphics chip, the GE, which does them in about a
// millisecond (measured on a PSP-3000: 0.7 ms out of a room; while every panel was still painted
// several times over, that was 1.9 ms, and 3.3 ms in a room),
// and the processor only adds what is small: the lettering, the signs and the soft pixels of
// round corners. That takes two passes over the same drawing code:
//
//     if(rs_ge_begin(&screen))    // the fills are collected ...
//     {
//         draw(&screen);
//         rs_ge_end(&screen);     // ... drawn by the GE, and waited for
//     }
//     draw(&screen);              // the lettering on top (or everything, if the GE was not free)
//
// The GE takes our list only between two lists of the game, with its state saved before and
// put back after (the same way the PSP's own dialogs draw over a game). If it is busy, or the
// picture is not one it can draw on, the processor does all of it, without the veil.
//
// What the GE reads (the list, the rectangles, the saved state) has to lie in the game's
// memory, not in this module's: the GE is not let into the kernel's memory. (The firmware lets
// it in only around lists of its own, and keeps the one list it needs at other times in the
// game's memory too.) A list in the kernel's memory is not read, the GE runs on into whatever
// follows, and the PSP stops. So the module takes a small block from the game's memory when
// the game starts and gives it to rs_ge_memory(); without one the GE is not used.
//
// Drawing twice gives the same picture as drawing once. The menu is asked to draw several
// times for one picture, and on pictures it has drawn on before. Solid things are simply drawn
// again. What is see-through (the veil, the soft edge of a panel that lies on the game's
// picture) changes what is there, and is drawn only on a picture that is "fresh": one the menu
// has not drawn on yet (RsScreen.fresh, see rs_marked).

#ifndef _RSUI_H_
#define _RSUI_H_

#include <psptypes.h>
#include "../draw.h"

// The menu's own measure: the PSP's screen.
#define RS_WIDTH 480
#define RS_HEIGHT 272

// Colours are 0xRRGGBB. As the colour that lies under something, RS_GAME says "the game's
// picture, whatever it is": the soft edges are then mixed with what is there.
#define RS_GAME 0xFF000000u

typedef struct RsGlyph
{
	unsigned short at;	// where its picture starts in the font's bits
	unsigned char w, h;	// size of the picture
	signed char dx, dy;	// from the pen (left, top of the line) to the picture
	unsigned char adv;	// how far the pen moves
} RsGlyph;

typedef struct RsFont
{
	unsigned char line;	// height of a line of it
	unsigned char rise;	// from the top of the line to the baseline
	unsigned char first;	// the first character it has
	unsigned char count;	// how many it has
	const RsGlyph * glyph;
	const unsigned char * bits;
} RsFont;

// Made by tools/make_hud_font.py (rsfont.c)
extern const RsFont rs_font_text;
extern const RsFont rs_font_bold;
extern const RsFont rs_font_title;
extern const RsFont rs_signs;
extern const unsigned char rs_tile[];
extern const unsigned char * const rs_corner[];
#define RS_TILE 20
#define RS_MAX_RADIUS 10

// The signs in rs_signs
enum
{
	RS_SIGN_CROSS,
	RS_SIGN_CIRCLE,
	RS_SIGN_TRIANGLE,
	RS_SIGN_SQUARE,
	RS_SIGN_UP,
	RS_SIGN_LEFT,
	RS_SIGN_DOWN,
	RS_SIGN_RIGHT,
	RS_SIGN_HEART,
	RS_SIGN_SPEAKER,
	RS_SIGN_DOT,
};

// In lettering, this byte is the heart (as in the chat's letters).
#define RS_CHAR_HEART 0x80

// What a pass over the drawing code draws
enum
{
	RS_PASS_ALL,	// everything, by the processor
	RS_PASS_FILL,	// the veil and the fills: collected for the GE
	RS_PASS_INK,	// the rest, by the processor, on what the GE drew
};

typedef struct RsScreen
{
	void * pixels;	// the top left pixel, as the processor reaches it
	u32 address;	// where the game says the picture is
	int stride;	// pixels from one row to the next
	int format;	// PSP_DISPLAY_PIXEL_FORMAT_*
	int scale;	// pixels of the picture for one of the menu's, each way: 1, or 2
	int width;	// how much of the menu's 480 x 272 the picture has room for
	int height;
	int pass;	// RS_PASS_*
	int fresh;	// the game's picture is untouched: see-through things may be drawn
	int cover;	// not fresh, and what the menu left there is in other places: the veil is solid
} RsScreen;

// Takes the picture to draw on. 0 if it cannot be drawn on.
int rs_open(RsScreen * screen, const CANVAS * canvas);

// The block of the game's memory for what the GE reads: RS_GE_MEMORY bytes, starting on a
// line of the processor's cache (a multiple of 64). Given once, when the game starts.
#define RS_GE_MEMORY 16384
void rs_ge_memory(void * memory, unsigned int size);

// A line for the menu's log, with three numbers (see ge_log in rsui.c: written only if
// ms0:/pspconnect-menu.log is there already, and only the first few).
void rs_log(const char * text, u32 a, u32 b, u32 c);
// How many lines were written so far (writing one takes long: what is timed leaves those out)
unsigned int rs_log_lines(void);

// Starts collecting the fills for the GE. 0 if the GE cannot draw them now (it is busy with
// the game's), -1 if it cannot draw on this picture at all: then the processor can draw
// everything in one pass.
int rs_ge_begin(RsScreen * screen);

// Has the GE draw what was collected, and looks until it is done. 1: done, the lettering can
// follow. 0: nothing was drawn (draw everything with the processor). -1: it was not seen to
// finish: leave this picture alone (and the GE is not used again).
int rs_ge_end(RsScreen * screen);

// How long the GE took for the last picture, in microseconds (0 if it drew nothing)
u32 rs_ge_took(void);

// The veil: the game's picture, darkened, as the backdrop of the menu.
void rs_veil(RsScreen * screen, int x, int y, int w, int h);

// A solid rectangle
void rs_fill(RsScreen * screen, int x, int y, int w, int h, u32 color);

// A solid panel with round corners, lying on `under`
void rs_box(RsScreen * screen, int x, int y, int w, int h, int radius, u32 color, u32 under);

// The same with a line around it
void rs_frame(RsScreen * screen, int x, int y, int w, int h, int radius, u32 color, u32 line, u32 under);

// Lettering on a solid colour (or RS_GAME). (x, y) is the left top of the line. Returns where
// the pen ends.
int rs_text(RsScreen * screen, const RsFont * font, int x, int y, const char * text, u32 color, u32 under);

// The same, cut with "..." if it is wider than `room`
int rs_text_fit(RsScreen * screen, const RsFont * font, int x, int y, const char * text, int room, u32 color, u32 under);

// How wide a text is
int rs_width(const RsFont * font, const char * text);

// One of the signs, with its left top at (x, y)
void rs_sign(RsScreen * screen, int sign, int x, int y, u32 color, u32 under);

// PSP-Connect's tile from Raven Suite
void rs_tile_at(RsScreen * screen, int x, int y, u32 under);

// A mark is four pixels of a panel that differ from it by the smallest step a pixel can make:
// nobody sees it, and a game that draws its next picture wipes it. rs_marked tells a picture
// the menu already drew on from a fresh one.
void rs_mark(RsScreen * screen, int x, int y, u32 color);
int rs_marked(const RsScreen * screen, int x, int y, u32 color);

#endif
