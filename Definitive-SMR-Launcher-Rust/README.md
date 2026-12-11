# Definitive SMR Launcher for Windows

This folder contains the Rust launcher source. Install the Windows x64 setup from [GitHub Releases](https://github.com/ageekhere/Definitive-SMR-Launcher/releases). The launcher uses the Microsoft Edge WebView2 Runtime.

## Build

From this directory in PowerShell, with stable Rust and the Visual Studio C++ build tools and Windows SDK installed:

```powershell
cargo build --release --locked
cargo test --release --locked
```

The release executable is in `target\release\definitive-smr-launcher.exe`. To build the setup package with Inno Setup, run the following with `ISCC.exe` on PATH. Match the setup version to `Cargo.toml`.

```powershell
$version = '1.16.0'
$exe = (Resolve-Path .\target\release\definitive-smr-launcher.exe).Path
ISCC.exe "/DAppVersion=$version" "/DLauncherExe=$exe" .\installer\installer.iss
```

## Publish

Upload `releases\Definitive-SMR-Launcher-Setup-1.16.0-x64.exe` as a release asset for `v1.16.0`. For subsequent releases, change the Cargo version, build a matching installer, and keep the filename pattern `Definitive-SMR-Launcher-Setup-<version>-x64.exe`. The in-app updater looks for that asset and checks the SHA-256 digest supplied by GitHub.

Previous launcher versions stored settings, maps, and voice downloads under `%LOCALAPPDATA%\Definitive SMR Launcher\Data`. The launcher stores data beside its executable and migrates existing AppData on startup. Runtime folders are excluded from Git.

## Bundled narration runtime

The installer includes Piper 1.9.0 from [OHF-Voice](https://github.com/OHF-Voice/piper1-gpl/releases/tag/v1.9.0) and embedded CPython 3.13.17 for Windows x64. The launcher starts Piper locally through that interpreter. Voice models are downloaded separately. No system Python is required.

The runtime is in assets/piper, and its bundled packages retain their license notices. Upload piper_tts-1.9.0.tar.gz alongside the installer as the upstream Piper source archive.
