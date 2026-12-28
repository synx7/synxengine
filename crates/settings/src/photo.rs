//! Windows Imaging Component handles decoding and downsampling in the gallery alone.
use common::{
    monitor::wide,
    project::{Image, LIMIT},
};
use std::{
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    ptr::null,
};
use windows::{
    Win32::{
        Foundation::GENERIC_READ,
        Graphics::Imaging::*,
        System::Com::{StructuredStorage::*, *},
    },
    core::{HSTRING, Result, w},
};
use windows_sys::Win32::UI::{Controls::Dialogs::*, WindowsAndMessaging::FindWindowW};

pub fn choose() -> std::result::Result<Option<(String, Image)>, &'static str> {
    let mut buffer = vec![0u16; 32768];
    let filters = wide("Pictures\0*.png;*.jpg;*.jpeg;*.bmp;*.tif;*.tiff\0");
    let mut dlg = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: unsafe { FindWindowW(null(), wide(super::TITLE).as_ptr()) },
        lpstrFilter: filters.as_ptr(),
        lpstrFile: buffer.as_mut_ptr(),
        nMaxFile: buffer.len() as u32,
        Flags: OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR | OFN_PATHMUSTEXIST | OFN_EXPLORER,
        ..Default::default()
    };
    if unsafe { GetOpenFileNameW(&mut dlg) } == 0 {
        return if unsafe { CommDlgExtendedError() } == 0 { Ok(None) } else { Err("Could not open the file picker.") };
    }
    let end = buffer.iter().position(|&n| n == 0).unwrap_or(buffer.len());
    let path = PathBuf::from(OsString::from_wide(&buffer[..end]));
    let name = path.file_stem().unwrap_or_default().to_string_lossy().chars().take(40).collect();
    decode(&path)
        .map(|img| Some((name, img)))
        .map_err(|_| "Could not read the picture. Try a PNG or JPEG under 100 MP.")
}

fn decode(path: &Path) -> Result<Image> {
    // This function runs on its own thread. Drop all COM objects before leaving the apartment.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let result = read(path);
        CoUninitialize();
        result
    }
}

fn read(path: &Path) -> Result<Image> {
    unsafe {
        let factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let decoder = factory.CreateDecoderFromFilename(
            &HSTRING::from(path),
            None,
            GENERIC_READ,
            WICDecodeMetadataCacheOnDemand,
        )?;
        let frame = decoder.GetFrame(0)?;
        let (mut width, mut height) = (0, 0);
        frame.GetSize(&mut width, &mut height)?;
        if width == 0 || height == 0 || u64::from(width) * u64::from(height) > 100_000_000 {
            return Err(windows::Win32::Foundation::E_INVALIDARG.into());
        }
        let orientation = frame
            .GetMetadataQueryReader()
            .ok()
            .and_then(|reader| {
                let mut value = PROPVARIANT::default();
                reader.GetMetadataByName(w!("/app1/ifd/{ushort=274}"), &mut value).ok()?;
                let n = PropVariantToUInt16(&value).ok();
                _ = PropVariantClear(&mut value);
                n
            })
            .unwrap_or(1);
        let divisor = width.max(height).max(LIMIT as u32) as u64;
        let scaled = |n| ((u64::from(n) * LIMIT as u64 + divisor / 2) / divisor).max(1) as u32;
        let scaler = factory.CreateBitmapScaler()?;
        scaler.Initialize(&frame, scaled(width), scaled(height), WICBitmapInterpolationModeFant)?;
        let source = WICConvertBitmapSource(&GUID_WICPixelFormat32bppPBGRA, &scaler)?;
        let transform = match orientation {
            2 => WICBitmapTransformFlipHorizontal,
            3 => WICBitmapTransformRotate180,
            4 => WICBitmapTransformFlipVertical,
            5 => WICBitmapTransformOptions(WICBitmapTransformRotate90.0 | WICBitmapTransformFlipHorizontal.0),
            6 => WICBitmapTransformRotate90,
            7 => WICBitmapTransformOptions(WICBitmapTransformRotate270.0 | WICBitmapTransformFlipHorizontal.0),
            8 => WICBitmapTransformRotate270,
            _ => WICBitmapTransformRotate0,
        };
        let rotator = factory.CreateBitmapFlipRotator()?;
        rotator.Initialize(&source, transform)?;
        rotator.GetSize(&mut width, &mut height)?;
        let mut pixels = vec![0u8; (width * height * 4) as usize];
        rotator.CopyPixels(null(), width * 4, &mut pixels)?;
        let rgb = pixels.as_chunks::<4>().0.iter().map(|p| [p[2], p[1], p[0]]).collect();
        Ok(Image { width: width as usize, height: height as usize, rgb })
    }
}

/// Keep an unsaved photo across tab changes without keeping decoded pixels in the gallery.
/// Windows removes this private file when its handle closes, even if the app exits abruptly.
pub struct Suspended {
    file: std::fs::File,
    width: usize,
    height: usize,
}

impl Suspended {
    pub fn store(photo: &Image) -> std::io::Result<Self> {
        use std::{io::Write, os::windows::fs::OpenOptionsExt};
        use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_TEMPORARY, FILE_FLAG_DELETE_ON_CLOSE};
        let path = std::env::temp_dir().join(format!("synxengine-{}-draft.tmp", std::process::id()));
        let mut file = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .read(true)
            .share_mode(0)
            .attributes(FILE_ATTRIBUTE_TEMPORARY)
            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
            .open(path)?;
        file.write_all(photo.rgb.as_flattened())?;
        Ok(Self { file, width: photo.width, height: photo.height })
    }

    pub fn restore(mut self) -> Option<Image> {
        use std::io::{Read, Seek};
        self.file.rewind().ok()?;
        let mut pixels = vec![[0u8; 3]; self.width * self.height];
        self.file.read_exact(pixels.as_flattened_mut()).ok()?;
        Some(Image { width: self.width, height: self.height, rgb: pixels.into() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_decoder_reads_png_and_rejects_text() {
        let base = Path::new(env!("CARGO_MANIFEST_DIR"));
        let image = decode(&base.join("../../assets/logo.png")).unwrap();
        assert_eq!(image.rgb.len(), image.width * image.height);
        assert!(image.width.max(image.height) <= LIMIT);
        assert!(image.rgb.iter().any(|&p| p != [0; 3]));
        assert!(decode(&base.join("Cargo.toml")).is_err());
        let draft = Suspended::store(&image).unwrap();
        assert_eq!(draft.restore(), Some(image));
    }
}
