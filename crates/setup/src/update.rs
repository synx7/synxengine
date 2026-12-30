//! `--update`: look for a newer release, and let its own setup program install it.
//!
//! The wallpaper starts this 15 seconds after it starts, and then every six hours. It ends after each
//! check, so nothing of it stays in memory. It runs only a setup file whose description was signed
//! with the release key, whose checksum fits, and whose version is higher than this one.
use crate::{Res, UNDONE, http, install_dir, release, swap};
use common::{
    HOST_CLASS, MSG_CHECKED,
    config::Config,
    monitor::wide,
    update::{self, Report, Status},
};
use release::{Release, show, version};
use std::{
    env, fs,
    os::windows::{fs::OpenOptionsExt, process::CommandExt},
    path::Path,
    process::Command,
    ptr::null,
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0},
    Storage::FileSystem::FILE_SHARE_READ,
    System::Threading::{BELOW_NORMAL_PRIORITY_CLASS, CreateMutexW, ReleaseMutex, WaitForSingleObject},
    UI::WindowsAndMessaging::{FindWindowW, PostMessageW},
};
use windows_sys::w;

/// Where releases are, and the public half of the key they are signed with. `build.rs` sets both.
const FEED: &str = env!("SYNXENGINE_FEED");
static KEY: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/key.blob"));

/// Only one installer or updater works at a time.
pub struct Turn(HANDLE);

impl Turn {
    /// Wait up to this many milliseconds for the others.
    pub fn take(patience: u32) -> Option<Turn> {
        unsafe {
            let turn = CreateMutexW(null(), 0, w!("synxengine-setup"));
            if matches!(WaitForSingleObject(turn, patience), WAIT_OBJECT_0 | WAIT_ABANDONED) {
                return Some(Turn(turn));
            }
            CloseHandle(turn);
            None
        }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        unsafe {
            ReleaseMutex(self.0);
            CloseHandle(self.0);
        }
    }
}

pub fn run(manual: bool) -> Res<()> {
    let Some(_turn) = Turn::take(0) else { return Ok(()) };
    let mut report = Report::load().unwrap_or_else(|| Report::new(Status::Checking));
    let mut tell = |status| {
        report = Report { skip: report.skip.clone(), ..Report::new(status) };
        _ = report.save();
        report.skip.clone()
    };
    let skip = tell(Status::Checking);
    let tried = check(manual, &skip, |v| _ = tell(Status::Downloading(show(v))));
    let result = match tried {
        // The version that was installed has reported that itself.
        Ok(Found::Installed) => Ok(()),
        Ok(Found::Nothing) => {
            tell(Status::Current);
            Ok(())
        }
        Ok(Found::Broken(v)) => {
            report.skip = show(v);
            let why = format!("{} did not start on this computer, so {} is back.", report.skip, update::VERSION);
            report = Report { skip: report.skip.clone(), ..Report::new(Status::Failed(why.clone())) };
            _ = report.save();
            Err(why)
        }
        Err(why) => {
            tell(Status::Failed(why.clone()));
            Err(why)
        }
    };
    if result.is_ok() {
        // The next check can wait for hours. After a failure it comes sooner.
        unsafe { PostMessageW(FindWindowW(wide(HOST_CLASS).as_ptr(), null()), MSG_CHECKED, 0, 0) };
    }
    result
}

#[derive(Debug, PartialEq)]
enum Found {
    Nothing,
    Installed,
    /// This version did not start, and the old one is back.
    Broken(release::Version),
}

fn check(manual: bool, skip: &str, mut loading: impl FnMut(release::Version)) -> Res<Found> {
    // A copy in another folder, for example a build, has nothing to update.
    let me = env::current_exe().map_err(|e| e.to_string())?;
    if me.parent() != Some(&install_dir()?) {
        return Err("Only the installed app can update itself.".into());
    }
    // The last update could not delete the programs that were running then.
    swap::clean(&install_dir()?);
    if !manual && !Config::load().updates {
        return Ok(Found::Nothing);
    }
    let text = http::get(&format!("{FEED}/latest/download/synxengine-update.txt"), 4096)?;
    let text = String::from_utf8(text).unwrap_or_default();
    let release = Release::open(&text, KEY).ok_or("The update is not signed by synxengine, so it was refused.")?;
    let wanted = !(show(release.version) == skip && !manual);
    if Some(release.version) <= version(update::VERSION) || !wanted {
        return Ok(Found::Nothing);
    }
    loading(release.version);
    let url = format!("{FEED}/download/v{}/{}", show(release.version), update::PROGRAM);
    let file = http::get(&url, release.size)?;
    let folder = update::path().with_file_name("update");
    _ = fs::remove_dir_all(&folder);
    let done = install(&folder, &file, &release);
    _ = fs::remove_dir_all(&folder);
    done
}

/// Check the setup file, then run it. It must not change between the two.
fn install(folder: &Path, file: &[u8], release: &Release) -> Res<Found> {
    const DAMAGED: &str = "The download is damaged. Trying again later.";
    if !release.is(file) {
        return Err(DAMAGED.into());
    }
    let path = folder.join(update::PROGRAM);
    let write = || {
        fs::create_dir_all(folder)?;
        fs::write(&path, file)
    };
    write().map_err(|e| format!("Could not store the update: {e}"))?;
    // While this is open, others can read and run the file, but not change or replace it.
    let open = fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).open(&path);
    let mut open = open.map_err(|e| format!("Could not open the update: {e}"))?;
    let mut stored = Vec::new();
    std::io::Read::read_to_end(&mut open, &mut stored).map_err(|e| format!("Could not read the update: {e}"))?;
    if !release.is(&stored) {
        return Err(DAMAGED.into());
    }
    let status = Command::new(&path)
        .args(["--silent", "--from-update"])
        .current_dir(env::temp_dir())
        .creation_flags(BELOW_NORMAL_PRIORITY_CLASS)
        .status()
        .map_err(|e| format!("Could not start the update: {e}"))?;
    match status.code() {
        Some(0) => Ok(Found::Installed),
        Some(UNDONE) => Ok(Found::Broken(release.version)),
        _ => Err("Could not install the update. Nothing was changed.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The public key in the program is an RSA key with 3072 bits, so signatures have one size.
    #[test]
    fn the_release_key_has_the_right_kind() {
        assert_eq!(&KEY[..4], b"RSA1");
        assert_eq!(u32::from_le_bytes(KEY[4..8].try_into().unwrap()), 3072);
    }

    #[test]
    fn a_copy_elsewhere_does_not_update_itself() {
        assert!(check(true, "", |_| unreachable!()).unwrap_err().contains("installed app"));
    }

    #[test]
    fn a_file_with_another_checksum_never_runs() {
        let release = Release { version: [9, 0, 0], size: 4, hash: release::sha256(b"good") };
        let folder = env::temp_dir().join(format!("synxengine-update-{}", std::process::id()));
        assert!(install(&folder, b"evil", &release).unwrap_err().contains("damaged"));
        assert!(!folder.exists());
    }
}
