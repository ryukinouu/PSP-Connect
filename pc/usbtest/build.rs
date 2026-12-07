// Embeds the PSP test app (built by tools/build-psp.sh into out/) so the PC tool can install it.
use std::{env, fs, path::PathBuf};

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let src = manifest.join("../../out/PSP/GAME/PSPConnectUSBTest");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let mut have_all = true;
    for name in ["EBOOT.PBP", "usblink.prx"] {
        let path = src.join(name);
        println!("cargo:rerun-if-changed={}", path.display());
        match fs::read(&path) {
            Ok(bytes) => fs::write(out.join(name), bytes).unwrap(),
            Err(_) => {
                have_all = false;
                fs::write(out.join(name), b"").unwrap();
            }
        }
    }
    println!("cargo::rustc-check-cfg=cfg(psp_files)");
    if have_all {
        println!("cargo:rustc-cfg=psp_files");
    }
}
