//! The signed description of a release: which version it is, and what its setup file must be.
//!
//! The first line is `synxengine <version> <bytes> <sha256>`. The second line is the signature of the
//! first, made by `tools/release.ps1`. The version is part of what is signed, so an older setup file
//! cannot be passed off as a newer one.
use std::ptr::{null, null_mut};
use windows_sys::Win32::Security::Cryptography::*;

const NAME: &str = "synxengine";
/// RSA with 3072 bits.
const SIGNATURE: usize = 384;
/// The largest setup file to accept.
const LARGEST: usize = 64 << 20;

pub type Version = [u16; 3];

#[derive(Debug, PartialEq)]
pub struct Release {
    pub version: Version,
    pub size: usize,
    pub hash: [u8; 32],
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut hash = [0; 32];
    // SAFETY: the sizes are those of the slices. This only fails for wrong arguments.
    let status = unsafe {
        BCryptHash(BCRYPT_SHA256_ALG_HANDLE, null(), 0, data.as_ptr(), data.len() as u32, hash.as_mut_ptr(), 32)
    };
    assert!(status == 0, "Windows could not make a checksum");
    hash
}

/// Three numbers, written in the one way they are written.
pub fn version(text: &str) -> Option<Version> {
    let parts: Vec<u16> = text.split('.').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    let v: Version = parts.try_into().ok()?;
    (show(v) == text).then_some(v)
}

pub fn show(v: Version) -> String {
    format!("{}.{}.{}", v[0], v[1], v[2])
}

fn hex(text: &str) -> Option<Vec<u8>> {
    let digits = text.is_ascii() && text.len().is_multiple_of(2);
    let byte = |i: usize| u8::from_str_radix(&text[i..i + 2], 16).ok();
    digits.then(|| (0..text.len()).step_by(2).map(byte).collect())?
}

fn signed(line: &str, signature: &[u8; SIGNATURE], key: &[u8]) -> bool {
    let hash = sha256(line.as_bytes());
    let padding = BCRYPT_PKCS1_PADDING_INFO { pszAlgId: BCRYPT_SHA256_ALGORITHM };
    // SAFETY: the sizes are those of the slices, and the key is released on every way out.
    unsafe {
        let mut public = null_mut();
        let (blob, size) = (BCRYPT_RSAPUBLIC_BLOB, key.len() as u32);
        if BCryptImportKeyPair(BCRYPT_RSA_ALG_HANDLE, null_mut(), blob, &mut public, key.as_ptr(), size, 0) != 0 {
            return false;
        }
        let ok = BCryptVerifySignature(
            public,
            (&raw const padding).cast(),
            hash.as_ptr(),
            32,
            signature.as_ptr(),
            SIGNATURE as u32,
            BCRYPT_PAD_PKCS1,
        );
        BCryptDestroyKey(public);
        ok == 0
    }
}

impl Release {
    /// Read a description that was signed with `key`. Nothing in it counts before that is certain.
    pub fn open(text: &str, key: &[u8]) -> Option<Release> {
        let mut lines = text.lines();
        let (line, signature) = (lines.next()?, hex(lines.next()?)?.try_into().ok()?);
        if lines.next().is_some() || !signed(line, &signature, key) {
            return None;
        }
        let words: Vec<&str> = line.split(' ').collect();
        let [NAME, v, size, hash] = words[..] else { return None };
        let size = size.parse().ok().filter(|s| (1..=LARGEST).contains(s))?;
        Some(Release { version: version(v)?, size, hash: hex(hash)?.try_into().ok()? })
    }

    pub fn is(&self, file: &[u8]) -> bool {
        file.len() == self.size && sha256(file) == self.hash
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A new key, and a function that signs with it.
    fn key() -> (Vec<u8>, impl Fn(&str) -> String) {
        unsafe {
            let mut pair = null_mut();
            assert_eq!(BCryptGenerateKeyPair(BCRYPT_RSA_ALG_HANDLE, &mut pair, 3072, 0), 0);
            assert_eq!(BCryptFinalizeKeyPair(pair, 0), 0);
            let (mut public, mut n) = (vec![0u8; 1024], 0);
            let (blob, room) = (BCRYPT_RSAPUBLIC_BLOB, public.len() as u32);
            assert_eq!(BCryptExportKey(pair, null_mut(), blob, public.as_mut_ptr(), room, &mut n, 0), 0);
            public.truncate(n as usize);
            let sign = move |line: &str| {
                let hash = sha256(line.as_bytes());
                let padding = BCRYPT_PKCS1_PADDING_INFO { pszAlgId: BCRYPT_SHA256_ALGORITHM };
                let (mut out, mut n) = ([0u8; SIGNATURE], 0);
                let info = (&raw const padding).cast();
                let ok = BCryptSignHash(pair, info, hash.as_ptr(), 32, out.as_mut_ptr(), 384, &mut n, BCRYPT_PAD_PKCS1);
                assert_eq!((ok, n), (0, 384));
                format!("{line}\n{}\n", out.map(|b| format!("{b:02x}")).concat())
            };
            (public, sign)
        }
    }

    #[test]
    fn only_a_signed_description_opens() {
        let (public, sign) = key();
        let hash = sha256(b"setup").map(|b| format!("{b:02x}")).concat();
        let line = |v: &str| format!("synxengine {v} 5 {hash}");
        let good = sign(&line("1.2.3"));
        let release = Release::open(&good, &public).unwrap();
        assert_eq!(release.version, [1, 2, 3]);
        assert!(release.is(b"setup") && !release.is(b"other") && !release.is(b"setup+"));

        // The same signature under another version, a changed signature, another key, and no key.
        assert_eq!(Release::open(&good.replace("1.2.3", "1.2.4"), &public), None);
        let last = if good.ends_with("0\n") { "1\n" } else { "0\n" };
        assert_eq!(Release::open(&format!("{}{last}", &good[..good.len() - 2]), &public), None);
        assert_eq!(Release::open(&good, &key().0), None);
        assert_eq!(Release::open(&good, b""), None);
    }

    #[test]
    fn signed_nonsense_is_refused_too() {
        let (public, sign) = key();
        let hash = "ab".repeat(32);
        for line in [
            format!("synxclip 1.2.3 5 {hash}"),
            format!("synxengine 1.2 5 {hash}"),
            format!("synxengine 1.2.3 0 {hash}"),
            format!("synxengine 1.2.3 999999999 {hash}"),
            format!("synxengine 1.2.3 5 {hash}ab"),
            format!("synxengine 1.2.3 5 {hash} more"),
            "synxengine 1.2.3 5 xyz".into(),
            String::new(),
        ] {
            assert_eq!(Release::open(&sign(&line), &public), None, "{line}");
        }
        for text in ["", "synxengine", "synxengine 1.2.3 5 ab\nzz\n", "a\nb\nc\n", "a\n\u{e9}\u{e9}\n"] {
            assert_eq!(Release::open(text, &public), None, "{text}");
        }
    }

    #[test]
    fn versions_have_one_form_and_an_order() {
        assert_eq!(version("0.10.2"), Some([0, 10, 2]));
        assert!(version("0.10.0") > version("0.9.9"));
        for bad in ["1.2", "1.2.3.4", "01.2.3", "1.2.+3", "1.2.3-beta", "v1.2.3", "1.2.70000", ""] {
            assert_eq!(version(bad), None, "{bad}");
        }
    }

    #[test]
    fn checksums_are_sha256() {
        let empty = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        assert_eq!(sha256(b"").to_vec(), hex(empty).unwrap());
    }
}
