# PSP-Connect

Play PSP games' ad-hoc multiplayer over the internet, directly between players, with no third-party server.
Each PSP connects to its owner's PC by USB; the PSP-Connect PC app does the networking. Built on
[aemu](https://github.com/Kethen/aemu) (relay mode) for ARK-4. Part of Raven Suite.

Status: Phase 4 built: one PC hosts, friends join over the internet with a join code (QUIC, router
support with UPnP), or with one click from an invite (friends and invites since 0.4.0). Tested with a
friend's PC: hosting, joining, friends and invites (2026-12-10).
Runs next to PSP-Projector (0.3.0 or newer): both share the PSP's USB port.

## Build

Requires Docker Desktop only.

```powershell
.\build.ps1        # PSP + PC parts, unit tests; results in out\
```

`out\PC\PSP-Connect.exe` is the app: one file, with the game server and the PSP files built in.
`pspconnect.exe` is the same in a console window, kept for testing (`--host`, `--join CODE`,
`--check-router`).

## Friends and invites

The Friends page (the people button at the top right) gives this PC a **friend code** once friends
are switched on with a name. It lists your friends, who is online and what their PSP plays, with
**Invite** next to each one while you host: the invite takes your join code to them, and they join
with one click on the banner it shows. A friend who hosts can be asked for an invite (**Ask to join**).
An invite, an ask or a new friend also flashes the window's taskbar button. Friends add each other:
each adds the other's friend code, and they are friends once both have.

Adding a friend first and inviting friends is **Raven Suite Pro** (`connect.friends`, read from the
hub's entitlement as Raven Suite's `docs/entitlement.md` says, in `pc/app/src/pro.rs`). Everything else
is free: adding back someone who added you, seeing friends online, joining an invite and asking for one.

There is no server. Friends find each other through BitTorrent's Mainline DHT, the public network of
millions of computers that keeps small signed records (BEP 44, at most 1000 bytes, forgotten after
about two hours unless published again), and only once friends are switched on. Each PC has an Ed25519
key in `%LOCALAPPDATA%\PSP-Connect\friends-key.txt`; the friend code is the public key itself
(`PSPF-` and 55 letters and digits, with a check), so it is all a friend needs. Each PC keeps two kinds
of record in the DHT, both signed by its key:

- **Presence** (published every minute while the app runs): the name friends see, the game (the
  product code the PSP logs in to the lobby with, named as the game server names it), whether it
  hosts, the time, and the invites and asks it sends. It is sealed (ChaCha20-Poly1305) with a *circle
  key* that only its friends have. An invite carries the join code sealed again for that friend alone.
- **One record per friend it added**, under a name only the two can work out: the circle key, sealed
  with the key the two share (X25519 of their two keys). Finding the other's record is how a PC knows
  it was added.

A PC reads its friends' presence every 10 seconds while they are online (2 minutes while they are
not): an invite arrives in about 5 to 15 seconds. Removing a friend makes a new circle key, which the
other friends get in their records, so the one removed can no longer read the PC's presence. With no
server to ask, the app checks the Pro entitlement itself. **Remove your friend code** in the menu
deletes the key. The game's own traffic never goes through the DHT.

`pc/app/src/friends.rs` is the records and its thread, `pc/app/src/bin/window/friends_view.rs` what
the page says. Its tests run with records in memory and through a test DHT on the PC; two (ignored
unless asked for) go through the real DHT: `cargo test -p pspconnect --lib -- --ignored real_dht
--nocapture` (on this PC: a record published in about 2 seconds and read in 2.3; two PCs friends in
19 seconds, an invite across in 7 with the test's quicker reading).

![The Friends page while hosting](docs/friends.png)

![An invite, as the friend sees it](docs/invite.png)

`PSP-Connect.exe --demo SCREEN --shot FILE.png` draws any demo screen into a picture without a PSP or
a screen (`friends`, `friends-free`, `friends-off`, `invite`, `ask`, `add-friend` and the others).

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

## Playing with PPSSPP

PPSSPP (1.20.1 or newer) plays in the same rooms as a PSP. PSP-Connect's game server is on the PC at
`127.0.0.1`, and PPSSPP connects to it in relay mode, as the PSP does through the cable. That works
next to a PSP on the same PC (**Play on this PC only**), on the PC that hosts, and on a friend's PC with
no PSP: there PSP-Connect joins the game (with the join code or an invite) and passes ports 27312 and
27313 on `127.0.0.1` through to the host.

In PPSSPP, Settings → Networking:

| Setting | Value |
|---|---|
| Enable networking/WLAN | On |
| Ad hoc server address | **Add server**: `127.0.0.1`, with **Relay server mode** checked |
| Try to use server-provided packet relay | Auto |
| Enable built-in ad hoc server | **On** |
| Enable UPnP | Off |
| Port offset | 10000 (what PSP-Connect's PSP files use) |

Start PSP-Connect first (and join, on a friend's PC), then the game in PPSSPP. PPSSPP does not use a
server at its own address unless its built-in server is on; with it on, PPSSPP first looks for a
server on port 27312, finds PSP-Connect's and uses that instead of starting its own. Started the other
way round, PPSSPP's own server holds the port: PSP-Connect then says port 27312 is in use (or, when
joining, takes other ports that PPSSPP does not look at), and games in PPSSPP show "failed to restore
default network settings".

Tried with BlazBlue: Continuum Shift II, PPSSPP 1.20.4 against a PSP-3000 on the same PC.

## License

Copyright (C) 2026 Mahir Hassan. PSP-Connect is free software: you can share and change it under the GNU General Public License, version 3 or
(at your option) any later version. See [LICENSE](LICENSE). It is built on aemu (GPL-3.0).

The licence covers the code, not the Raven Suite name, the raven logo or the apps' names and
icons: see [TRADEMARKS.md](TRADEMARKS.md).
