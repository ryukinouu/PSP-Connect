#ifndef PREVIEW_PSPGE_H
#define PREVIEW_PSPGE_H
typedef struct PspGeContext
{
	unsigned int context[512];
} PspGeContext;
typedef struct PspGeStack
{
	unsigned int stack[8];
} PspGeStack;
typedef struct PspGeListArgs
{
	unsigned int size;
	PspGeContext * context;
	unsigned int numStacks;
	PspGeStack * stacks;
} PspGeListArgs;
#endif
