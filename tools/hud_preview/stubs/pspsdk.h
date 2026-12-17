#ifndef PREVIEW_PSPSDK_H
#define PREVIEW_PSPSDK_H
#include <psptypes.h>
typedef struct SceKernelSysClock
{
	u32 low;
	u32 hi;
} SceKernelSysClock;
int sceKernelGetSystemTime(SceKernelSysClock * time);
s64 sceKernelGetSystemTimeWide(void);
static inline unsigned int pspSdkSetK1(unsigned int k1)
{
	(void)k1;
	return 0;
}
#endif
