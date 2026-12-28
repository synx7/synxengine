# asciiwall

Animated ASCII art as a live wallpaper for Windows 10 and 11. It plays the 734 pieces of
[ascii-magic-art](https://github.com/kailashsr38/ascii-magic-art) behind your desktop icons, on
every monitor, landscape or vertical.

## Build and run

You need [Rust](https://rustup.rs) 1.100 or later and a C compiler: the Visual Studio C++ build
tools for the MSVC toolchain, or [llvm-mingw](https://github.com/mstorsjo/llvm-mingw) on `PATH` for
the gnullvm one.

```powershell
cargo build --release
.\target\release\asciiwall.exe
```

Keep `asciiwall.exe` and `asciiwall-settings.exe` in the same folder.

- Left-click the tray icon to open the gallery. Pick a picture, then press "Set as wallpaper".
- Right-click it for a random piece, pause, start with Windows, and quit.

## How it stays light

- `asciiwall.exe` is the only program that keeps running. It holds a recorded loop and one number
  per character cell. It draws the cells that change, and nothing else.
- A piece is JavaScript. A second, short-lived `asciiwall.exe` runs it once in QuickJS and records
  the loop, so the script engine is never in the wallpaper's memory.
- A monitor stops when a maximised or full-screen window covers it. Everything stops when the
  screens are off or the session is locked, and on battery if you want that.
- `asciiwall-settings.exe` is the gallery, made with [Rune](https://github.com/anomalyco/rune). It
  runs only while it is open, and draws on the CPU, so it loads no graphics driver.

## Layout

| Folder | What it holds |
|---|---|
| `crates/host` | The wallpaper: windows behind the icons, playback, tray icon |
| `crates/engine` | QuickJS, and the recorder that turns a piece into a loop |
| `crates/common` | Loop format, drawing, config, monitors, thumbnails |
| `crates/settings` | The gallery |
| `crates/xtask` | Maintenance: pack the library, compare it with the original, time it |

Settings are in `%APPDATA%\asciiwall\config.txt`. Recorded loops are in
`%LOCALAPPDATA%\asciiwall\cache`, which you can delete at any time.

## Maintenance

```powershell
# Update the art library from a checkout of ascii-magic-art.
cargo run --release -p xtask -- pack ..\ascii-magic-art
# Compare every piece with the original running in Node.
node tools\golden.mjs ..\ascii-magic-art > golden.txt
cargo run --release -p xtask -- verify golden.txt
# Measure the running wallpaper.
powershell -ExecutionPolicy Bypass -File tools\measure.ps1
```

`cargo build --profile fast` builds the gallery in seconds instead of minutes while you work on it.

## Licences

The code is MIT. The bundled art, engine, fonts and ported controls keep their own licences, which
are in `licenses`. Two pieces, Ocean Sunset and Starry Ridge, are made from Unsplash photos: see
`licenses/ascii-magic-art-NOTICE.txt`.
