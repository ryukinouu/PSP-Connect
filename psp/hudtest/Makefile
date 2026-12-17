# PSP-Connect's in-game menu over a game that draws with the GE: a test for PPSSPP
# (see main.c; tools/hud_ppsspp.py runs it). The menu's code is the plugin's own.
TARGET = hudtest
OBJS = main.o hud.o draw.o rsui.o rsfont.o

ATPRO = ../aemu/atpro
vpath %.c $(ATPRO) $(ATPRO)/raven

INCDIR = $(ATPRO)
CFLAGS = -O2 -G0 -Wall -DPSPCONNECT=1 -DRS_TEST=1
ASFLAGS = $(CFLAGS)
LIBS = -lpspgum -lpspgu -lpsprtc -lpsppower -lm

EXTRA_TARGETS = EBOOT.PBP
PSP_EBOOT_TITLE = PSP-Connect Menu Test

PSPSDK = $(shell psp-config --pspsdk-path)
include $(PSPSDK)/lib/build.mak

hud.o: $(ATPRO)/raven/hud_raven.inc $(ATPRO)/raven/rsmenu.inc $(ATPRO)/raven/rsui.h
