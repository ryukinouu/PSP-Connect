# Vendored upstream: aemu_postoffice server

`aemu_postoffice/` holds the server parts (relay, built-in adhocctl lobby, status page) of
Kethen/aemu_postoffice (GPL-3.0). PSP-Connect bundles it as `server\aemu_postoffice.exe`, built for
Windows by `build-windows.sh`.

| Upstream | Revision |
|---|---|
| https://github.com/Kethen/aemu_postoffice | d26abc5 (2026-12-02) |

Copied: `server_cpp/`, `adhocctl/`, `ext/`, `aemu_postoffice_packets.h`, licence and docs. Not copied: the
client (the PSP uses the one in `psp/aemu/aemu_postoffice`, at the revision aemu pins) and the Node.js
server. The server stays compatible with that older client: upstream's public servers serve both.

## PSP-Connect changes

- `server_cpp/native_socket_windows.cpp`, `native_socket_linux.cpp`, `native_tcp_listen`: `inet_pton`
  returns 0 for an address of the other family, not -1, so an IPv4 address such as `127.0.0.1` was
  taken as IPv6 and the bind failed on Windows (on Linux it bound every interface instead). The check
  is now `!= 1`.
- `server_cpp/log.cpp`: flush after each log line. PSP-Connect sends the server's output to
  `server\server.log`; without the flush nothing reached the file until the server exited.
