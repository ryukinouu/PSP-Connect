//! Which system the app runs on, for the few things the window words differently on each: how the
//! PSP's USB device gets usable (a driver on Windows, a udev rule on Linux, nothing on macOS) and
//! where its memory stick shows up.

/// The system a build is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Windows,
    Linux,
    Macos,
}

impl Os {
    /// The system this program was built for.
    pub const fn current() -> Os {
        if cfg!(windows) {
            Os::Windows
        } else if cfg!(target_os = "macos") {
            Os::Macos
        } else {
            Os::Linux
        }
    }
}

/// What the window says around making the PSP's USB device usable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsbSetupWords {
    /// While it is being done: title and the line under it.
    pub busy: (&'static str, &'static str),
    /// The toast when it worked.
    pub done: &'static str,
    /// What did not happen, to start the notice when it failed.
    pub failed: &'static str,
    /// How to do it by hand.
    pub by_hand: &'static str,
}

/// The words for `os`. macOS needs no setup; it gets Windows' words, which it never shows.
pub const fn usb_setup_words(os: Os) -> UsbSetupWords {
    match os {
        Os::Linux => UsbSetupWords {
            busy: ("Allowing USB access\u{2026}", "The system asks for your password: it is needed once."),
            done: "USB access allowed",
            failed: "USB access was not set up",
            by_hand: "as administrator, save the rules in PSP-Connect's README (Linux and macOS) as \
                      /etc/udev/rules.d/70-raven-suite-psp.rules, then unplug the PSP's cable and plug it in again.",
        },
        Os::Windows | Os::Macos => UsbSetupWords {
            busy: ("Setting up the USB driver\u{2026}", "If Windows asks for permission, choose Yes."),
            done: "USB driver set up",
            failed: "The USB driver was not set up",
            by_hand: "Device Manager > the PSP device > Update driver > Browse my computer > \
                      Let me pick > Universal Serial Bus devices > WinUsb Device.",
        },
    }
}
