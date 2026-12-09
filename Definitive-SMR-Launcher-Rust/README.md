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
$version = '1.14.0'
$exe = (Resolve-Path .\target\release\definitive-smr-launcher.exe).Path
ISCC.exe "/DAppVersion=$version" "/DLauncherExe=$exe" .\installer\installer.iss
```

## Publish

Upload `releases\Definitive-SMR-Launcher-Setup-1.14.0-x64.exe` as a release asset for `v1.14.0`. For subsequent releases, change the Cargo version, build a matching installer, and keep the filename pattern `Definitive-SMR-Launcher-Setup-<version>-x64.exe`. The in-app updater looks for that asset and checks the SHA-256 digest supplied by GitHub.

Installed and portable builds store settings, maps, and voice downloads under `%LOCALAPPDATA%\Definitive SMR Launcher\Data`. Local development and portable data folders are excluded from Git.
