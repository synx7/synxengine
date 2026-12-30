//! Downloads through the HTTPS code of Windows, with its proxy settings and certificate checks.
use common::monitor::wide;
use std::{
    ffi::c_void,
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::Win32::Networking::WinHttp::*;
use windows_sys::w;

const OFFLINE: &str = "Could not reach GitHub. Check your connection.";
/// The longest that one download may take.
const PATIENCE: Duration = Duration::from_secs(300);

struct Handle(*mut c_void);

impl Handle {
    fn new(raw: *mut c_void) -> Result<Handle, String> {
        if raw.is_null() { Err(OFFLINE.into()) } else { Ok(Handle(raw)) }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn check(ok: i32) -> Result<(), String> {
    if ok != 0 { Ok(()) } else { Err(OFFLINE.into()) }
}

/// Whether it is encrypted, the host, the port, and the rest.
fn split(url: &str) -> Option<(bool, &str, u16, &str)> {
    let (scheme, rest) = url.split_once("://")?;
    let secure = match scheme {
        "https" => true,
        "http" => false,
        _ => return None,
    };
    let (host, path) = rest.split_at(rest.find('/')?);
    let (host, port) = match host.split_once(':') {
        Some((host, port)) => (host, port.parse().ok()?),
        None => (host, if secure { 443 } else { 80 }),
    };
    Some((secure, host, port, path))
}

/// The file at `url`, refused when it has more than `limit` bytes.
pub fn get(url: &str, limit: usize) -> Result<Vec<u8>, String> {
    let (secure, host, port, path) = split(url).ok_or("The address of the update is wrong.")?;
    let start = Instant::now();
    // SAFETY: every pointer is to memory that lives until the end of the call it is passed to.
    unsafe {
        let session =
            Handle::new(WinHttpOpen(w!("synxengine-updater"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0))?;
        check(WinHttpSetTimeouts(session.0, 10_000, 10_000, 10_000, 20_000))?;
        let connection = Handle::new(WinHttpConnect(session.0, wide(host).as_ptr(), port, 0))?;
        let flags = if secure { WINHTTP_FLAG_SECURE } else { 0 };
        let path = wide(path);
        let request = WinHttpOpenRequest(connection.0, w!("GET"), path.as_ptr(), null(), null(), null(), flags);
        let request = Handle::new(request)?;
        for (option, value) in [
            // GitHub sends downloads on to another host. Never follow it to one without encryption.
            (WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP),
            (WINHTTP_OPTION_DISABLE_FEATURE, WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_AUTHENTICATION),
        ] {
            check(WinHttpSetOption(request.0, option, (&raw const value).cast(), 4))?;
        }
        // The newest release must not come from a cache on the way.
        let headers = w!("Cache-Control: no-cache\r\n");
        check(WinHttpSendRequest(request.0, headers, u32::MAX, null(), 0, 0, 0))?;
        check(WinHttpReceiveResponse(request.0, null_mut()))?;
        let number = |what: u32| {
            let (mut n, mut size) = (0u32, 4u32);
            let (what, to) = (what | WINHTTP_QUERY_FLAG_NUMBER, (&raw mut n).cast());
            check(WinHttpQueryHeaders(request.0, what, null(), to, &mut size, null_mut())).map(|()| n)
        };
        match number(WINHTTP_QUERY_STATUS_CODE)? {
            200 => {}
            403 | 429 => return Err("GitHub is busy. Trying again later.".into()),
            404 => return Err("GitHub has no update file right now.".into()),
            status => return Err(format!("GitHub answered with error {status}.")),
        }
        let (mut data, mut part) = (Vec::new(), vec![0u8; 65536]);
        loop {
            let mut n = 0;
            check(WinHttpReadData(request.0, part.as_mut_ptr().cast(), part.len() as u32, &mut n))?;
            if n == 0 {
                // Windows takes a connection that breaks for the end of the file.
                let whole = number(WINHTTP_QUERY_CONTENT_LENGTH).is_ok_and(|all| all as usize == data.len());
                return if whole { Ok(data) } else { Err("The download broke off. Trying again later.".into()) };
            }
            data.extend(&part[..n as usize]);
            if data.len() > limit {
                return Err("The update is larger than it should be.".into());
            }
            if start.elapsed() > PATIENCE {
                return Err("The download took too long. Trying again later.".into());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::{TcpListener, TcpStream},
    };

    #[test]
    fn addresses_are_split() {
        assert_eq!(split("https://github.com/a/b?c"), Some((true, "github.com", 443, "/a/b?c")));
        assert_eq!(split("http://127.0.0.1:8123/x"), Some((false, "127.0.0.1", 8123, "/x")));
        for bad in ["github.com/a", "ftp://a/b", "https://host", "http://host:port/a"] {
            assert_eq!(split(bad), None, "{bad}");
        }
    }

    /// The address of a file on a server that always gives this answer.
    fn serve(answer: &'static str) -> String {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/file", server.local_addr().unwrap());
        let reply = move |mut stream: TcpStream| -> std::io::Result<()> {
            // Closing before the whole request is read would cut the answer off.
            let mut asked = Vec::new();
            while !asked.ends_with(b"\r\n\r\n") {
                let mut part = [0; 2048];
                match stream.read(&mut part)? {
                    0 => return Ok(()),
                    n => asked.extend(&part[..n]),
                }
            }
            stream.write_all(answer.as_bytes())
        };
        // Windows may open a second connection that it never uses.
        std::thread::spawn(move || {
            server.incoming().flatten().for_each(|stream| _ = std::thread::spawn(move || reply(stream)));
        });
        url
    }

    #[test]
    fn answers_are_checked() {
        let ok = "HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello";
        assert_eq!(get(&serve(ok), 5), Ok(b"hello".to_vec()));
        assert!(get(&serve(ok), 4).unwrap_err().contains("larger"));
        assert!(get(&serve("HTTP/1.1 404 No\r\nContent-Length: 0\r\n\r\n"), 5).unwrap_err().contains("no update"));
        assert!(get(&serve("HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nhello"), 50).is_err(), "cut off");
    }

    /// GitHub sends downloads on to another host. This is the first release, which stays as it is.
    #[test]
    #[ignore = "needs the internet"]
    fn github_downloads_work() {
        let url = "https://github.com/synx7/synxengine/releases/download/v0.3.0/synxengine-setup.exe";
        let file = get(url, 16 << 20).unwrap();
        let hash = crate::release::sha256(&file).map(|b| format!("{b:02x}")).concat();
        assert_eq!(hash, "d9b0152116669b112212df9fcec4eddf8a86dce2413942dfa02a949ee41bafa5");
        assert!(get(&url.replace("setup", "nothing"), 4096).unwrap_err().contains("no update file"));
    }
}
