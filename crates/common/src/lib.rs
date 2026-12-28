//! Shared by the wallpaper host, the recorder and the settings app.
pub mod autostart;
pub mod config;
pub mod monitor;
pub mod pack;
pub mod raster;
pub mod reel;
pub mod thumbs;

/// Page background and default ink, from upstream `renderTo`.
pub const BG: u32 = 0x09090b;
pub const INK: u32 = 0xe4e4e7;
/// Tile glyphs at or above this value are halftone dots, not code points.
pub const DOT: u32 = 0x11_0000;
/// Dot radii as a share of the dot pitch, smallest to largest.
pub const DOT_RADII: [f32; 4] = [0.0786, 0.1965, 0.334, 0.5187];

/// Class name of the host's hidden window, and the message that makes it re-read the config.
pub const HOST_CLASS: &str = "asciiwall-host";
pub const MSG_RELOAD: u32 = 0x8001;
/// A recording has something new in the cache.
pub const MSG_RECORDED: u32 = 0x8002;
