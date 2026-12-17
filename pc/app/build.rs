// Embeds the PSP files built by tools/build-psp.sh (in out/) so the PC programs can install them:
//   out/PSP/GAME/PSPConnectUSBTest   the USB test app        -> EBOOT.PBP, usblink.prx in OUT_DIR
//   out/memstick                     PSP-Connect's files      -> memstick_files.rs in OUT_DIR
//   out/server                       the game server          -> server_files.rs in OUT_DIR
//                                    (out/server-linux and out/server-macos for those systems)
// and, for Windows, compiles res/app.rc (icon, manifest, version) into PSP-Connect.exe.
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

/// The Pro version is built where its files (pro/) are in the tree, with the `pro` feature;
/// RAVEN_BASE=1 builds the base version there.
fn edition(manifest: &Path) {
    let files = manifest.join("../../pro/app").is_dir();
    let feature = env::var_os("CARGO_FEATURE_PRO").is_some();
    println!("cargo:rerun-if-env-changed=RAVEN_BASE");
    if feature && !files {
        panic!("The `pro` feature needs the Pro version's files (pro/), which are not in this tree.");
    }
    if files && !feature && env::var("RAVEN_BASE").as_deref() != Ok("1") {
        panic!(
            "This tree has the Pro version's files (pro/). Build it with the `pro` feature (in pc: --features pspconnect/pro; \
             in desktop/src-tauri: --features pro), or set RAVEN_BASE=1 for the base version."
        );
    }
}

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    edition(&manifest);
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

    // The game server for the system this is built for (pc/server/build-windows.sh, build-unix.sh).
    // config.json is left out: the app writes its own.
    let server = manifest.join(match env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("windows") => "../../out/server",
        Ok("macos") => "../../out/server-macos",
        _ => "../../out/server-linux",
    });
    println!("cargo:rerun-if-changed={}", server.display());
    let mut files = Vec::new();
    collect(&server, "", &mut files);
    let mut code = String::from("/// The bundled game server's files: (path in its folder, contents).\n");
    code.push_str("pub const SERVER_FILES: &[(&str, &[u8])] = &[\n");
    for (rel, path) in files.iter().filter(|(rel, _)| rel != "config.json") {
        println!("cargo:rerun-if-changed={}", path.display());
        let abs = fs::canonicalize(path).unwrap();
        code.push_str(&format!("    ({rel:?}, include_bytes!({:?})),\n", abs.display().to_string()));
    }
    code.push_str("];\n");
    fs::write(out.join("server_files.rs"), code).unwrap();

    window_resources(&manifest, &out);
}

/// Icon, manifest (DPI awareness, no elevation) and version information for PSP-Connect.exe,
/// compiled with MinGW's windres when building for Windows.
fn window_resources(manifest: &Path, out: &Path) {
    let target = env::var("TARGET").unwrap_or_default();
    if !target.ends_with("windows-gnu") {
        return;
    }
    let res = manifest.join("res");
    println!("cargo:rerun-if-changed={}", res.display());
    for f in ["app.rc", "app.manifest", "app.ico"] {
        println!("cargo:rerun-if-changed={}", res.join(f).display());
    }
    let version = env::var("CARGO_PKG_VERSION").unwrap();
    let mut nums: Vec<String> = version.split(['.', '-']).take(3).map(|s| s.parse::<u16>().unwrap_or(0).to_string()).collect();
    nums.resize(4, "0".into());
    fs::write(
        out.join("version.h"),
        format!("#define PSPC_VERSION \"{version}\"\n#define PSPC_VERSION_NUM {}\n", nums.join(",")),
    )
    .unwrap();

    let windres = env::var("WINDRES").unwrap_or_else(|_| "x86_64-w64-mingw32-windres".into());
    let obj = out.join("app_res.o");
    let status = std::process::Command::new(&windres)
        .arg("-I").arg(&res)
        .arg("-I").arg(out)
        .arg("-O").arg("coff")
        .arg(res.join("app.rc"))
        .arg("-o").arg(&obj)
        .status();
    match status {
        Ok(s) if s.success() => println!("cargo:rustc-link-arg-bin=PSP-Connect={}", obj.display()),
        _ => println!("cargo:warning={windres} failed: PSP-Connect.exe is built without its icon and manifest"),
    }
}
