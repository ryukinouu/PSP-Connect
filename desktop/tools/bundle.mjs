// Builds the app for Linux or macOS and puts it in the repository's out/ under the name it is
// released as:
//   Linux: out/PSP-Connect-linux-x86_64.AppImage
//   macOS: out/PSP-Connect-macos.zip, PSP-Connect.app for Apple silicon and Intel in one,
//          zipped with ditto (which keeps what a Mac app needs)
// The program carries the PSP's files and the game server, which have to be in out/ first
// (README: Building); it is built without them otherwise and says so. What is built for each
// system is set in src-tauri/tauri.linux.conf.json and tauri.macos.conf.json; the build's folder
// is cargo's target directory, so cargo is asked where that is.
import { execFileSync } from 'node:child_process'
import { copyFileSync, existsSync, mkdirSync, readdirSync, rmSync, statSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

const desktop = fileURLToPath(new URL('..', import.meta.url))
const out = join(desktop, '..', 'out')
const run = (command, args, env = {}) => execFileSync(command, args, { cwd: desktop, stdio: 'inherit', env: { ...process.env, ...env } })
// The Pro version where its files (pro/) are in the tree; RAVEN_BASE=1 builds the base version there.
const features = existsSync(join(desktop, '..', 'pro', 'app')) && process.env.RAVEN_BASE !== '1' ? ['--features', 'pro'] : []
const report = (file) => console.log(`${file} (${(statSync(file).size / (1024 * 1024)).toFixed(1)} MB)`)

const system = { linux: 'linux', darwin: 'macos' }[process.platform]
if (!system) {
  console.error('This makes the Linux and macOS builds. On Windows: .\\build.ps1 (README: Building)')
  process.exit(1)
}
// What the program is built with inside (pc/app/build.rs).
const needed = [
  ['memstick/SEPLUGINS/atpro.prx', "the PSP's files (out/memstick)"],
  ['PSP/GAME/PSPConnectUSBTest/usblink.prx', 'the USB test app (out/PSP)'],
  [`server-${system}/aemu_postoffice`, `the game server (pc/server/build-unix.sh out/server-${system})`],
]
const missing = needed.filter(([file]) => !existsSync(join(out, file)))
if (missing.length > 0) {
  console.error(`Not in out/: ${missing.map(([, what]) => what).join('; ')}. See README: Building.`)
  process.exit(1)
}
const metadata = JSON.parse(
  execFileSync('cargo', ['metadata', '--format-version', '1', '--no-deps'], { cwd: join(desktop, 'src-tauri'), maxBuffer: 64 * 1024 * 1024 }).toString(),
)

if (system === 'linux') {
  const bundle = join(metadata.target_directory, 'release', 'bundle', 'appimage')
  rmSync(bundle, { recursive: true, force: true })
  run('npx', ['tauri', 'build', ...features], {
    // linuxdeploy is itself an AppImage; this lets it run where FUSE is not (containers, CI).
    APPIMAGE_EXTRACT_AND_RUN: '1',
    // The Wayland libraries are left to the system: a copy of them in the AppImage that does
    // not match the system's EGL (Mesa, NVIDIA) can keep the window from drawing on Wayland.
    LINUXDEPLOY_EXCLUDED_LIBRARIES: 'libwayland-*',
  })
  const image = readdirSync(bundle).find((name) => name.endsWith('.AppImage'))
  if (!image) throw new Error(`No AppImage was made in ${bundle}.`)
  const file = join(out, 'PSP-Connect-linux-x86_64.AppImage')
  copyFileSync(join(bundle, image), file)
  report(file)
} else {
  const target = 'universal-apple-darwin'
  run('npx', ['tauri', 'build', '--target', target, ...features])
  const app = join(metadata.target_directory, target, 'release', 'bundle', 'macos', 'PSP-Connect.app')
  const file = join(out, 'PSP-Connect-macos.zip')
  rmSync(file, { force: true })
  run('ditto', ['-c', '-k', '--keepParent', app, file])
  report(file)
}
