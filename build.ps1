# PSP-Connect build script (Windows). Everything compiles inside Docker; only Docker Desktop is needed.
#
#   .\build.ps1            build PSP and PC parts, run tests, collect results in .\out
#                          (out\PC: the PC programs, PSP-Connect.exe being the app; out\memstick:
#                          PSP-Connect's PSP files and out\server: the game server, both built into
#                          the PC programs; out\PSP: the USB test app; out\hud-preview: every screen
#                          of the in-game menu as drawn and checked on the PC, see tools\hud_preview)
#   .\build.ps1 psp        PSP parts only
#   .\build.ps1 pc         PC parts only (runs Rust unit tests too)
#   .\build.ps1 pspzip     out\PSP-Connect-PSP.zip: the PSP files as they are in out\ now, for the
#                          Linux and macOS builds, which take them from the release (README: Releasing)
#   With the Pro version's files in the tree (pro\) the PC programs are the Pro version; set
#   $env:RAVEN_BASE = '1' first for the base version from that tree.
#   -PspLog debug|trace    PSP files that log to ms0:/atpro.log (debug: lobby and errors; trace: every
#                          ad hoc call, slows games a lot). Default release: no logging.
param([ValidateSet('all', 'psp', 'pc', 'pspzip')][string]$What = 'all',
      [ValidateSet('release', 'debug', 'trace')][string]$PspLog = 'release')

$ErrorActionPreference = 'Continue'
$Root = $PSScriptRoot
$Out = Join-Path $Root 'out'

function Invoke-Native([string]$CommandLine) {
    cmd /c "$CommandLine 2>&1"
    if ($LASTEXITCODE -ne 0) { throw "failed ($LASTEXITCODE): $CommandLine" }
}

function Ensure-Docker {
    cmd /c "docker info >nul 2>&1"
    if ($LASTEXITCODE -eq 0) { return }
    Write-Host 'Starting Docker Desktop...'
    Start-Process 'C:\Program Files\Docker\Docker\Docker Desktop.exe'
    $deadline = (Get-Date).AddMinutes(4)
    do {
        Start-Sleep -Seconds 5
        cmd /c "docker info >nul 2>&1"
    } while ($LASTEXITCODE -ne 0 -and (Get-Date) -lt $deadline)
    if ($LASTEXITCODE -ne 0) { throw 'Docker did not start' }
}

function Ensure-Image([string]$Tag, [string]$Dockerfile, [string]$Context) {
    cmd /c "docker image inspect $Tag >nul 2>&1"
    if ($LASTEXITCODE -eq 0) { return }
    Write-Host "Building Docker image $Tag (first time only)..."
    Invoke-Native "docker build -f `"$Dockerfile`" -t $Tag `"$Context`""
}

function Build-Psp {
    Ensure-Image 'pspconnect-psp' "$Root\psp\aemu\Dockerfile" "$Root\psp\aemu"
    Invoke-Native "docker run --rm -v `"${Root}:/src`" -e AEMU_LOG=$PspLog --entrypoint bash pspconnect-psp -l /src/tools/build-psp.sh"

    $game = Join-Path $Out 'PSP\GAME\PSPConnectUSBTest'
    New-Item -ItemType Directory -Force $game | Out-Null
    Copy-Item "$Root\psp\usbtest\EBOOT.PBP" $game -Force
    Copy-Item "$Root\psp\usblink\usblink.prx" $game -Force
}

function Build-Pc {
    Ensure-Image 'pspconnect-rust' "$Root\tools\docker\rust.Dockerfile" "$Root\tools\docker"
    $common = "docker run --rm -v `"${Root}:/work`" -v pspconnect-cargo:/usr/local/cargo/registry -v pspconnect-target:/work/pc/target -w /work/pc"
    $features = ''
    if (Test-Path "$Root\pro\app") {
        if ($env:RAVEN_BASE -eq '1') { $common += ' -e RAVEN_BASE=1' } else { $features = ' --features pspconnect/pro' }
    }
    # The game server first: the PC programs carry it inside (build.rs embeds out\server).
    Write-Host '== Game server (aemu_postoffice) for Windows'
    Invoke-Native "$common pspconnect-rust bash /work/pc/server/build-windows.sh /work/out/server"
    # The tests run on Linux in the container, with the server built for it (out\server-linux).
    Write-Host '== Game server for Linux (for the tests)'
    Invoke-Native "$common pspconnect-rust bash /work/pc/server/build-unix.sh /work/out/server-linux"
    Write-Host '== Rust unit tests'
    Invoke-Native "$common pspconnect-rust cargo test --workspace$features"
    Write-Host '== The game server on Linux: starts, answers, ends with its program'
    Invoke-Native "$common pspconnect-rust cargo test -p pspconnect --lib$features -- --ignored --test-threads=1 bundled_server"
    Write-Host '== Windows build'
    Invoke-Native "$common -e RUSTFLAGS=-Ctarget-feature=+crt-static pspconnect-rust bash -c `"cargo build --release --target x86_64-pc-windows-gnu --workspace$features && mkdir -p /work/out/PC && cp target/x86_64-pc-windows-gnu/release/*.exe /work/out/PC/`""
}

# The PSP files as one file: the Linux and macOS programs are built on GitHub, which does not
# build the PSP parts (a rebuilt usblink.prx differs by its build time) but takes these, so every
# system's program carries the same bytes. Paths in it are from out\, written with '/'.
function Build-PspZip {
    Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
    $zip = Join-Path $Out 'PSP-Connect-PSP.zip'
    if (Test-Path $zip) { Remove-Item $zip }
    $archive = [System.IO.Compression.ZipFile]::Open($zip, 'Create')
    try {
        foreach ($dir in 'memstick', 'PSP\GAME\PSPConnectUSBTest') {
            $files = @(Get-ChildItem (Join-Path $Out $dir) -Recurse -File | Sort-Object FullName)
            if ($files.Count -eq 0) { throw "out\$dir is empty: build the PSP parts first (.\build.ps1 psp)" }
            foreach ($file in $files) {
                $name = $file.FullName.Substring($Out.Length + 1).Replace('\', '/')
                [System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile($archive, $file.FullName, $name) | Out-Null
            }
        }
    } finally {
        $archive.Dispose()
    }
    Write-Host "$zip ($((Get-Item $zip).Length) bytes)"
}

if ($What -eq 'pspzip') { Build-PspZip; return }
Ensure-Docker
if ($What -in 'all', 'psp') { Build-Psp }
if ($What -in 'all', 'pc') { Build-Pc }
Write-Host "`nDone. Results are in $Out"
