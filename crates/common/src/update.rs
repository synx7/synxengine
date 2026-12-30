//! What the three programs know about updates. The installer looks for them, see `crates/setup`. The
//! wallpaper starts it on time, and the window shows what it reports.
use crate::config;
use std::{
    fs, io,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

/// The installer, as it is called next to the other two programs, and its arguments.
pub const PROGRAM: &str = "synxengine-setup.exe";
pub const CHECK: &str = "--update";
pub const MANUAL: &str = "--manual";
/// All programs of one release have the same version.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// A check that is not done after this many seconds has ended without a word.
const LIMIT: u64 = 600;

#[derive(Clone, PartialEq, Debug)]
pub enum Status {
    Checking,
    /// The version on its way.
    Downloading(String),
    /// There is nothing newer.
    Current,
    /// The version that reports this was just installed.
    Installed,
    Failed(String),
}

#[derive(Clone, PartialEq, Debug)]
pub struct Report {
    /// Seconds since 1970.
    pub at: u64,
    /// The version that is installed, which is the one that wrote this.
    pub by: String,
    /// A version that did not start here. It is not tried again by itself.
    pub skip: String,
    pub status: Status,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

pub fn path() -> PathBuf {
    config::cache_dir().with_file_name("update.txt")
}

impl Report {
    pub fn new(status: Status) -> Report {
        Report { at: now(), by: VERSION.into(), skip: String::new(), status }
    }

    fn to_text(&self) -> String {
        let (word, detail) = match &self.status {
            Status::Checking => ("checking", ""),
            Status::Downloading(v) => ("downloading", v.as_str()),
            Status::Current => ("current", ""),
            Status::Installed => ("installed", ""),
            Status::Failed(why) => ("failed", why.as_str()),
        };
        format!("{word}\t{}\t{}\t{}\t{detail}\n", self.at, self.by, self.skip)
    }

    fn parse(text: &str) -> Option<Report> {
        let f: Vec<&str> = text.trim_end_matches('\n').splitn(5, '\t').collect();
        let [word, at, by, skip, detail] = f[..] else { return None };
        let status = match word {
            "checking" => Status::Checking,
            "downloading" => Status::Downloading(detail.into()),
            "current" => Status::Current,
            "installed" => Status::Installed,
            "failed" => Status::Failed(detail.into()),
            _ => return None,
        };
        Some(Report { at: at.parse().ok()?, by: by.into(), skip: skip.into(), status })
    }

    pub fn load() -> Option<Report> {
        Report::parse(&fs::read_to_string(path()).ok()?)
    }

    pub fn save(&self) -> io::Result<()> {
        let path = path();
        fs::create_dir_all(path.with_file_name(""))?;
        let tmp = path.with_extension("tmp");
        fs::write(&tmp, self.to_text())?;
        fs::rename(tmp, path)
    }

    /// The updater works on it right now.
    pub fn busy(&self) -> bool {
        matches!(self.status, Status::Checking | Status::Downloading(_)) && now().saturating_sub(self.at) < LIMIT
    }

    /// Another version was installed while this one stayed open.
    pub fn replaced(&self) -> bool {
        self.by != VERSION
    }

    /// For the user.
    pub fn words(&self) -> String {
        if self.replaced() {
            return format!("{} is installed. Open this window again to use it.", self.by);
        }
        let ago = match now().saturating_sub(self.at) / 60 {
            0 => "just now".into(),
            1 => "1 minute ago".into(),
            m @ 2..60 => format!("{m} minutes ago"),
            60..120 => "1 hour ago".into(),
            m @ 120..2880 => format!("{} hours ago", m / 60),
            m => format!("{} days ago", m / 1440),
        };
        match &self.status {
            Status::Checking if self.busy() => "Looking for a new version...".into(),
            Status::Downloading(v) if self.busy() => format!("Downloading and checking {v}..."),
            Status::Checking | Status::Downloading(_) => "The last check did not finish.".into(),
            Status::Current => format!("You have the newest version. Checked {ago}."),
            Status::Installed => format!("Updated to {} {ago}.", self.by),
            Status::Failed(why) => why.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_survive_a_round_trip() {
        for status in [
            Status::Checking,
            Status::Downloading("1.2.3".into()),
            Status::Current,
            Status::Installed,
            Status::Failed("No connection. Try later.".into()),
        ] {
            let r = Report { at: 1_800_000_000, by: "1.2.2".into(), skip: "0.9.0".into(), status };
            assert_eq!(Report::parse(&r.to_text()), Some(r));
        }
        for bad in ["", "current", "current\tx\t1.0.0\t\t", "nope\t1\t1.0.0\t\t", "current\t1\t1.0.0"] {
            assert_eq!(Report::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_check_that_never_ended_is_not_busy() {
        let mut r = Report::new(Status::Checking);
        assert!(r.busy() && r.words().starts_with("Looking"));
        r.at -= LIMIT;
        assert!(!r.busy() && r.words().contains("did not finish"));
    }

    /// The new wallpaper checks again soon. The old window must still know that it is old.
    #[test]
    fn an_old_window_knows_it_was_replaced() {
        for status in [Status::Installed, Status::Current] {
            let mut r = Report::new(status);
            assert!(!r.replaced());
            r.by = "99.0.0".into();
            assert!(r.replaced() && r.words().starts_with("99.0.0 is installed"));
        }
    }
}
