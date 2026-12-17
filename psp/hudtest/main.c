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

// PSP-Connect's in-game menu over a game that draws with the GE: a test to run in PPSSPP
// (tools/hud_ppsspp.py does that, with PPSSPP's software renderer, and looks at the results).
//
// The "game" here is a turning, textured cube. Like a real game it sets most of the GE's
// state once and counts on it staying: depth test, texture, culling, the matrices of the
// camera. The menu's own code (../aemu/atpro: hud.c, raven/) is built in as it is in the
// plugin and asked to draw on each picture before it is shown, as the plugin is.
//
// For each of the four pixel formats a game can use, pictures are saved to shots/:
//
//     before   the game alone
//     menu     the menu on it, in a room with a chat
//     after    the game alone again
//     notice   the notice of a new message on it
//     later    the game alone once more
//
// All but "menu" are taken at the same turn of the cube. "after" and "later" have to be
// "before" to the last pixel: then drawing the menu through the GE left nothing of itself in
// the GE's state. done.txt is written last.

#include <pspkernel.h>
#include <pspdisplay.h>
#include <pspgu.h>
#include <pspgum.h>
#include <pspge.h>
#include <pspctrl.h>
#include <stdio.h>
#include <string.h>
#include "hud.h"

PSP_MODULE_INFO("PSPConnectHudTest", 0, 1, 0);
PSP_MAIN_THREAD_ATTR(THREAD_ATTR_USER | THREAD_ATTR_VFPU);

#define STRIDE 512
#define WIDTH 480
#define HEIGHT 272

// ---- what the plugin and the PSP's kernel give the menu ----

int onlinemode = 1;
unsigned int hud_exit_held = 0;
extern int shownotification, showservernotification;
void setReceptionPercentage(int percentage);

int is_ark_standalone() { return 0; }
int sceKernelGetModel(void) { return 8; }
int sceImposeGetParam(int param) { (void)param; return 21; }

// Raven Suite's menu: the suite's other plugins (Calibrate is in the game), the game's name,
// and the chat, opened as SELECT does
int rs_test_module(const char * name) { (void)name; return 0; }
int rs_test_calibrate(void) { return 1; }
int rs_test_sfo(char * buffer, int size) { (void)buffer; (void)size; return 0; }
const char * rs_test_image(void) { return NULL; }
extern int raven_chat_open;

// ---- the menu's test hooks: here the PSP is (PPSSPP's) real one ----

void * rs_test_pixels(void * buffer) { return (void *)((u32)buffer | 0x40000000); }
u32 rs_test_address(const void * memory) { return (u32)memory; }
int rs_test_ge_enqueue(const void * list, void * stall, int cbid, PspGeListArgs * arg) { return sceGeListEnQueue(list, stall, cbid, arg); }
int rs_test_ge_list_sync(int id, int mode) { return sceGeListSync(id, mode); }
int rs_test_ge_draw_sync(int mode) { return sceGeDrawSync(mode); }
void rs_test_cache(const void * memory, unsigned int size) { sceKernelDcacheWritebackRange(memory, size); }

// ---- the game ----

static unsigned int __attribute__((aligned(16))) list[32768];
static unsigned int __attribute__((aligned(16))) texture[64 * 64];

struct Vertex
{
	float u, v;
	unsigned int color;
	float x, y, z;
};

