//! Replaces program files, all of them or none, also while they run: Windows does not let anyone
//! write to a running program, but it does let them rename it.
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

/// Files that were replaced, and where the old ones are.
pub struct Swap {
    /// The place of each file, and its old version if there was one.
    files: Vec<(PathBuf, Option<PathBuf>)>,
}

/// A virus scanner may hold a new file for a moment.
fn patient<T>(f: impl Fn() -> io::Result<T>) -> io::Result<T> {
    let mut tries = 0;
    loop {
        match f() {
            Err(_) if tries < 40 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(100));
            }
            done => return done,
        }
    }
}

/// `program.exe` becomes `program.exe.old3`, the first such name that is free.
fn spare(path: &Path) -> PathBuf {
    let name = |i: u32| {
        let mut name = path.as_os_str().to_owned();
        name.push(format!(".old{i}"));
        PathBuf::from(name)
    };
    // A leftover goes away here, unless its program still runs.
    (0..).map(name).find(|p| fs::remove_file(p).is_ok() || !p.exists()).unwrap()
}

impl Swap {
    pub fn new(dir: &Path, files: &[(&str, &[u8])]) -> io::Result<Swap> {
        let new = |name: &str| dir.join(format!("{name}.new"));
        let mut swap = Swap { files: Vec::new() };
        let result = (|| {
            // The slow part comes first, while everything still works as before.
            for (name, data) in files {
                fs::write(new(name), data)?;
            }
            for (name, _) in files {
                let path = dir.join(name);
                let old = if path.exists() {
                    let old = spare(&path);
                    patient(|| fs::rename(&path, &old))?;
                    Some(old)
                } else {
                    None
                };
                swap.files.push((path.clone(), old));
                patient(|| fs::rename(new(name), &path))?;
            }
            Ok(())
        })();
        if let Err(e) = result {
            swap.undo();
            files.iter().for_each(|(name, _)| _ = fs::remove_file(new(name)));
            return Err(e);
        }
        Ok(swap)
    }

    /// Bring the old files back.
    pub fn undo(self) {
        for (path, old) in self.files.iter().rev() {
            // The new file may be running. Its name is what matters.
            if fs::remove_file(path).is_err() && path.exists() {
                _ = patient(|| fs::rename(path, spare(path)));
            }
            if let Some(old) = old {
                _ = patient(|| fs::rename(old, path));
            }
        }
    }
}

/// Delete what earlier updates left, except programs that still run.
pub fn clean(dir: &Path) {
    for file in fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = file.file_name().to_string_lossy().into_owned();
        if name.contains(".exe.old") || name.ends_with(".exe.new") {
            _ = fs::remove_file(file.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{env, os::windows::fs::OpenOptionsExt, process::Command};

    fn folder(name: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!("synxengine-swap-{name}-{}", std::process::id()));
        _ = fs::remove_dir_all(&dir);
        fs::create_dir(&dir).unwrap();
        dir
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> =
            fs::read_dir(dir).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        names
    }

    #[test]
    fn files_are_replaced_and_can_come_back() {
        let dir = folder("back");
        fs::write(dir.join("a.exe"), "old a").unwrap();
        let swap = || Swap::new(&dir, &[("a.exe", b"new a"), ("b.exe", b"new b")]).unwrap();
        swap().undo();
        assert_eq!((names(&dir), fs::read(dir.join("a.exe")).unwrap()), (vec!["a.exe".into()], b"old a".to_vec()));
        swap();
        clean(&dir);
        assert_eq!(names(&dir), ["a.exe", "b.exe"]);
        assert_eq!(fs::read(dir.join("a.exe")).unwrap(), b"new a");
        fs::remove_dir_all(dir).unwrap();
    }

    /// The second file cannot be moved, so the first one must come back.
    #[test]
    fn one_file_that_is_held_keeps_all_old_ones() {
        let dir = folder("held");
        for name in ["a.exe", "b.exe"] {
            fs::write(dir.join(name), "old").unwrap();
        }
        let held = fs::OpenOptions::new().read(true).share_mode(1).open(dir.join("b.exe")).unwrap();
        assert!(Swap::new(&dir, &[("a.exe", b"new"), ("b.exe", b"new")]).is_err());
        assert_eq!(names(&dir), ["a.exe", "b.exe"]);
        assert_eq!(fs::read(dir.join("a.exe")).unwrap(), b"old");
        drop(held);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_running_program_can_be_replaced_twice() {
        let dir = folder("runs");
        let exe = dir.join("a.exe");
        let system = PathBuf::from(env::var_os("SystemRoot").unwrap()).join("System32");
        fs::copy(system.join("ping.exe"), &exe).unwrap();
        let mut child =
            Command::new(&exe).args(["-n", "30", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        for new in [&b"first"[..], b"second"] {
            Swap::new(&dir, &[("a.exe", new)]).unwrap();
            assert_eq!(fs::read(&exe).unwrap(), new);
        }
        clean(&dir);
        assert_eq!(names(&dir), ["a.exe", "a.exe.old0"], "the running one stays");
        assert!(child.try_wait().unwrap().is_none());
        child.kill().unwrap();
        child.wait().unwrap();
        patient(|| fs::remove_file(dir.join("a.exe.old0"))).unwrap();
        fs::remove_dir_all(dir).unwrap();
    }
}
