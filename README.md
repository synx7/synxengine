# synxengine

<img src="assets/logo.png" alt="" width="160">

Animated ASCII art as a live wallpaper for Windows 10 and 11. It plays the 734 pieces of
[ascii-magic-art](https://github.com/kailashsr38/ascii-magic-art) behind your desktop icons, on
every monitor, landscape or vertical.

## Install

Run `synxengine-setup.exe`. It installs for your account only, into
`%LOCALAPPDATA%\Programs\synxengine`, and needs no admin rights. Run a newer one to update: your
settings stay. Remove it under Settings, Apps, like any other program. The file is not signed, so
Windows may warn about it on another PC.

## Build and run

You need [Rust](https://rustup.rs) 1.100 or later and a C compiler: the Visual Studio C++ build
tools for the MSVC toolchain, or [llvm-mingw](https://github.com/mstorsjo/llvm-mingw) on `PATH` for
the gnullvm one.

```powershell
cargo build --release
.\target\release\synxengine.exe
```

Keep `synxengine.exe` and `synxengine-settings.exe` in the same folder.

- Left-click the tray icon to open the gallery. Double-click a picture to set it. Looks and
  settings take effect at once.
- The heart on a picture adds it to your favourites. Settings can change the wallpaper by itself,
  between all pieces or only your favourites.
- Right-click it for a random piece, pause, start with Windows, and quit.

## Make your own wallpaper

Open **Create**. Start with Dusk, Waves or a blank canvas for text. **Import image** opens a
local PNG, JPEG, BMP or TIFF. Pick a look or type your own characters. Adjust the palette,
brightness, contrast, density and text, then try Sweep, Ripple or Rain. **Still** turns motion
off. Selecting a motion or speed previews one loop. Use **Play once** to replay it.
Check Landscape and Portrait before saving. For a photo, **Crop focus** moves the crop
along the longer side. **Whole** in Settings shows the full photo.

**Save to gallery** adds a new project to **My art**. Select a monitor and double-click the
card to apply it. Each project keeps its own look and motion. Use **Edit a copy** to change
either. To delete a project, first take it off every monitor and confirm deletion on its card.

Projects are stored in `%APPDATA%\synxengine\projects`. Photos stay local. The project embeds
an RGB copy up to 1024 pixels on its longest side, so the original can move. Uninstalling
keeps these files. Save before closing the gallery to keep a draft.

## How it stays light

- `synxengine.exe` is the only program that keeps running. It holds a recorded loop and one number
  per character cell. It draws the cells that change, and nothing else.
- Create starts its preview worker on demand. Leaving the tab stops it and releases the preview.
  An unsaved photo can move to a private temporary file until you return or close the gallery.
  Custom wallpapers use the same cached loops as the library. Still images have no frame timer.
- A library piece is JavaScript. A second, short-lived `synxengine.exe` runs it once in QuickJS and records
  the loop, so the script engine is never in the wallpaper's memory.
- A monitor stops when a maximised or full-screen window covers it. Everything stops when the
  screens are off or the session is locked, and on battery if you want that.
- `synxengine-settings.exe` is the gallery, made with [Rune](https://github.com/anomalyco/rune). It
  runs only while it is open, and draws on the CPU, so it loads no graphics driver.

## Size and cost

The Windows release of 0.3.0 includes the editor. The installer is 9.90 MB, up from 9.86 MB
in 0.2.0. The installed player is 2.96 MB and the gallery is 18.15 MB (decimal sizes).

With the gallery closed, the wallpaper used about 5 MiB of private working memory in both
versions on an i9-14900KS with Windows 11. The test used Andaman Teal Beach, Dense ASCII,
300% density and 15 fps with a 1920 x 1080 monitor and a 1080 x 1920 monitor. To time both
screens while other windows cover them, build the host with `--features always-play`. Use the
normal build for everyday use so covered screens can pause.

The original pieces are 4.3 MB of JavaScript. They pack to 0.9 MB. More density and more frames per
second cost more CPU.

## Layout

| Folder | What it holds |
|---|---|
| `crates/host` | The wallpaper: windows behind the icons, playback, tray icon |
| `crates/engine` | QuickJS, and the recorder that turns a piece into a loop |
| `crates/common` | Loop format, drawing, config, monitors, thumbnails |
| `crates/settings` | The gallery and Create editor |
| `crates/setup` | The installer |
| `crates/xtask` | Maintenance: pack the library, compare it with the original, time it |

Settings are in `%APPDATA%\synxengine\config.txt`. Recorded loops are in
`%LOCALAPPDATA%\synxengine\cache`, which you can delete at any time.

## Maintenance

```powershell
# Make dist\synxengine-setup.exe.
cargo build --release --workspace; cargo run --release -p xtask -- dist
# Make the icon and the logo in the gallery from the logo picture.
powershell -ExecutionPolicy Bypass -File tools\logo.ps1 -Logo assets\logo.png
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
