// Embeds the PSP files built by tools/build-psp.sh (in out/) so the PC programs can install them:
//   out/PSP/GAME/PSPConnectUSBTest   the USB test app        -> EBOOT.PBP, usblink.prx in OUT_DIR
//   out/memstick                     PSP-Connect's files      -> memstick_files.rs in OUT_DIR
use std::{env, fs, path::Path, path::PathBuf};

fn collect(dir: &Path, rel: &str, files: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name().to_string_lossy().into_owned();
        let path = e.path();
        let rel = if rel.is_empty() { name } else { format!("{rel}/{name}") };
        if path.is_dir() {
            collect(&path, &rel, files);
        } else {
            files.push((rel, path));
        }
    }
}

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());

    let src = manifest.join("../../out/PSP/GAME/PSPConnectUSBTest");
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

    let memstick = manifest.join("../../out/memstick");
    println!("cargo:rerun-if-changed={}", memstick.display());
    let mut files = Vec::new();
    collect(&memstick, "", &mut files);
    let mut code = String::from("/// PSP-Connect's memory stick files: (path from the memory stick root, contents).\n");
    code.push_str("pub const MEMSTICK_FILES: &[(&str, &[u8])] = &[\n");
    for (rel, path) in &files {
        println!("cargo:rerun-if-changed={}", path.display());
        let abs = fs::canonicalize(path).unwrap();
        code.push_str(&format!("    ({rel:?}, include_bytes!({:?})),\n", abs.display().to_string()));
    }
    code.push_str("];\n");
    fs::write(out.join("memstick_files.rs"), code).unwrap();
}
