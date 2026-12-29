# How synxengine works

- `synxengine.exe` is the only program that keeps running. It holds a recorded loop and one number
  per character cell. It draws the cells that change, and nothing else.
- A library piece is JavaScript. A second, short-lived `synxengine.exe` runs it once in QuickJS and
  records the loop, so the script engine is never in the wallpaper's memory.
- Custom wallpapers use the same loops. A still image has no frame timer.
- `synxengine-settings.exe` is the gallery. It draws on the CPU, so it loads no graphics driver.
  **Create** starts its preview worker on demand and stops it when you leave the tab.
- A project embeds an RGB copy of its photo, up to 1024 pixels on the longest side, so the original
  can move.

Settings are in `%APPDATA%\synxengine\config.txt`. Recorded loops are in
`%LOCALAPPDATA%\synxengine\cache`, which you can delete at any time.

| Folder | What it holds |
|---|---|
| `crates/host` | The wallpaper: windows behind the icons, playback, tray icon |
| `crates/engine` | QuickJS, and the recorder that turns a piece into a loop |
| `crates/common` | Loop format, drawing, config, monitors, thumbnails, projects |
| `crates/settings` | The gallery and the Create editor |
| `crates/setup` | The installer |
| `crates/xtask` | Maintenance: pack the library, compare it with the original, time it |

## Maintenance

```powershell
# Format, lints and tests. Run this before a commit.
powershell -ExecutionPolicy Bypass -File tools\check.ps1
# Build the gallery in seconds instead of minutes.
cargo build --profile fast
# Make the icon and the logo in the gallery from the logo picture.
powershell -ExecutionPolicy Bypass -File tools\logo.ps1 -Logo assets\logo.png
# Update the art library from a checkout of ascii-magic-art.
cargo run --release -p xtask -- pack ..\ascii-magic-art
# Compare every piece with the original running in Node.
node tools\golden.mjs ..\ascii-magic-art > golden.txt
cargo run --release -p xtask -- verify golden.txt
# Draw the wallpapers in the README again. Needs ffmpeg and Git Bash.
bash tools/pictures.sh
# Measure the running wallpaper. To time screens that other windows cover, first build the player
# with: cargo build --release -p synxengine --features always-play
powershell -ExecutionPolicy Bypass -File tools\measure.ps1
```
