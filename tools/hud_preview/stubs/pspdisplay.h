#ifndef PREVIEW_PSPDISPLAY_H
#define PREVIEW_PSPDISPLAY_H
enum
{
	PSP_DISPLAY_PIXEL_FORMAT_565 = 0,
	PSP_DISPLAY_PIXEL_FORMAT_5551,
	PSP_DISPLAY_PIXEL_FORMAT_4444,
	PSP_DISPLAY_PIXEL_FORMAT_8888,
};
int sceDisplayGetMode(int * mode, int * width, int * height);
int sceDisplayGetFrameBuf(void ** address, int * width, int * format, int sync);
#endif
