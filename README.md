<div align="center">

<img src="assets/logo.png" alt="" width="110">

# synxengine

Live ASCII art wallpapers for Windows 10 and 11.<br>
**734 animated wallpapers. Under 6 MB of memory. About 3% of one CPU core.**

<a href="https://github.com/synx7/synxengine/releases/latest/download/synxengine-setup.exe"><img src="https://img.shields.io/badge/Download_for_Windows-9.8_MB-f0318f?style=for-the-badge&labelColor=1c0010" alt="Download for Windows, 9.8 MB" height="40"></a>

<img src="docs/hero.webp" alt="Sea Torii Sunset: a shrine gate in moving water, drawn in dots" width="960">

</div>

## Light on your PC

One small program stays running. It replays a recorded loop and draws only the characters that
change. There is no browser, no video decoder and no Direct3D.

| Playing on two monitors | One CPU core | Whole CPU | Memory |
|---|---|---|---|
| Cyberpunk Alley | 1.7% | 0.05% | 3.5 MB |
| Digital Rain | 2.6% | 0.08% | 5.1 MB |
| Sea Torii Sunset | 3.2% | 0.10% | 5.7 MB |

- **It stops when you cannot see it.** A maximised window or a full-screen game stops the
  drawing on that monitor. Locking the PC or turning the screens off stops it everywhere.
- **It is small on disk.** The installer is 9.8 MB. The player, with all 734 wallpapers inside, is 3 MB.
- **The gallery is a separate program.** It uses about 26 MB while it is open, and nothing after you close it.

<sub>Measured with 0.3.0 on an i9-14900KS and Windows 11, over 60 seconds, at 15 frames per second and
default settings, on a 1920 x 1080 and a 1080 x 1920 monitor. CPU comes from the cycle counter of the
process, memory is its private working set. More density or more frames per second use more CPU.</sub>

## Wallpapers

| | |
|---|---|
| <img src="docs/alley.webp" alt="Cyberpunk Alley"> | <img src="docs/black-hole.webp" alt="Black Hole"> |
| <img src="docs/fuji.webp" alt="Fuji Dawn Lake"> | <img src="docs/aurora.webp" alt="Northern Lights"> |
| <img src="docs/harbour.webp" alt="Harbour Neon Skyline"> | <img src="docs/matrix.webp" alt="Digital Rain"> |

Every wallpaper can change its look: dots, ASCII, numbers, binary, blocks, lines, dither or your
own characters. This is one scene in four of them, at the size it has on the monitor.

<img src="docs/looks.webp" alt="One pagoda drawn as dots, dense ASCII, binary and dither">

## The app

Pick a wallpaper and see it play. Double-click to set it, on all monitors or on one. It fits
landscape and vertical screens. Mark favourites, and let it change the wallpaper by itself.

<img src="docs/gallery.png" alt="The Wallpapers page, with the chosen wallpaper playing above the gallery">

**Look** changes how every wallpaper is drawn. You see it at once, here and on the desktop.

<img src="docs/look.png" alt="The Look page, with sliders for density, dot size, contrast and speed">

**Create** makes a wallpaper from your own photo, a built-in scene or text. Pick a look, colours
and a motion, then save it to the gallery. Photos never leave your PC.

<img src="docs/create.png" alt="The Create editor">

## Install

[Download the installer](https://github.com/synx7/synxengine/releases/latest/download/synxengine-setup.exe)
and run it. It installs for your account only and needs no admin rights. It is not signed, so
Windows may show a warning. Choose **More info**, then **Run anyway**.

After that it updates itself. It looks for a new version after the start and every six hours, and
your settings stay. An update must carry the signature of this project, or it is refused. If a new
version does not start, the old one comes back. You can turn this off under Settings, and still
press **Check now** there. Version 0.3.0 cannot do this yet, so install the next one by hand.

Uninstall it under Settings, Apps. That keeps the wallpapers you made, in
`%APPDATA%\synxengine\projects`.

## Build it

You need [Rust](https://rustup.rs) 1.100 or later and a C compiler: the Visual Studio C++ build
tools, or [llvm-mingw](https://github.com/mstorsjo/llvm-mingw) for the gnullvm toolchain.

```powershell
cargo build --release --workspace
cargo run --release -p xtask -- dist target\release dist\synxengine-setup.exe
.\dist\synxengine-setup.exe
```

[How it works, and how to maintain it](docs/development.md)

## Credits

The wallpapers come from [ascii-magic-art](https://github.com/kailashsr38/ascii-magic-art). The app
is made with [Rune](https://github.com/anomalyco/rune), and records wallpapers with
[QuickJS-ng](https://github.com/quickjs-ng/quickjs). The code is MIT. The art, fonts and other
bundled parts keep their own licences, which are in [`licenses`](licenses).
