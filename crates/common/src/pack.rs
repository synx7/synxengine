//! LZMS through the Windows Compression API, so the exes carry no compression code.
use std::ptr::{null, null_mut};
use windows_sys::Win32::Storage::Compression::*;

pub fn pack(data: &[u8]) -> Vec<u8> {
    unsafe {
        let mut c = null_mut();
        assert!(CreateCompressor(COMPRESS_ALGORITHM_LZMS, null(), &mut c) != 0);
        // One block, so files can share what they have in common.
        let block = data.len() as u32;
        SetCompressorInformation(c, COMPRESS_INFORMATION_CLASS_BLOCK_SIZE, (&raw const block).cast(), 4);
        let mut out = vec![0u8; data.len() + 4096];
        let mut n = 0;
        let ok = Compress(c, data.as_ptr().cast(), data.len(), out.as_mut_ptr().cast(), out.len(), &mut n);
        CloseCompressor(c);
        assert!(ok != 0, "compression failed");
        out.truncate(n);
        out
    }
}

pub fn unpack(packed: &[u8]) -> Option<Vec<u8>> {
    unsafe {
        let mut d = null_mut();
        if CreateDecompressor(COMPRESS_ALGORITHM_LZMS, null(), &mut d) == 0 {
            return None;
        }
        let mut n = 0;
        // The first call only reports the size.
        Decompress(d, packed.as_ptr().cast(), packed.len(), null_mut(), 0, &mut n);
        let mut data = vec![0u8; n];
        let ok = Decompress(d, packed.as_ptr().cast(), packed.len(), data.as_mut_ptr().cast(), n, &mut n);
        CloseDecompressor(d);
        (ok != 0 && n > 0).then_some(data)
    }
}
