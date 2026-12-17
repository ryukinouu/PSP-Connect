// Stand-ins for the PSP SDK's headers: just what the menu's code uses, for a build on a PC.
#ifndef PREVIEW_PSPTYPES_H
#define PREVIEW_PSPTYPES_H
#include <stdint.h>
#include <stddef.h>
typedef uint8_t u8;
typedef uint16_t u16;
typedef uint32_t u32;
typedef uint64_t u64;
typedef int8_t s8;
typedef int16_t s16;
typedef int32_t s32;
typedef int64_t s64;
typedef struct ScePspDateTime
{
	unsigned short year, month, day, hour, minute, second;
	unsigned int microsecond;
} ScePspDateTime;
#endif
