//! USB link client: talks to usblink.prx on the PSP over two bulk endpoints.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use nusb::transfer::{Bulk, In, Out};
use nusb::{DeviceInfo, Endpoint, MaybeFuture};
use pspconnect_link::frame::{self, Decoder, Frame};

pub const PSP_VID: u16 = 0x054C;
pub const PID_PLAIN: u16 = 0xC0DE;
pub const PID_WCID: u16 = 0xC0DF;
/// Shared with PSP-Projector: one composite device, PSP-Projector's interface and ours. The PSP
/// switches to it when PSP-Projector's plugin had USB up first.
pub const PID_SHARED: u16 = 0xC0E0;
/// Every product ID usblink uses.
pub const PIDS_LINK: [u16; 3] = [PID_PLAIN, PID_WCID, PID_SHARED];
/// Our interface: vendor class, subclass 0, protocol 0 (PSP-Projector's is FF/01/FF).
const LINK_CLASS: (u8, u8, u8) = (0xFF, 0x00, 0x00);
/// The PSP in the XMB's "USB Connection" (memory stick) mode: "PSP Type A".
/// 0x02D2 was seen on a PSP-3000; 0x01C8 is the older ID.
pub const PIDS_PSP_MASS_STORAGE: [u16; 2] = [0x02D2, 0x01C8];

/// Endpoints when the PSP is ours alone; next to PSP-Projector the bus driver numbers them, so
/// they are read from the descriptors.
const EP_OUT: u8 = 0x02;
const EP_IN: u8 = 0x81;
const IN_TRANSFER_SIZE: usize = 16384;
const IN_TRANSFERS: usize = 4;

pub struct UsbLink {
    ep_out: Endpoint<Bulk, Out>,
    ep_in: Endpoint<Bulk, In>,
    decoder: Decoder,
    ready: VecDeque<Frame>,
    _iface: nusb::Interface,
    _device: nusb::Device,
}

impl UsbLink {
    pub fn open(info: &DeviceInfo) -> Result<Self> {
        let device = info.open().wait().context("opening the USB device")?;
        let number = link_interface(info);
        let (ep_in_addr, ep_out_addr) = link_endpoints(&device, number).unwrap_or((EP_IN, EP_OUT));
        let iface = device.claim_interface(number).wait().with_context(|| format!("claiming interface {number}"))?;
        let ep_out = iface
            .endpoint::<Bulk, Out>(ep_out_addr)
            .with_context(|| format!("opening bulk OUT endpoint {ep_out_addr:#04x}"))?;
        let mut ep_in = iface
            .endpoint::<Bulk, In>(ep_in_addr)
            .with_context(|| format!("opening bulk IN endpoint {ep_in_addr:#04x}"))?;
        for _ in 0..IN_TRANSFERS {
            let buf = ep_in.allocate(IN_TRANSFER_SIZE);
            ep_in.submit(buf);
        }
        Ok(Self { ep_out, ep_in, decoder: Decoder::new(), ready: VecDeque::new(), _iface: iface, _device: device })
    }

    pub fn max_packet_size(&self) -> usize {
        self.ep_in.max_packet_size()
    }

    /// Send already-encoded frames in one USB write (padding rule applied).
    pub fn send_raw(&mut self, mut bytes: Vec<u8>) -> Result<()> {
        frame::pad_for_usb(&mut bytes);
        self.ep_out.submit(bytes.into());
        let c = self
            .ep_out
            .wait_next_complete(Duration::from_secs(3))
            .ok_or_else(|| anyhow!("USB write timed out (the PSP is not reading)"))?;
        c.status.map_err(|e| anyhow!("USB write failed: {e:?}"))?;
        Ok(())
    }

    pub fn send(&mut self, kind: u8, channel: u8, payload: &[u8]) -> Result<()> {
        let mut out = Vec::with_capacity(frame::HEADER_LEN + payload.len());
        frame::encode_into(&mut out, kind, channel, payload).map_err(|e| anyhow!("{e:?}"))?;
        self.send_raw(out)
    }

    /// Next frame from the PSP, or None on timeout.
    pub fn recv(&mut self, timeout: Duration) -> Result<Option<Frame>> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(f) = self.ready.pop_front() {
                return Ok(Some(f));
            }
            let now = Instant::now();
            if now >= deadline {
                return Ok(None);
            }
            let Some(c) = self.ep_in.wait_next_complete(deadline - now) else {
                return Ok(None);
            };
            if let Err(e) = c.status {
                bail!("USB read failed: {e:?}");
            }
            let frames = self.decoder.push(&c.buffer[..]);
            self.ready.extend(frames);
            let mut buf = c.buffer;
            buf.clear();
            self.ep_in.submit(buf);
        }
    }

    /// Send a request and wait for its reply (type | 0x80) on the same channel.
    pub fn request(&mut self, kind: u8, channel: u8, payload: &[u8], timeout: Duration) -> Result<Frame> {
        self.send(kind, channel, payload)?;
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.recv(left)? {
                Some(f) if f.kind == (kind | frame::FRAME_REPLY) && f.channel == channel => return Ok(f),
                Some(_) => continue, // stale reply from an earlier request
                None => bail!("no reply from the PSP within {timeout:?}"),
            }
        }
    }

    pub fn decoder_bad_frames(&self) -> u64 {
        self.decoder.bad_frames
    }

    /// Separate halves, so one thread can read while another writes.
    pub fn split(self) -> (UsbReader, UsbWriter) {
        let reader = UsbReader {
            ep_in: self.ep_in,
            decoder: self.decoder,
            ready: self.ready,
            _iface: self._iface.clone(),
            _device: self._device.clone(),
        };
        let writer = UsbWriter { ep_out: self.ep_out, _iface: self._iface, _device: self._device };
        (reader, writer)
    }
}

