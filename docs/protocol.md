# PSP-Connect USB link protocol (version 2)

Between the PSP (`psp/usblink`, kernel module `usblink.prx`) and the PC app (`pc/link`).

## USB device

| Item | Value |
|---|---|
| Vendor ID | `0x054C` (filled in by the PSP's USB bus driver) |
| Product ID | `0xC0DE` normal · `0xC0DF` Windows auto-driver experiment |
| Serial number | `PSP-Connect` (normal mode only; keeps one Windows device instance across ports) |
| Interface 0 | class `0xFF` (vendor), 2 endpoints |
| `0x81` bulk IN | PSP → PC, 512 B packets (high speed) / 64 B (full speed) |
| `0x02` bulk OUT | PC → PSP |

On Windows the device uses WinUSB, the driver built into Windows. The PC app installs it on request
(admin once), or Windows binds it automatically if the Microsoft OS descriptor experiment works.

## Byte stream and frames

Each direction is a byte stream of frames:

```
u8  type      never 0
u8  channel   request/reply matching (requests); stream channel id 1..24 (stream frames)
u16 length    little endian, payload length, ≤ 8192
u8  payload[length]
```

- A `0x00` byte where a frame would start is padding and is skipped.
- **Short-packet rule:** a single USB write must not be a multiple of 64 bytes, so that the receiver's
  request completes immediately. The writer appends one `0x00` byte when it would be.
- Frames may be split across USB transfers and several frames may share one transfer.

## Frame types (v1)

Requests go PC → PSP. The PSP answers with `type | 0x80` on the same channel.

| Type | Name | Request payload | Reply payload |
|---|---|---|---|
| `0x01` | HELLO | `u32 magic "PCON"`, `u16 version` | `u32 magic`, `u16 version`, `u8 mode`, `u8 speed (1 full, 2 high)`, `u16 max_frame`, `u16 bcdDevice`, `char build[32]` |
| `0x02` | ECHO | any | same bytes |
| `0x03` | CTRL_LOG | — | `u32 total`, `u32 count`, `count` × 20-byte entries (`bmRequestType, bRequest, wValue, wIndex, wLength, i32 arg1, i32 arg2, i32 result`) |
| `0x04` | STATS | — | 11 × `u32`: rx/tx bytes, rx/tx frames, echoes, bad frames, attach, detach, last rx/tx retcode, last error |
| `0x05` | BRIDGE | `u8 up` (1 = the PC relays OPEN requests from now on) | empty |

HELLO also resets every stream channel: a new PC session knows none of them.

## Stream channels (v2)

TCP connections that PSP programs (aemu's modules, the test app) open through the PC app. The PSP picks
the channel id (1–24); the PC makes the real TCP connection and relays the bytes.

| Type | Direction | Payload | Meaning |
|---|---|---|---|
| `0x10` OPEN | PSP → PC | `u8 proto (1 = TCP)`, `u8 0`, `u16 port`, `u8 ip[4]` | connect to ip:port (the PC decides where that really goes). `0.0.0.0` = the PC app's game server: PSP-Connect's aemu opens the lobby (27312) and relay (27313) that way; the app refuses other addresses |
| `0x90` OPEN reply | PC → PSP | `i32 result` | 0 = connected; < 0 = error, and the id is free again on both sides |
| `0x11` DATA | both | bytes | stream data |
| `0x13` CREDIT | PSP → PC | `u32 bytes` | the PSP program consumed this much; refills the PC's window |
| `0x12` CLOSE | PC → PSP | `i32 reason` | the TCP connection ended (0 = the server closed it); no more DATA follows |
| `0x12` CLOSE | PSP → PC | `i32 reason` | the PSP program closed the channel; the PC drops the connection |
| `0x92` CLOSE reply | PC → PSP | — | always sent for the PSP's CLOSE, known channel or not; after it the id may be reused |

- **Flow control, PC → PSP:** at most `8192` bytes per channel unconfirmed. The PSP sends CREDIT when its
  program has consumed 2048 bytes, or everything it had.
- **PSP → PC** has no window: the PC app always keeps reading.
- After the PSP's CLOSE, the PSP ignores anything still arriving on that channel until the CLOSE reply;
  the PC sends nothing on it after the reply.
- An OPEN that times out on the PSP is closed with CLOSE (the PC may still have been connecting).

Error codes (i32): `-104` link reset, `-110` timeout, `-111` refused, `-113` unreachable (the PC will not or
cannot connect there), `-22` invalid request.

### PSP API (usblink.prx exports, user and kernel)

`usblinkSockOpen(ip, port, timeout_us)` (blocks; waits for the PC app within the timeout), and the
non-blocking `usblinkSockSend`, `usblinkSockRecv` (flag `USBLINK_RECV_PEEK`), `usblinkSockClose`,
`usblinkSockState`, plus `usblinkSockWait(handle, bits, timeout_us)`. See `psp/usblink/usblink.h`.
