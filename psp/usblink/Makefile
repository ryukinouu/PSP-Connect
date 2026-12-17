# usblink.prx: PSP-Connect USB link (kernel module)
TARGET = usblink
OBJS = main.o driver.o chan.o exports.o

BUILD_PRX = 1
PRX_EXPORTS = exports.exp
USE_KERNEL_LIBC = 1
USE_KERNEL_LIBS = 1

CFLAGS = -Os -G0 -Wall -Werror -fno-pic -fno-builtin-printf
ASFLAGS = $(CFLAGS)

LIBS = -lpspusb -lpspusbbus_driver

PSPSDK = $(shell psp-config --pspsdk-path)
include $(PSPSDK)/lib/build_prx.mak
