# scrcpy-gui

A simple Windows launcher for [scrcpy](https://github.com/Genymobile/scrcpy), which shows and controls an Android phone on a computer.

- Finds connected phones by itself, over USB or Wi-Fi, and lets you give them a nickname.
- Three quality levels to start with, and every scrcpy option for Windows if you want it. Rarely used ones are under **Advanced settings**.
- Recommends a bit rate for the video format, picture size and frame rate.
- Checks the settings before starting and explains problems in plain language.
- Remembers your settings, and shows the scrcpy command it runs.

## Install

1. Download [scrcpy for Windows](https://github.com/Genymobile/scrcpy/releases) and extract it. This launcher was made for scrcpy 5.2.
2. Download `scrcpy-gui.exe` from the Releases page of this project and put it in the scrcpy folder, next to `scrcpy.exe`.
3. Run `scrcpy-gui.exe` and follow the steps on the Start page to connect your phone.

## Build

Needs [Rust](https://rustup.rs).

```powershell
cargo build --release
```

The tests run the real scrcpy, so this folder must be inside the scrcpy folder:

```powershell
cargo test
```

This is an unofficial project, not affiliated with scrcpy or Genymobile.