static struct Vertex __attribute__((aligned(16))) cube[12 * 3] =
{
	{0, 0, 0xff7f0000, -1, -1,  1}, {1, 0, 0xff7f0000, -1,  1,  1}, {1, 1, 0xff7f0000,  1,  1,  1},
	{0, 0, 0xff7f0000, -1, -1,  1}, {1, 1, 0xff7f0000,  1,  1,  1}, {0, 1, 0xff7f0000,  1, -1,  1},
	{0, 0, 0xff7f0000, -1, -1, -1}, {1, 0, 0xff7f0000,  1, -1, -1}, {1, 1, 0xff7f0000,  1,  1, -1},
	{0, 0, 0xff7f0000, -1, -1, -1}, {1, 1, 0xff7f0000,  1,  1, -1}, {0, 1, 0xff7f0000, -1,  1, -1},
	{0, 0, 0xff007f00,  1, -1, -1}, {1, 0, 0xff007f00,  1, -1,  1}, {1, 1, 0xff007f00,  1,  1,  1},
	{0, 0, 0xff007f00,  1, -1, -1}, {1, 1, 0xff007f00,  1,  1,  1}, {0, 1, 0xff007f00,  1,  1, -1},
	{0, 0, 0xff007f00, -1, -1, -1}, {1, 0, 0xff007f00, -1,  1, -1}, {1, 1, 0xff007f00, -1,  1,  1},
	{0, 0, 0xff007f00, -1, -1, -1}, {1, 1, 0xff007f00, -1,  1,  1}, {0, 1, 0xff007f00, -1, -1,  1},
	{0, 0, 0xff00007f, -1,  1, -1}, {1, 0, 0xff00007f,  1,  1, -1}, {1, 1, 0xff00007f,  1,  1,  1},
	{0, 0, 0xff00007f, -1,  1, -1}, {1, 1, 0xff00007f,  1,  1,  1}, {0, 1, 0xff00007f, -1,  1,  1},
	{0, 0, 0xff00007f, -1, -1, -1}, {1, 0, 0xff00007f, -1, -1,  1}, {1, 1, 0xff00007f,  1, -1,  1},
	{0, 0, 0xff00007f, -1, -1, -1}, {1, 1, 0xff00007f,  1, -1,  1}, {0, 1, 0xff00007f,  1, -1, -1},
};

// Where the two pictures lie in video memory, and which one the game draws next
static u32 picture_size;
static u32 drawing;

static void game_start(int format)
{
	int x, y;
	for(y = 0; y < 64; y++)
		for(x = 0; x < 64; x++)
			texture[y * 64 + x] = (((x >> 3) ^ (y >> 3)) & 1) ? 0xffffffff : 0xff60c0ff;
	sceKernelDcacheWritebackAll();

	picture_size = STRIDE * HEIGHT * ((format == GU_PSM_8888) ? 4 : 2);
	drawing = 0;

	sceGuInit();
	sceGuStart(GU_DIRECT, list);
	sceGuDrawBuffer(format, (void *)0, STRIDE);
	sceGuDispBuffer(WIDTH, HEIGHT, (void *)picture_size, STRIDE);
	sceGuDepthBuffer((void *)(picture_size * 2), STRIDE);
	sceGuOffset(2048 - (WIDTH / 2), 2048 - (HEIGHT / 2));
	sceGuViewport(2048, 2048, WIDTH, HEIGHT);
	sceGuDepthRange(65535, 0);
	sceGuScissor(0, 0, WIDTH, HEIGHT);
	sceGuEnable(GU_SCISSOR_TEST);
	// From here on: set once, never again
	sceGuDepthFunc(GU_GEQUAL);
	sceGuEnable(GU_DEPTH_TEST);
	sceGuFrontFace(GU_CW);
	sceGuShadeModel(GU_SMOOTH);
	sceGuEnable(GU_CULL_FACE);
	sceGuEnable(GU_TEXTURE_2D);
	sceGuEnable(GU_CLIP_PLANES);
	sceGuTexMode(GU_PSM_8888, 0, 0, 0);
	sceGuTexImage(0, 64, 64, 64, texture);
	sceGuTexFunc(GU_TFX_ADD, GU_TCC_RGB);
	sceGuTexEnvColor(0xffff00);
	sceGuTexFilter(GU_NEAREST, GU_NEAREST);
	sceGuTexScale(1.0f, 1.0f);
	sceGuTexOffset(0.0f, 0.0f);
	sceGuAmbientColor(0xffffffff);
	sceGumMatrixMode(GU_PROJECTION);
	sceGumLoadIdentity();
	sceGumPerspective(75.0f, 16.0f / 9.0f, 0.5f, 1000.0f);
	sceGumMatrixMode(GU_VIEW);
	sceGumLoadIdentity();
	sceGuFinish();
	sceGuSync(0, 0);
	sceDisplayWaitVblankStart();
	sceGuDisplay(GU_TRUE);
}

