# PSP-Connect USB link protocol (version 1)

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
u8  channel   request/reply matching; later: one channel per relayed connection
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

Phase 1 adds stream channels (open / data / close / flow control) that carry aemu's TCP connections.
