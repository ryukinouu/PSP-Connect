# PSP-Connect

Play PSP games' ad-hoc multiplayer over the internet, directly between players, with no third-party server.
Each PSP connects to its owner's PC by USB; the PSP-Connect PC app does the networking. Built on
[aemu](https://github.com/Kethen/aemu) (relay mode) for ARK-4.

Status: Phase 0.

## Build

Requires Docker Desktop only.

```powershell
.\build.ps1        # PSP + PC parts, unit tests; results in out\
```

## License

GPL-3.0-or-later (aemu is GPL-3.0). See LICENSE.