// One picture of the game: the cube at one of sixteen turns
static void game_draw(int turn)
{
	ScePspFVector3 away = { 0, 0, -2.5f };
	ScePspFVector3 angle = { turn * (GU_PI / 16.0f), turn * (GU_PI / 8.0f), 0.35f };
	sceGuStart(GU_DIRECT, list);
	sceGuClearColor(0xff7a5a3a);
	sceGuClearDepth(0);
	sceGuClear(GU_COLOR_BUFFER_BIT | GU_DEPTH_BUFFER_BIT);
	sceGumMatrixMode(GU_MODEL);
	sceGumLoadIdentity();
	sceGumTranslate(&away);
	sceGumRotateXYZ(&angle);
	sceGumDrawArray(GU_TRIANGLES, GU_TEXTURE_32BITF | GU_COLOR_8888 | GU_VERTEX_32BITF | GU_TRANSFORM_3D, 12 * 3, 0, cube);
	sceGuFinish();
	sceGuSync(0, 0);
}

// The picture the game has just drawn, as it tells the PSP to show it
static CANVAS game_picture(int format)
{
	CANVAS canvas;
	canvas.width = WIDTH;
	canvas.height = HEIGHT;
	canvas.lineWidth = STRIDE;
	canvas.pixelFormat = format;
	canvas.scale = 1;
	canvas.buffer = (u32 *)((u32)sceGeEdramGetAddr() + drawing);
	return canvas;
}

static void game_show(void)
{
	sceDisplayWaitVblankStart();
	sceGuSwapBuffers();
	drawing = drawing ? 0 : picture_size;
}

// ---- the test ----

static FILE * log_file;

static void save(const CANVAS * canvas, int format, const char * name)
{
	static const char * const format_name[4] = { "565", "5551", "4444", "8888" };
	char path[64];
	FILE * file;
	sprintf(path, "shots/%s-%s.raw", format_name[format], name);
	file = fopen(path, "wb");
	if(file == NULL)
	{
		fprintf(log_file, "cannot write %s\n", path);
		return;
	}
	fwrite((void *)((u32)canvas->buffer | 0x40000000), 1, picture_size, file);
	fclose(file);
	fprintf(log_file, "%s\n", path);
}

int main(void)
{
	int format, frame;

	sceIoMkdir("shots", 0777);
	log_file = fopen("shots/log.txt", "w");

	// In a room, with something said
	setReceptionPercentage(100);
	setConnectionStatus(1);
	setUserCount(2);
	raven_chat_open = 1;
	addChatLog("NOVA", "READY WHEN YOU ARE");
	addChatLog("ME", "GIVE ME A SEC");
	addChatLog("", "THE LOBBY RESTARTS AT MIDNIGHT");
	addChatLog("NOVA", "OK \x80");

	for(format = GU_PSM_5650; format <= GU_PSM_8888; format++)
	{
		game_start(format);
		for(frame = 0; frame < 56; frame++)
		{
			CANVAS canvas;
			game_draw(frame % 16);
			canvas = game_picture(format);
			if(frame == 2) save(&canvas, format, "before");
			if(frame >= 4 && frame < 12)
			{
				// The menu is open. It is asked more than once for a picture, as in the plugin.
				drawInfo(&canvas);
				drawInfo(&canvas);
				if(frame == 6) save(&canvas, format, "menu");
			}
			if(frame == 18) save(&canvas, format, "after");
			if(frame == 30)
			{
				shownotification = 0;
				showservernotification = 0;
				addChatLog("KAI", "ANYONE THERE?");
			}
			if(frame >= 30 && frame < 38)
			{
				drawNotification(&canvas);
				drawNotification(&canvas);
				if(frame == 34) save(&canvas, format, "notice");
			}
			if(frame == 38)
			{
				shownotification = 0;
				showservernotification = 0;
			}
			if(frame == 50) save(&canvas, format, "later");
			game_show();
		}
		sceGuTerm();
	}

	fclose(log_file);
	log_file = fopen("shots/done.txt", "w");
	fprintf(log_file, "done\n");
	fclose(log_file);
	sceKernelExitGame();
	return 0;
}
