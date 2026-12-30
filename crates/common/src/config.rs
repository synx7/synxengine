//! Settings as `key=value` lines in `%APPDATA%\synxengine\config.txt`.
use crate::style::Style;
use std::{
    collections::BTreeMap,
    env, fs, io,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Fit {
    /// Re-lay the art out for the monitor when the piece supports it, else fill or show it whole.
    #[default]
    Auto,
    /// Cover the monitor and crop what does not fit.
    Fill,
    /// Show the whole piece with a margin.
    Whole,
}

impl Fit {
    pub const ALL: [Fit; 3] = [Fit::Auto, Fit::Fill, Fit::Whole];

    pub fn name(self) -> &'static str {
        match self {
            Fit::Auto => "auto",
            Fit::Fill => "fill",
            Fit::Whole => "whole",
        }
    }

    pub fn parse(s: &str) -> Option<Fit> {
        Fit::ALL.into_iter().find(|f| f.name() == s)
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Config {
    pub piece: String,
    /// Monitor id to piece, for monitors that do not use `piece`.
    pub monitors: BTreeMap<String, String>,
    pub fit: Fit,
    pub style: Style,
    pub max_fps: u32,
    pub pause_on_battery: bool,
    pub favorites: Vec<String>,
    /// Minutes until another piece is picked. 0 keeps the same one.
    pub change_every: u32,
    /// Pick only from the favourites, if there are any.
    pub only_favorites: bool,
    /// Look for a new version now and then, and install it.
    pub updates: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            piece: "matrix-rain".into(),
            monitors: BTreeMap::new(),
            fit: Fit::Auto,
            style: Style::default(),
            max_fps: 15,
            pause_on_battery: true,
            favorites: Vec::new(),
            change_every: 0,
            only_favorites: false,
            updates: true,
        }
    }
}

impl Config {
    pub fn piece_for(&self, monitor: &str) -> &str {
        self.monitors.get(monitor).unwrap_or(&self.piece)
    }

    pub fn parse(text: &str) -> Config {
        let mut c = Config::default();
        for (key, value) in text.lines().filter_map(|l| l.split_once('=')) {
            let value = value.trim();
            match key.trim() {
                "piece" if is_slug(value) => c.piece = value.into(),
                "fit" => c.fit = Fit::parse(value).unwrap_or_default(),
                "style" => c.style = Style::parse(value).unwrap_or_default(),
                "max_fps" => c.max_fps = value.parse().unwrap_or(c.max_fps).clamp(1, 60),
                "pause_on_battery" => c.pause_on_battery = value != "false",
                "favorites" => c.favorites = value.split(',').filter(|s| is_slug(s)).map(String::from).collect(),
                "change_every" => c.change_every = value.parse().unwrap_or(0).min(60 * 24 * 7),
                "only_favorites" => c.only_favorites = value == "true",
                "updates" => c.updates = value != "false",
                k => {
                    if let Some(id) = k.strip_prefix("monitor.")
                        && is_slug(value)
                    {
                        c.monitors.insert(id.into(), value.into());
                    }
                }
            }
        }
        c
    }

    pub fn to_text(&self) -> String {
        let mut s = format!(
            "piece={}\nfit={}\nstyle={}\nmax_fps={}\npause_on_battery={}\nchange_every={}\nonly_favorites={}\nupdates={}\nfavorites={}\n",
            self.piece,
            self.fit.name(),
            self.style.key(),
            self.max_fps,
            self.pause_on_battery,
            self.change_every,
            self.only_favorites,
            self.updates,
            self.favorites.join(",")
        );
        for (id, piece) in &self.monitors {
            s += &format!("monitor.{id}={piece}\n");
        }
        s
    }

    pub fn load() -> Config {
        fs::read_to_string(config_path()).map(|t| Config::parse(&t)).unwrap_or_default()
    }

    pub fn save(&self) -> io::Result<()> {
        let path = config_path();
        fs::create_dir_all(path.with_file_name(""))?;
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, self.to_text())?;
        fs::rename(tmp, path)
    }
}

/// The app used to be called asciiwall. Take its settings along, once.
pub fn migrate() {
    let old = |var| PathBuf::from(env::var_os(var).unwrap_or_default()).join("asciiwall");
    if !config_path().exists() && old("APPDATA").join("config.txt").exists() {
        _ = fs::create_dir_all(app_dir("APPDATA"));
        _ = fs::copy(old("APPDATA").join("config.txt"), config_path());
        _ = fs::remove_dir_all(old("LOCALAPPDATA").join("cache"));
    }
    crate::autostart::migrate();
}

/// Slugs become file names, so nothing else is accepted.
pub fn is_slug(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn app_dir(var: &str) -> PathBuf {
    PathBuf::from(env::var_os(var).unwrap_or_default()).join("synxengine")
}

/// Everything the app keeps outside its own folder.
pub fn data_dirs() -> [PathBuf; 2] {
    ["APPDATA", "LOCALAPPDATA"].map(app_dir)
}

pub fn config_path() -> PathBuf {
    app_dir("APPDATA").join("config.txt")
}

pub fn cache_dir() -> PathBuf {
    app_dir("LOCALAPPDATA").join("cache")
}

/// Where the recording of a piece for one monitor size lives.
pub fn reel_path(piece: &str, w: u32, h: u32, fit: Fit, style: &Style, max_fps: u32) -> PathBuf {
    if crate::project::is_project(piece) {
        return cache_dir().join(format!("{piece}-{w}x{h}-{}-{max_fps}.v{}", fit.name(), crate::reel::VERSION));
    }
    let name = format!("{piece}-{w}x{h}-{}-{max_fps}-{}.v{}", fit.name(), style.key(), crate::reel::VERSION);
    cache_dir().join(name)
}

/// The first seconds of a recording that is still being made, for something to show meanwhile.
pub fn early_path(reel: &Path) -> PathBuf {
    reel.with_extension("early")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_survives_a_round_trip() {
        let mut c = Config { piece: "moonlit-sea".into(), fit: Fit::Whole, max_fps: 12, ..Config::default() };
        (c.style.look, c.style.chars) = (crate::style::Look::Dots, "o=O".into());
        (c.favorites, c.change_every, c.only_favorites) = (vec!["plasma".into(), "campfire".into()], 60, true);
        c.updates = false;
        c.monitors.insert(r"\\?\DISPLAY#GSM5B09#5&1".into(), "matrix-rain".into());
        assert_eq!(Config::parse(&c.to_text()), c);
    }

    #[test]
    fn bad_values_fall_back() {
        let c = Config::parse("piece=../../evil\nmax_fps=900\nfit=?\nnoise\n");
        assert_eq!((c.piece.as_str(), c.max_fps, c.fit), ("matrix-rain", 60, Fit::Auto));
    }
}