pub struct UsbReader {
    ep_in: Endpoint<Bulk, In>,
    decoder: Decoder,
    ready: VecDeque<Frame>,
    _iface: nusb::Interface,
    _device: nusb::Device,
}

impl UsbReader {
    /// Next frame from the PSP, or None on timeout.
    pub fn recv(&mut self, timeout: Duration) -> Result<Option<Frame>> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(f) = self.ready.pop_front() {
                return Ok(Some(f));
            }
            let now = Instant::now();
            if now >= deadline {
                return Ok(None);
            }
            let Some(c) = self.ep_in.wait_next_complete(deadline - now) else {
                return Ok(None);
            };
            if let Err(e) = c.status {
                bail!("USB read failed: {e:?}");
            }
            let frames = self.decoder.push(&c.buffer[..]);
            self.ready.extend(frames);
            let mut buf = c.buffer;
            buf.clear();
            self.ep_in.submit(buf);
        }
    }
}

pub struct UsbWriter {
    ep_out: Endpoint<Bulk, Out>,
    _iface: nusb::Interface,
    _device: nusb::Device,
}

impl UsbWriter {
    /// Send already-encoded frames in one USB write (padding rule applied).
    pub fn send_raw(&mut self, mut bytes: Vec<u8>) -> Result<()> {
        frame::pad_for_usb(&mut bytes);
        self.ep_out.submit(bytes.into());
        let c = self
            .ep_out
            .wait_next_complete(Duration::from_secs(3))
            .ok_or_else(|| anyhow!("USB write timed out (the PSP is not reading)"))?;
        c.status.map_err(|e| anyhow!("USB write failed: {e:?}"))?;
        Ok(())
    }
}

pub fn find_psp(devices: &[DeviceInfo]) -> Option<&DeviceInfo> {
    devices.iter().find(|d| d.vendor_id() == PSP_VID && PIDS_LINK.contains(&d.product_id()))
}

/// The number of our interface: 0 when the PSP is ours alone, found by its class next to
/// PSP-Projector's.
pub fn link_interface(info: &DeviceInfo) -> u8 {
    info.interfaces()
        .find(|i| (i.class(), i.subclass(), i.protocol()) == LINK_CLASS)
        .map(|i| i.interface_number())
        .unwrap_or(0)
}

/// Our interface's bulk IN and OUT endpoint addresses, from the device's descriptors.
fn link_endpoints(device: &nusb::Device, number: u8) -> Option<(u8, u8)> {
    use nusb::descriptors::TransferType;
    use nusb::transfer::Direction;
    let config = device.active_configuration().ok()?;
    let alt = config.interface_alt_settings().find(|a| a.interface_number() == number && a.alternate_setting() == 0)?;
    let bulk = |dir: Direction| {
        alt.endpoints().find(|e| e.transfer_type() == TransferType::Bulk && e.direction() == dir).map(|e| e.address())
    };
    Some((bulk(Direction::In)?, bulk(Direction::Out)?))
}

pub fn psp_in_mass_storage_mode(devices: &[DeviceInfo]) -> bool {
    devices.iter().any(|d| d.vendor_id() == PSP_VID && PIDS_PSP_MASS_STORAGE.contains(&d.product_id()))
}

/// Name of the Windows driver bound to the device, if any (e.g. "WinUSB").
pub fn driver_name(info: &DeviceInfo) -> Option<String> {
    #[cfg(windows)]
    {
        info.driver().map(|s| s.to_string())
    }
    #[cfg(not(windows))]
    {
        let _ = info;
        Some("(not Windows)".to_string())
    }
}

pub fn has_winusb(info: &DeviceInfo) -> bool {
    #[cfg(windows)]
    {
        if info.product_id() == PID_SHARED {
            // A composite device: Windows' own driver for the whole, WinUSB for our interface.
            return crate::driver::interface_ready(PSP_VID, PID_SHARED, link_interface(info));
        }
        driver_name(info).map(|d| d.eq_ignore_ascii_case("winusb")).unwrap_or(false)
    }
    #[cfg(not(windows))]
    {
        let _ = info;
        true
    }
}
