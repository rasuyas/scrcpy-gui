# scrcpy-gui

A simple Windows app to show and control your Android phone on your computer, using [scrcpy](https://github.com/Genymobile/scrcpy).

![Start page](screenshots/start.png)

## Install

1. Download [scrcpy for Windows](https://github.com/Genymobile/scrcpy/releases) and extract it (made for scrcpy 5.2).
2. Download [scrcpy-gui.exe](https://github.com/rasuyas/scrcpy-gui/releases/latest) and put it in the scrcpy folder.
3. Open it, connect your phone and press **Start mirroring**.

The app looks for a new version on GitHub when it opens. Press **Update** at the bottom left to install it.

## Settings

![Picture page](screenshots/picture.png)

## Build

With [Rust](https://rustup.rs): `cargo build --release`. The tests (`cargo test`) need scrcpy.exe in a parent folder.

## License

[Apache 2.0](LICENSE). Unofficial, not affiliated with scrcpy.
