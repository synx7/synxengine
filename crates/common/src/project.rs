//! User art is data only. Each save has a fresh ID so recordings never refer to a different edit.
mod render;
use crate::{
    config,
    style::{Look, Style},
};
use std::{
    fs,
    io::{self, Read, Write},
    path::PathBuf,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

pub const SOURCES: [&str; 4] = ["Dusk", "Waves", "Blank", "Photo"];
pub const PALETTES: [&str; 6] = ["Original", "Rose", "Ice", "Amber", "Mint", "White"];
pub const MOTIONS: [&str; 4] = ["Still", "Sweep", "Ripple", "Rain"];
pub const LIMIT: usize = 1024;
const HEADER: usize = 1024;
const PHOTO: usize = 3;

#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub width: usize,
    pub height: usize,
    pub rgb: Arc<[[u8; 3]]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Project {
    pub name: String,
    pub source: usize,
    pub image: Option<Image>,
    pub style: Style,
    pub palette: usize,
    pub motion: usize,
    pub brightness: u32,
    pub invert: bool,
    pub caption: String,
    pub size: u32,
    pub position: u32,
    pub focus: u32,
}

impl Default for Project {
    fn default() -> Self {
        Self {
            name: "Afterglow".into(),
            source: 0,
            image: None,
            style: Style { look: Look::Ascii, ..Style::default() },
            palette: 0,
            motion: 1,
            brightness: 100,
            invert: false,
            caption: String::new(),
            size: 60,
            position: 50,
            focus: 50,
        }
    }
}

pub fn directory() -> PathBuf {
    config::config_path().with_file_name("projects")
}

pub fn is_project(id: &str) -> bool {
    id.strip_prefix("art-").is_some_and(|s| s.len() == 16 && s.bytes().all(|c| c.is_ascii_hexdigit()))
}

fn path(id: &str) -> Option<PathBuf> {
    is_project(id).then(|| directory().join(format!("{id}.synx")))
}

pub fn remove(id: &str) -> io::Result<()> {
    fs::remove_file(path(id).ok_or(io::ErrorKind::InvalidInput)?)
}

/// Read just the header for the list. Photos stay on disk until a card is visible.
pub fn list() -> Vec<(String, String)> {
    let mut entries: Vec<_> = fs::read_dir(directory())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let file = entry.path();
            let id = file.file_stem()?.to_str()?;
            if file != path(id)? {
                return None;
            }
            let mut input = fs::File::open(file.as_path()).ok()?;
            let (p, w, h) = Project::header(&mut input)?;
            if input.metadata().ok()?.len() != (HEADER + w * h * 3) as u64 {
                return None;
            }
            Some((id.to_owned(), p.name))
        })
        .collect();
    entries.sort_unstable_by(|a, b| b.0.cmp(&a.0));
    entries
}

impl Project {
    pub fn load(id: &str) -> Option<Self> {
        Self::read(fs::File::open(path(id)?).ok()?)
    }

    pub fn save(&self) -> io::Result<String> {
        let dir = directory();
        fs::create_dir_all(&dir)?;
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos() as u64;
        let id = format!("art-{stamp:016x}");
        let file = dir.join(format!("{id}.synx"));
        let mut out = fs::File::create_new(&file)?;
        let result = self.write(&mut out).and_then(|_| out.sync_all());
        drop(out);
        if let Err(e) = result {
            _ = fs::remove_file(file);
            return Err(e);
        }
        Ok(id)
    }

    fn write(&self, mut out: impl Write) -> io::Result<()> {
        let invalid = io::ErrorKind::InvalidInput;
        let img = if self.source == PHOTO { Some(self.image.as_ref().ok_or(invalid)?) } else { None };
        let (w, h) = img.map_or((0, 0), |i| (i.width, i.height));
        let fields = [
            self.source,
            self.palette,
            self.motion,
            self.brightness as usize,
            usize::from(self.invert),
            self.size as usize,
            self.position as usize,
            self.focus as usize,
            w,
            h,
        ];
        let values = fields.map(|v| v.to_string()).join(" ");
        let header = format!("SYNX1\n{values}\n{}\n{}\n{}\n", self.style.key(), self.name.trim(), self.caption);
        if header.len() > HEADER || self.name.chars().chain(self.caption.chars()).any(char::is_control) {
            return Err(invalid.into());
        }
        let mut buf = [0; HEADER];
        buf[..header.len()].copy_from_slice(header.as_bytes());
        Self::header(&mut &buf[..]).ok_or(invalid)?;
        out.write_all(&buf)?;
        if let Some(i) = img {
            if i.rgb.len() != w * h {
                return Err(invalid.into());
            }
            out.write_all(i.rgb.as_flattened())?;
        }
        Ok(())
    }

    fn header(input: &mut impl Read) -> Option<(Self, usize, usize)> {
        let mut buf = [0; HEADER];
        input.read_exact(&mut buf).ok()?;
        let mut lines = std::str::from_utf8(&buf).ok()?.lines();
        if lines.next()? != "SYNX1" {
            return None;
        }
        let mut values = lines.next()?.split_ascii_whitespace();
        let mut next = |max| values.next()?.parse::<usize>().ok().filter(|v| *v <= max);
        let source = next(SOURCES.len() - 1)?;
        let p = Self {
            source,
            palette: next(PALETTES.len() - 1)?,
            motion: next(MOTIONS.len() - 1)?,
            brightness: next(200)? as u32,
            invert: next(1)? != 0,
            size: next(100)? as u32,
            position: next(100)? as u32,
            focus: next(100)? as u32,
            style: Style::parse(lines.next()?)?,
            name: lines.next()?.to_owned(),
            caption: lines.next()?.to_owned(),
            image: None,
        };
        let (w, h) = (next(LIMIT)?, next(LIMIT)?);
        if p.name.trim().is_empty()
            || p.name.chars().count() > 40
            || p.caption.chars().count() > 64
            || (source == PHOTO) != (w * h > 0)
            || p.name.chars().chain(p.caption.chars()).any(char::is_control)
        {
            return None;
        }
        Some((p, w, h))
    }

    fn read(mut input: impl Read) -> Option<Self> {
        let (mut p, width, height) = Self::header(&mut input)?;
        if width * height > 0 {
            let mut rgb = vec![[0; 3]; width * height];
            input.read_exact(rgb.as_flattened_mut()).ok()?;
            p.image = Some(Image { width, height, rgb: rgb.into() });
        }
        Some(p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn embedded_photo_survives_without_original() {
        let p = Project {
            name: "L'été".into(),
            caption: "M = 夜".into(),
            source: PHOTO,
            image: Some(Image { width: 2, height: 1, rgb: Arc::from([[2, 3, 4], [255, 0, 20]]) }),
            ..Project::default()
        };
        let mut bytes = Vec::new();
        p.write(&mut bytes).unwrap();
        assert_eq!(Project::read(&bytes[..]), Some(p));
        assert!(Project::read(&bytes[..bytes.len() - 1]).is_none());
        bytes[6] = b'9';
        assert!(Project::read(&bytes[..]).is_none());
        assert!(!is_project("art-../../config"));
    }
    #[test]
    fn templates_do_not_embed_unused_photos() {
        let mut bytes = Vec::new();
        Project::default().write(&mut bytes).unwrap();
        assert_eq!(bytes.len(), HEADER);
        assert_eq!(Project::read(&bytes[..]), Some(Project::default()));
    }
}
