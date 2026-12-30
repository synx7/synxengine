//! Shared by the wallpaper host, the recorder and the settings app.
pub mod autostart;
pub mod config;
pub mod monitor;
pub mod pack;
pub mod project;
pub mod raster;
pub mod reel;
pub mod style;
pub mod thumbs;
pub mod update;

/// Page background and default ink, from upstream `renderTo`.
pub const BG: u32 = 0x09090b;
pub const INK: u32 = 0xe4e4e7;
/// Tile glyphs at or above these values are halftone dots and squares, not code points. The low
/// byte is the radius, or half the side, in 200ths of the cell.
pub const DOT: u32 = 0x11_0000;
pub const SQUARE: u32 = 0x11_0100;

/// Number of the icon inside both exes, in the form that `LoadImageW` takes.
pub const ICON: *const u16 = std::ptr::without_provenance(1);

/// Class name of the host's hidden window, and the message that makes it re-read the config.
pub const HOST_CLASS: &str = "synxengine-host";
pub const MSG_RELOAD: u32 = 0x8001;
/// A recording has something new in the cache.
pub const MSG_RECORDED: u32 = 0x8002;
/// The updater looked for a new version and is done.
pub const MSG_CHECKED: u32 = 0x8004;
