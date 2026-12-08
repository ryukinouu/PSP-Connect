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

## License

GPL-3.0-or-later (aemu is GPL-3.0). See LICENSE.
