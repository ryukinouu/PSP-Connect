# Vendored upstream

This directory is a copy of Kethen/aemu (GPL-3.0), with PSP-Connect's changes committed on top.

| Component | Upstream | Revision |
|---|---|---|
| aemu | https://github.com/Kethen/aemu | f6bc457eca56c4f08cad39aeac80fcc6dce6db6a |
| aemu_postoffice (aemu's submodule) | https://github.com/Kethen/aemu_postoffice | d0787f1a3329a9fd3146a5b3ecc631200e91b00a |

To update: export the new upstream revision over this directory on a separate branch, then merge.

## PSP-Connect changes

Built with `PSPCONNECT=1` (see `tools/build-psp.sh`): the PSP is online through the USB cable and the
PC app (`psp/usblink`) instead of Wi-Fi. Without the flag the code is aemu's.

| Where | Change |
|---|---|
| `Makefile`, `atpro/Makefile`, `pspnet_adhoc/Makefile`, `pspnet_adhocctl/Makefile` | `PSPCONNECT=1` flag; `pspnet_adhocctl` links the usblink import stub |
| `atpro/main.c`, `atpro/exports.exp` | online mode whatever the WLAN switch says; loads `ms0:/kd/usblink.prx` with "auto" (it starts USB itself) before the game loads aemu's modules; game imports of `sceWlanGetSwitchState` answer "on" (`pspconnect_wlan_switch_state`) |
| `pspnet_adhocctl/library/metasock.c` (new) | the lobby connection: usblink channel, or aemu's Wi-Fi socket without the flag |
| `pspnet_adhocctl/library/calls/init.c` | no Wi-Fi or DNS: the lobby opens over USB to 0.0.0.0 ("the PC app's server"); login/session setup factored into `_sendLogin` / `_startLobbySession`; reconnects and rejoins the group if the USB link or the PC app goes away; reception shown as 100% while connected |
| `pspnet_adhocctl/library/calls/{term,scan}.c`, `adhocmode/{create,disconnect}.c` | lobby sends and close go through `metasock.c`; no access point teardown over USB |
| `pspnet_adhoc/library/calls/pdp/create.c` | `resolve_server_ip` returns 0.0.0.0 (the PC app picks the server) |
| `aemu_postoffice/client/sock_impl_usb.c`, `build_psp_usb.sh` (new) | the relay client's sockets over usblink instead of `sceNetInet` |
| `pspnet_shims/main.c`, `exports.exp`, `Makefile`; `atpro/main.c` | `sceNetGetLocalEtherAddr` answers from the WLAN driver (pspnet has no interface with the chip off, so it failed: BlazBlue CS2 showed "failed to restore default network settings" right after joining a group) |
| `atpro/main.c` (diagnostics) | lists the game's imports in `atpro.log`; WLAN power queries answer "on" |
| `atpro/raven/` (new), `atpro/hud.c`, `atpro/main.c`, `atpro/Makefile` | the in-game menu and the notice of a new message in Raven Suite's look. `raven/hud_raven.inc` is the menu, as a part of `hud.c`; `raven/rsui.c` draws (the veil and all filled areas through the GE, the lettering by the processor); `raven/rsfont.c` is the lettering, made by `tools/make_hud_font.py` from Atkinson Hyperlegible Next (`raven/OFL.txt`). In `hud.c` aemu's `drawInfo` and `drawNotification` stay as `drawInfoPlain` and `drawNotificationPlain`, for pictures shown from within an interrupt; `main.c` tells the menu how long START has been held (`hud_exit_held`), and takes 10 KB from the top of the game's memory when the game starts (`pspconnect_menu_memory`): what the GE reads has to lie there, the GE is not let into the kernel's memory. What the buttons do is aemu's. An empty `ms0:/pspconnect-menu.log` gets a few lines about the menu's first pictures written into it |
