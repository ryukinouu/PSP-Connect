all:
	mv atpro.prx ../dist/seplugins

TARGET = atpro
OBJS = main.o libs.o hud.o draw.o logs.o imports/sceSuspendForKernel.o

CFLAGS = -Os -G0 -Wall -fno-pic

INCDIR = ../../procfw/include
LIBDIR = ../../procfw/libs

LIBS = -lpspsystemctrl_kernel -lpsppower -lpspwlan -lpsprtc_driver -lpsputility -lpspge_driver

ifeq ($(RELEASE), 1)
CFLAGS += -DRELEASE=1
else
CFLAGS += -DDEBUG=1
endif

ifeq ($(CONFIG_620), 1)
CFLAGS += -DCONFIG_620=1
OBJS += imports/SysMemForKernel620.o
endif

ifeq ($(CONFIG_63X), 1)
CFLAGS += -DCONFIG_63X=1
OBJS += imports/SysMemForKernel63X.o
endif

ifeq ($(CONFIG_660), 1)
CFLAGS += -DCONFIG_660=1
OBJS += imports/SysMemForKernel660.o
endif

CXXFLAGS = $(CFLAGS) -fno-exceptions -fno-rtti
ASFLAGS = $(CFLAGS)

BUILD_PRX = 1
PRX_EXPORTS = exports.exp

USE_KERNEL_LIBC = 1
USE_KERNEL_LIBS = 1

LDFLAGS = -nostartfiles

# PSP-Connect: online over USB instead of Wi-Fi, and the menu in Raven Suite's look
ifeq ($(PSPCONNECT), 1)
CFLAGS += -DPSPCONNECT=1
# sceUsbStart, sceUsbGetState: is the USB cable plugged in when the game starts?
LIBS += -lpspusb
OBJS += raven/rsui.o raven/rsfont.o
hud.o: raven/hud_raven.inc raven/rsmenu.inc raven/rsui.h
main.o: raven/rsui.h
endif

PSPSDK=$(shell psp-config --pspsdk-path)
include $(PSPSDK)/lib/build.mak
