# PSP-Connect

Play PSP games' ad-hoc multiplayer over the internet, directly between players, with no third-party server.
Each PSP connects to its owner's PC by USB; the PSP-Connect PC app does the networking. Built on
[aemu](https://github.com/Kethen/aemu) (relay mode) for ARK-4. Part of Raven Suite.

Status: Phase 4 built: one PC hosts, friends join over the internet with a join code (QUIC, router
support with UPnP). Tested on one PC; next: the test with a friend's PC.
Runs next to PSP-Projector (0.3.0 or newer): both share the PSP's USB port.

## Build

Requires Docker Desktop only.

```powershell
.\build.ps1        # PSP + PC parts, unit tests; results in out\
```

`out\PC\PSP-Connect.exe` is the app: one file, with the game server and the PSP files built in.
`pspconnect.exe` is the same in a console window, kept for testing (`--host`, `--join CODE`,
`--check-router`).

## The in-game menu

In a game, the PS button (HOME on a PSP-1000 or 2000) opens PSP-Connect's menu over the game: whether
you are online, who is in the room, the chat with the players there, and the PSP's clock, battery and
volume. The same button closes it; holding START for three seconds quits the game. While the menu is
closed, a small notice at the bottom of the screen tells of a new message.

![The menu: online, in a room, quitting, and the notice](docs/menu.png)

The window on the PC shows the room's chat too, under the list of players, while a PSP is connected:
what is written on this PSP and what the others in the room write. The app reads it out of the PSP's
lobby connection, which passes through it anyway (`pc/app/src/chat.rs`), so it is the same for who
hosts and who joins. A message reaches the players in the same room (ad hoc group), and only if the
game server allows chat: the one PSP-Connect starts does since 0.2.1 (aemu's own setting is off, and
the server then answers "Chat is disabled"). `python tools/chat_test.py` tries it with two pretended
PSPs and the built game server; `PSP-Connect.exe --demo chat` shows the window with a sample chat.

The menu is aemu's, in Raven Suite's look (`psp/aemu/atpro/raven/`): what the buttons do is unchanged.
The PSP's graphics chip draws the veil over the game and every filled area, the processor only the
lettering, so that a game keeps its speed while the menu is open. Two tests draw it without a PSP:

- `tools/hud_preview` builds the menu for the PC, draws every screen of it in each of the PSP's pixel
  formats and checks how it draws (nothing outside the picture, nothing twice, the same result on a
  picture that stands still). `.\build.ps1 psp` runs it; the pictures are in `out\hud-preview`
  (`python tools/hud_preview/to_png.py` makes PNG of them).
- `python tools/hud_ppsspp.py --ppsspp <folder of PPSSPP>` runs `psp/hudtest` in PPSSPP: the menu over
  a small 3D "game", through PPSSPP's graphics chip; the game's picture has to be the same afterwards.

Neither test knows a real PSP's memory rules (the graphics chip may not read the plugin's own memory,
so its commands lie in a small block of the game's). On a PSP, an empty file `pspconnect-menu.log`
in the memory stick's root gets a few lines written into it about the menu's first pictures in each
game: how they were drawn and how long the graphics chip took.

## License

GPL-3.0-or-later (aemu is GPL-3.0). See LICENSE.
