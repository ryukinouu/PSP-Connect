# PSP-Connect

Play PSP games' ad-hoc multiplayer over the internet, directly between players, with no third-party server.
Each PSP connects to its owner's PC by USB; the PSP-Connect PC app does the networking. Built on
[aemu](https://github.com/Kethen/aemu) (relay mode) for ARK-4. Part of Raven Suite.

Status: Phase 4 built: one PC hosts, friends join over the internet with a join code (QUIC, router
support with UPnP), with one click from an invite (friends and invites since 0.4.0, free since 1.3.0), or
from the open rooms for the game (Find players, 1.3.0). Tested with a
friend's PC: hosting, joining, friends and invites (2026-12-10).
Runs next to PSP-Projector (0.3.0 or newer): both share the PSP's USB port.
Plug the USB cable in before starting a game. The PSP plugin stays out of a game started without
it entirely (since 1.2.0): it unloads itself, and the game's memory, its own ad-hoc play, the HOME
menu and sleep are as without PSP-Connect.
For Windows, and since 0.5.0 for [Linux and macOS](#linux-and-macos).

## Build

Requires Docker Desktop only.

```powershell
.\build.ps1        # PSP + PC parts, unit tests; results in out\
```

`out\PC\PSP-Connect.exe` is the app: one file, with the game server and the PSP files built in.
`pspconnect.exe` is the same in a console window, kept for testing (`--host`, `--join CODE`,
`--check-router`).

The app for Linux and macOS is built on those systems, from the same engine (`pc/app`, the library
`pspconnect`) with another window around it: `desktop/`, Tauri 2 and Svelte 5, which draws what
`pc/app/src/view.rs` and `friends_view.rs` say, as the Windows window (`pc/app/src/bin/window`)
does. It needs Rust, Node 22, a C++ compiler, and on Linux the packages Tauri builds against
(`libwebkit2gtk-4.1-dev libgtk-3-dev librsvg2-dev libayatana-appindicator3-dev libxdo-dev libssl-dev
patchelf file`). The PSP's files are not built there: they are taken from a release, or from `out\`
of a Windows build.

```sh
unzip PSP-Connect-PSP.zip -d out                  # the PSP's files (from the release; `.\build.ps1 pspzip` makes it)
bash pc/server/build-unix.sh out/server-linux     # the game server; out/server-macos on a Mac
(cd pc && cargo test --workspace)                 # the engine's tests
cd desktop && npm ci
npm run check && npm test && (cd src-tauri && cargo test)
npm run bundle                                    # out/PSP-Connect-linux-x86_64.AppImage, or out/PSP-Connect-macos.zip on a Mac
npm run tauri dev -- -- --demo friends            # the window from source, here with a demo screen
```

## Friends and invites

The Friends page (the people button at the top right) gives this PC a **friend code** once friends
are switched on with a name. It lists your friends, who is online and what their PSP plays, with
**Invite** next to each one while you host: the invite takes your join code to them, and they join
with one click on the banner it shows. A friend who hosts can be asked for an invite (**Ask to join**).
An invite, an ask or a new friend also flashes the window's taskbar button. Friends add each other:
each adds the other's friend code, and they are friends once both have.

Friends are free: adding a friend, seeing friends online, inviting them, asking for an invite and
joining one. (From 0.4.0 to 1.2.0, adding a friend first and inviting were part of Raven Suite Pro.)

There is no server. Friends find each other through BitTorrent's Mainline DHT, the public network of
millions of computers that keeps small signed records (BEP 44, at most 1000 bytes, forgotten after
about two hours unless published again), and only once friends are switched on. Each PC has an Ed25519
key in `friends-key.txt` in PSP-Connect's folder (`%LOCALAPPDATA%\PSP-Connect`; on Linux and macOS
see [below](#linux-and-macos)); the friend code is the public key itself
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
other friends get in their records, so the one removed can no longer read the PC's presence.
**Remove your friend code** in the menu
deletes the key. The game's own traffic never goes through the DHT.

`pc/app/src/friends.rs` is the records and its thread, `pc/app/src/friends_view.rs` what
the page says. Its tests run with records in memory and through a test DHT on the PC; two (ignored
unless asked for) go through the real DHT: `cargo test -p pspconnect --lib -- --ignored real_dht
--nocapture` (on this PC: a record published in about 2 seconds and read in 2.3; two PCs friends in
19 seconds, an invite across in 7 with the test's quicker reading).

![The Friends page while hosting](docs/friends.png)

![An invite, as the friend sees it](docs/invite.png)

`PSP-Connect.exe --demo SCREEN --shot FILE.png` draws any demo screen into a picture without a PSP or
a screen (`friends`, `friends-free`, `friends-off`, `invite`, `ask`, `add-friend`, `your-room`,
`find-players` and the others). On Linux and macOS `--demo SCREEN` shows the same screens in the
window (there is no `--shot`).

## Find players

While a PC hosts and its PSP plays a game, the Friends page shows **Your room**. **List this room** lets
anyone who plays the same game with PSP-Connect find the room and join it without an invite. PSP-Connect
asks first, every time, and says what listing shows:

- The PC's internet address goes into BitTorrent's DHT, where anyone can look it up. An address shows
  roughly where the PC is and its internet provider, and could be used to try to flood the connection.
  It can stay in the DHT for up to half an hour after listing stops, though the room no longer answers.
- People the host does not know can join. They see the name chosen for friends and the internet
  address, and can write in the room's chat.

Listing stops when hosting stops, so it is asked for each time. **Lock** takes no new players (and the
room is no longer found), and **Remove** takes a player out: their address cannot join again until
PSP-Connect closes. Listing, locking and removing are free, and need friends switched on.

**Find players** comes with **Raven Suite Pro**, in PSP-Connect's Pro version, which Raven Suite installs
once Pro is on. While the PC does not host, the page lists the open rooms for the game the PSP plays,
nearest first, each with **Join** (asked first too: the host and the players see your name and internet
address).

There is no server for this either. A listed room is announced in the DHT the way a torrent client says
it has a file (BEP 5's `announce_peer`), under a key made from the game's product code (the first 20
bytes of the SHA-256 of `raven-suite/connect/rooms/1/` and the code), and again every 15 minutes while it
is listed. A finder asks the DHT for the addresses under that key (`get_peers`, at most 40) once a
minute, then asks each address about its room on the QUIC port a join uses (`PSPI` and the version, in
place of a join's hello). The host answers only while the room is listed, not locked and not full: how
many play, and its listing (the host's name, the game and the join code). The finder takes whatever
certificate the host shows and keeps the room only if its join code names that certificate and the
same game, so an address someone else announced, or an answer that is not the host's own, is left out.
Only rooms that answer are shown: a room that closed is gone at once. While friends are on, the name
chosen for friends is also the one a host or a joiner shows the other PCs.

`pc/app/src/rooms.rs` and `pc/tunnel/src/ask.rs` are the shared parts, and the friends thread
(`pc/app/src/friends.rs`) lists the room; finding rooms is in the Pro version's own files, in [`pro/`](pro/README.md). Through the
real DHT on this PC, an announce took 5 seconds and another DHT client found it 2.8 seconds later
(`cargo test -p pspconnect --lib -- --ignored real_dht_rooms --nocapture`). Find players has run
between programs on one PC, not yet between two homes.

![Your room, listed, while hosting](docs/your-room.png)

![Find players: the open rooms for the PSP's game](docs/find-players.png)

## The in-game menu

In a game, the PS button (HOME on a PSP-1000 or 2000) opens Raven Suite's menu over the game: a bar
for each of the suite's plugins in the game (Connect's says whether you are online and how many are in
the room; Calibrate and Project show when they are on), the game's name and the volume, and the PSP's
clock and battery. In a room, SELECT opens the chat with the players there. A message starts with a
capital and goes on in small letters; the Caps key (L + R + CROSS) switches capitals on and off. The
PS button closes the menu; holding START for three seconds quits the game. While the menu is closed, a
small notice at the bottom of the screen tells of a new message. In other games, PSP-Calibrate shows
the same menu without the chat.

![The menu: in a room, the chat, quitting, and the notice](docs/menu.png)

The window on the PC shows the room's chat too, under the list of players, while a PSP is connected:
what is written on this PSP and what the others in the room write. The app reads it out of the PSP's
lobby connection, which passes through it anyway (`pc/app/src/chat.rs`), so it is the same for who
hosts and who joins. A message reaches the players in the same room (ad hoc group), and only if the
game server allows chat: the one PSP-Connect starts does since 0.2.1 (aemu's own setting is off, and
the server then answers "Chat is disabled"). `python tools/chat_test.py` tries it with two pretended
PSPs and the built game server; `PSP-Connect.exe --demo chat` shows the window with a sample chat.

The menu is aemu's, in Raven Suite's look (`psp/aemu/atpro/raven/`; `rsmenu.inc`, `rsui.c`, `rsui.h`
and `rsfont.c` are the same in PSP-Calibrate): what the buttons do is aemu's, except that the chat
opens with SELECT and has small letters and a Caps key where aemu's has a heart.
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

## The game in Discord

PSP-Connect tells the Raven Suite hub which game the PSP plays, so that the hub can show it in
Discord (Rich Presence). From the game's login to the ad hoc lobby until the PSP disconnects or
PSP-Connect closes, the file `presence\connect.json` in the hub's folder (`%APPDATA%\Raven Suite`;
on Linux `$XDG_CONFIG_HOME/Raven Suite`, on macOS `~/Library/Application Support/Raven Suite`) holds
the game's product code, its name once the game server lists it, and the time it was first seen:
`{"v":1,"id":"ULUS10391","title":"Monster Hunter Freedom Unite","since":1797200000}`. Where the hub
is not installed, nothing is written. PSP-Connect only writes that file (`pc/app/src/presence.rs`):
nothing leaves the PC for it.

## Linux and macOS

New in 0.5.0: `PSP-Connect-linux-x86_64.AppImage` (64-bit Linux: Ubuntu 22.04 or newer, Fedora,
Debian 12 and the like, on X11 and on Wayland) and `PSP-Connect-macos.zip` (`PSP-Connect.app` for
Apple silicon and Intel Macs, macOS 10.15 or newer). They do what the Windows program does, with the
same PSP files, and play with friends on any of the three.

Both are built and tested by GitHub's runners (`.github/workflows/release.yml`): the engine's tests
run on Linux and on a Mac, the game server is built and started there, and each program is started
once. On Linux in a container I also ran the tests, built the AppImage, started it (its game server
answers, and ends with it), and looked at every screen of the window (`--demo`) and clicked through
its menus, boxes and dialogs on an X11 screen (Xvfb) and on a Wayland desktop (sway, with no X11 at
all). A FAT-formatted file mounted under `/media` stood in for a memory stick: it is found and set
up. **Not tried yet:** a real Linux PC or Mac, and so a PSP on either: the USB link, setting up the
memory stick there, the USB access rule with its password prompt, and a game. On a Mac nothing has
run outside GitHub's runner.

### Linux

1. Make the AppImage a program and start it:
   `chmod +x PSP-Connect-linux-x86_64.AppImage && ./PSP-Connect-linux-x86_64.AppImage`
   (or **Properties → Allow executing file as program** in the file manager, then double-click).
   An AppImage needs FUSE 2: if it does not start, install it (`sudo apt install libfuse2` on
   Ubuntu 22.04, `libfuse2t64` on 24.04), or start it with `--appimage-extract-and-run`.
2. Put the PSP in USB mode (**Settings → USB Connection**). The desktop mounts its memory stick
   (under `/media/<you>` or `/run/media/<you>`; one under `/mnt` is found too), and PSP-Connect
   offers **Set up PSP**. Afterwards eject the memory stick on the computer before leaving USB mode
   on the PSP, so that everything is written.
3. Start a game. The first time, PSP-Connect says **PSP found, but this user may not use it yet**:
   Linux lets only the administrator use a USB device until a rule says who else may. **Allow USB
   access** adds that rule after the system's password prompt (`pkexec`), and the PSP connects.

The rule is one file that PSP-Projector, PSP-Connect and PSP-Controller share. It lets the person
sitting at the computer use a PSP (and lets PSP-Controller make its virtual devices), and can be
installed by hand instead: save it as `/etc/udev/rules.d/70-raven-suite-psp.rules` as
administrator, then unplug the PSP's cable and plug it in again.

```
# Raven Suite: lets the person at this computer use a PSP over USB (PSP-Projector, PSP-Connect,
# PSP-Controller), and lets PSP-Controller make its virtual keyboard, mouse and controller.
SUBSYSTEM=="usb", ATTR{idVendor}=="054c", ATTR{idProduct}=="01c9", TAG+="uaccess"
SUBSYSTEM=="usb", ATTR{idVendor}=="054c", ATTR{idProduct}=="c0de", TAG+="uaccess"
SUBSYSTEM=="usb", ATTR{idVendor}=="054c", ATTR{idProduct}=="c0df", TAG+="uaccess"
SUBSYSTEM=="usb", ATTR{idVendor}=="054c", ATTR{idProduct}=="c0e0", TAG+="uaccess"
SUBSYSTEM=="usb", ATTR{idVendor}=="054c", ATTR{idProduct}=="c0c1", TAG+="uaccess"
KERNEL=="uinput", SUBSYSTEM=="misc", TAG+="uaccess", OPTIONS+="static_node=uinput"
```

It runs on X11 and on Wayland, whichever the desktop uses (GTK chooses; `GDK_BACKEND` overrides
it). WebKitGTK's DMA-BUF drawing is switched off, because it leaves the window blank on some
systems (NVIDIA's driver, virtual machines, some Wayland desktops); with NVIDIA's own driver its
compositing is switched off too. Each can be turned back on: start it with
`WEBKIT_DISABLE_DMABUF_RENDERER=0` or `WEBKIT_DISABLE_COMPOSITING_MODE=0`. The AppImage brings
WebKitGTK and GTK with it, but not the Wayland and graphics libraries, which have to be the
system's own.

### macOS

1. Unzip `PSP-Connect-macos.zip` and move `PSP-Connect.app` to **Applications**.
2. The app is not from the App Store and is not notarized, so the first time macOS refuses to open
   it. Open it once, close the message, then go to **System Settings → Privacy & Security**, and
   by "PSP-Connect was blocked" press **Open Anyway** (and confirm). After that it opens like any
   app.
3. Put the PSP in USB mode: its memory stick appears in Finder and in `/Volumes`, and PSP-Connect
   offers **Set up PSP**. The first time, macOS asks whether PSP-Connect may use files on a
   removable volume: allow it. Eject the memory stick in Finder before leaving USB mode.
4. Start a game: the PSP connects. A Mac needs no driver and no rule for it.

### Where things are

| | Linux | macOS |
|---|---|---|
| PSP-Connect's folder: its log, the game server and its log, the settings, the friends key | `$XDG_DATA_HOME/PSP-Connect` (`~/.local/share/PSP-Connect`) | `~/Library/Application Support/PSP-Connect` |
| Raven Suite's folder, where the app says [which game is played](#the-game-in-discord) | `$XDG_CONFIG_HOME/Raven Suite` (`~/.config/…`) | `~/Library/Application Support/Raven Suite` |
| The mark that PSP-Connect is running: `PSP-Connect.lock`, held with `flock` | `$XDG_RUNTIME_DIR/raven-suite/` | `$TMPDIR/raven-suite/` |

(Without those folders the mark is in `/tmp/raven-suite-<uid>/`. On Windows the mark is the mutex
`PSP-Connect.SingleInstance`. PSP-Projector and PSP-Controller, which use the same USB port, look
for it and leave theirs the same way.)

The game server is the same `aemu_postoffice`, built for each system by
`pc/server/build-unix.sh`. It ends with the app, also when the app is killed: a small shell
process that the app starts with it waits for the app to go and ends the server then.

## Releasing

A release is `PSP-Connect.exe`, `PSP-Connect-linux-x86_64.AppImage`, `PSP-Connect-macos.zip`,
`PSP-Connect-PSP.zip` and the source zip in the public `ryukinouu/raven-suite-releases`, tagged
`connect-vX.Y.Z`, with the notes from `release-notes/`. Every program carries the same PSP files,
byte for byte, and a `usblink.prx` built again differs by its build time, so the PSP files are
built once, on Windows, and the other two builds take them from a release.

1. Build on Windows (`.\build.ps1`, or `.\build.ps1 pc` for a release that leaves the PSP's files
   as they are), sign `out\PC\PSP-Connect.exe`, and make the zip of the PSP files the program was
   built with: `.\build.ps1 pspzip` writes `out\PSP-Connect-PSP.zip`.
2. Build the Linux and macOS programs: start `.github/workflows/release.yml` by hand (Actions →
   Run workflow). It checks that `pc/Cargo.toml` and `desktop/` (`package.json`, `Cargo.toml`,
   `tauri.conf.json`) say the same version, takes `PSP-Connect-PSP.zip` from the newest release
   that has one, builds and tests both programs with it, and keeps them with the run
   (Artifacts). That fits a release whose PSP files are those of the release before.
3. Publish all of it by hand:
   `gh release create connect-vX.Y.Z out/PC/PSP-Connect.exe PSP-Connect-linux-x86_64.AppImage PSP-Connect-macos.zip out/PSP-Connect-PSP.zip PSP-Connect-X.Y.Z-source.zip --repo ryukinouu/raven-suite-releases --title "PSP-Connect X.Y.Z" --notes-file release-notes/vX.Y.Z.md --latest=false`
4. Push the tag `vX.Y.Z` to this repository. The workflow runs once more, now with the PSP files
   of that release, and leaves the files the release has as they are.

A release with new PSP files has to give them to the workflow first: make the release a draft
with the Windows program, the PSP zip and the source zip (`gh release create … --draft`), then
push the tag. The workflow reads the draft, adds the Linux and macOS programs and publishes it.
That needs the secret `RELEASES_TOKEN` in this repository (Settings → Secrets and variables →
Actions): a fine-grained token for `ryukinouu/raven-suite-releases` with **Contents: Read and
write**, as PSP-Projector uses. 0.5.0 was published this way. Without the secret the workflow
leaves its two files with the run.

## License

Copyright (C) 2026 Mahir Hassan. PSP-Connect is free software: you can share and change it under the GNU General Public License, version 3 or
(at your option) any later version. See [LICENSE](LICENSE). It is built on aemu (GPL-3.0).

PSP-Connect's Pro version is this program with Find players added.
Its code is not part of this repository and not under this licence. Changes sent to this
repository may also be used in the Pro version.

The licence covers the code, not the Raven Suite name, the raven logo or the apps' names and
icons: see [TRADEMARKS.md](TRADEMARKS.md).
