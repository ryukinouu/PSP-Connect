# PSP-Connect USB Test EBOOT
TARGET = usbtest
OBJS = main.o usblink.o

BUILD_PRX = 1
PSP_FW_VERSION = 660

INCDIR = ../usblink ../aemu/procfw_sdk_prebuilt/include
LIBDIR = ../aemu/procfw_sdk_prebuilt/lib
CFLAGS = -O2 -G0 -Wall -Werror
ASFLAGS = $(CFLAGS)
LIBS = -lpspkubridge -lpspusb

EXTRA_TARGETS = EBOOT.PBP
PSP_EBOOT_TITLE = PSP-Connect USB Test

EXTRA_CLEAN = usblink.S usblink_driver.S

PSPSDK = $(shell psp-config --pspsdk-path)
include $(PSPSDK)/lib/build.mak

# Syscall stubs for usblink.prx's user-mode exports
usblink.S: ../usblink/exports.exp
	psp-build-exports -s $<
