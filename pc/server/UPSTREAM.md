# Vendored upstream: aemu_postoffice server

`aemu_postoffice/` holds the server parts (relay, built-in adhocctl lobby, status page) of
Kethen/aemu_postoffice (GPL-3.0). PSP-Connect bundles it as `server\aemu_postoffice.exe`, built for
Windows by `build-windows.sh`, and as `server/aemu_postoffice`, built for Linux and macOS by
`build-unix.sh` on the system it is for.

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
- `server_cpp/common.cpp`, `set_thread_name`: macOS's `pthread_setname_np` takes the name only and
  names the calling thread, so the call with two arguments does not compile there. A branch for
  `__APPLE__` calls it that way. (`build-unix.sh` builds the macOS server with `-D__unix__=1`: Apple's
  compiler does not define it, and upstream's code under it, the signal handlers and the limit on
  open files, is right for macOS too.)
- `adhocctl/server_cpp/client.cpp`, `Client::Client`: the log line for an address that cannot be
  parsed gave `printf`'s `%s` a `std::string`, which clang does not compile (and g++ only by
  passing something else than text). It gets `ip.c_str()` now.
