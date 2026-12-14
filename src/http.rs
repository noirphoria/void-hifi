use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

const DEFAULT_USER_AGENT: &str =
    concat!("VOID-HiFi/", env!("CARGO_PKG_VERSION"), " (Cross-Platform Rust Audio Player)");

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct HttpResponse {
    pub status: u16,
    pub url: String,
    pub content_type: String,
    pub body: Vec<u8>,
}

impl HttpResponse {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

fn shared_agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::AgentBuilder::new()
            .user_agent(DEFAULT_USER_AGENT)
            .timeout_connect(Duration::from_secs(12))
            .timeout_read(Duration::from_secs(30))
            .timeout_write(Duration::from_secs(20))
            .redirects(10)
            .try_proxy_from_env(true)
            .build()
    })
}

fn sanitize_header_part(raw: &str) -> String {
    raw.chars().filter(|c| *c != '\r' && *c != '\n' && *c != '\0').collect()
}

fn apply_headers(mut req: ureq::Request, headers: &[(&str, &str)], timeout_secs: u64) -> ureq::Request {
    if timeout_secs > 0 {
        req = req.timeout(Duration::from_secs(timeout_secs));
    }
    for &(k, v) in headers {
        let name = sanitize_header_part(k);
        let val = sanitize_header_part(v);
        if !name.trim().is_empty() {
            req = req.set(name.trim(), val.trim());
        }
    }
    req
}

fn read_response(resp: ureq::Response, max_bytes: usize) -> Result<HttpResponse, String> {
    let status = resp.status();
    let url = resp.get_url().to_string();
    let content_type = resp.content_type().to_string();
    let mut body = Vec::new();
    let mut reader = resp.into_reader().take(max_bytes as u64);
    reader
        .read_to_end(&mut body)
        .map_err(|e| format!("HTTP read error: {e}"))?;
    Ok(HttpResponse {
        status,
        url,
        content_type,
        body,
    })
}

fn execute_result(
    res: Result<ureq::Response, ureq::Error>,
    max_bytes: usize,
) -> Result<HttpResponse, String> {
    match res {
        Ok(resp) => read_response(resp, max_bytes),
        Err(ureq::Error::Status(_code, resp)) => read_response(resp, max_bytes),
        Err(ureq::Error::Transport(t)) => Err(format!("HTTP transport error: {t}")),
    }
}

pub fn get(url: &str, headers: &[(&str, &str)], timeout_secs: u64) -> Result<HttpResponse, String> {
    get_limited(url, headers, timeout_secs, 32 * 1024 * 1024)
}

pub fn get_limited(
    url: &str,
    headers: &[(&str, &str)],
    timeout_secs: u64,
    max_bytes: usize,
) -> Result<HttpResponse, String> {
    let req = apply_headers(shared_agent().get(url), headers, timeout_secs);
    execute_result(req.call(), max_bytes)
}

pub fn post_bytes(
    url: &str,
    headers: &[(&str, &str)],
    body: &[u8],
    timeout_secs: u64,
) -> Result<HttpResponse, String> {
    let req = apply_headers(shared_agent().post(url), headers, timeout_secs);
    execute_result(req.send_bytes(body), 32 * 1024 * 1024)
}

pub fn post_json(
    url: &str,
    headers: &[(&str, &str)],
    json_body: &str,
    timeout_secs: u64,
) -> Result<HttpResponse, String> {
    let mut req = apply_headers(shared_agent().post(url), headers, timeout_secs);
    let has_ct = headers
        .iter()
        .any(|(k, _)| k.eq_ignore_ascii_case("content-type"));
    if !has_ct {
        req = req.set("Content-Type", "application/json");
    }
    execute_result(req.send_bytes(json_body.as_bytes()), 32 * 1024 * 1024)
}

pub fn post_form(
    url: &str,
    headers: &[(&str, &str)],
    fields: &[(&str, &str)],
    timeout_secs: u64,
) -> Result<HttpResponse, String> {
    let mut encoded = String::new();
    for (idx, &(k, v)) in fields.iter().enumerate() {
        if idx > 0 {
            encoded.push('&');
        }
        encoded.push_str(&url_encode(k));
        encoded.push('=');
        encoded.push_str(&url_encode(v));
    }
    let mut req = apply_headers(shared_agent().post(url), headers, timeout_secs);
    let has_ct = headers
        .iter()
        .any(|(k, _)| k.eq_ignore_ascii_case("content-type"));
    if !has_ct {
        req = req.set("Content-Type", "application/x-www-form-urlencoded");
    }
    execute_result(req.send_bytes(encoded.as_bytes()), 16 * 1024 * 1024)
}

#[allow(dead_code)]
pub fn resolve_redirect_url(
    url: &str,
    headers: &[(&str, &str)],
    timeout_secs: u64,
) -> Result<String, String> {
    let req = apply_headers(shared_agent().head(url), headers, timeout_secs);
    match req.call() {
        Ok(resp) => Ok(resp.get_url().to_string()),
        Err(ureq::Error::Status(_, resp)) => {
            let final_url = resp.get_url().to_string();
            if final_url != url {
                return Ok(final_url);
            }
            // Some servers reject HEAD; fall back to a Range GET of 1 byte.
            let mut get_req = apply_headers(shared_agent().get(url), headers, timeout_secs);
            get_req = get_req.set("Range", "bytes=0-0");
            match get_req.call() {
                Ok(r) => Ok(r.get_url().to_string()),
                Err(ureq::Error::Status(_, r)) => Ok(r.get_url().to_string()),
                Err(ureq::Error::Transport(t)) => Err(format!("HTTP redirect resolve error: {t}")),
            }
        }
        Err(ureq::Error::Transport(t)) => Err(format!("HTTP redirect resolve error: {t}")),
    }
}

pub fn download_to_file(
    url: &str,
    headers: &[(&str, &str)],
    dest: &Path,
    timeout_secs: u64,
    cancel: Option<&AtomicBool>,
    progress: Option<&dyn Fn(u64, Option<u64>)>,
) -> Result<(u16, u64, String), String> {
    let req = apply_headers(shared_agent().get(url), headers, timeout_secs);
    let resp = match req.call() {
        Ok(r) => r,
        Err(ureq::Error::Status(code, _)) => {
            return Err(format!("HTTP {code} while downloading {url}"));
        }
        Err(ureq::Error::Transport(t)) => {
            return Err(format!("HTTP transport error: {t}"));
        }
    };
    let status = resp.status();
    let content_type = resp.content_type().to_string();
    let total = resp
        .header("content-length")
        .and_then(|v| v.parse::<u64>().ok());

    if let Some(parent) = dest.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let tmp = dest.with_extension("part");
    let mut file =
        std::fs::File::create(&tmp).map_err(|e| format!("Failed to create temp file: {e}"))?;
    let mut reader = resp.into_reader();
    let mut buf = [0u8; 64 * 1024];
    let mut written: u64 = 0;

    loop {
        if let Some(flag) = cancel {
            if flag.load(Ordering::Relaxed) {
                drop(file);
                let _ = std::fs::remove_file(&tmp);
                return Err("Download cancelled".to_string());
            }
        }
        let n = reader
            .read(&mut buf)
            .map_err(|e| format!("Download read error: {e}"))?;
        if n == 0 {
            break;
        }
        std::io::Write::write_all(&mut file, &buf[..n])
            .map_err(|e| format!("Download write error: {e}"))?;
        written += n as u64;
        if let Some(cb) = progress {
            cb(written, total);
        }
    }
    drop(file);
    if dest.exists() {
        let _ = std::fs::remove_file(dest);
    }
    std::fs::rename(&tmp, dest).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("Failed to finalize downloaded file: {e}")
    })?;
    Ok((status, written, content_type))
}

/// RFC 3986 percent-encoding (canonical helper shared across all VOID modules).
pub fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => {
                out.push('%');
                out.push_str(&format!("{:02X}", b));
            }
        }
    }
    out
}

/// Pure-Rust RFC 1321 MD5 hex digest (used for OpenSubsonic token auth and Last.fm API signatures).
pub fn md5_hex(input: &[u8]) -> String {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20,
        5, 9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23,
        6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    const K: [u32; 64] = [
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613,
        0xfd469501, 0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193,
        0xa679438e, 0x49b40821, 0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d,
        0x02441453, 0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed,
        0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a, 0xfffa3942, 0x8771f681, 0x6d9d6122,
        0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70, 0x289b7ec6, 0xeaa127fa,
        0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665, 0xf4292244,
        0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
        0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb,
        0xeb86d391,
    ];

    let bit_len = (input.len() as u64).wrapping_mul(8);
    let mut msg = input.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_le_bytes());

    let mut a0: u32 = 0x67452301;
    let mut b0: u32 = 0xefcdab89;
    let mut c0: u32 = 0x98badcfe;
    let mut d0: u32 = 0x10325476;

    for chunk in msg.chunks_exact(64) {
        let mut m = [0u32; 16];
        for (i, word) in chunk.chunks_exact(4).enumerate() {
            m[i] = u32::from_le_bytes([word[0], word[1], word[2], word[3]]);
        }
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i {
                0..=15 => ((b & c) | ((!b) & d), i),
                16..=31 => ((d & b) | ((!d) & c), (5 * i + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | (!d)), (7 * i) % 16),
            };
            let temp = d;
            d = c;
            c = b;
            let sum = a.wrapping_add(f).wrapping_add(K[i]).wrapping_add(m[g]);
            b = b.wrapping_add(sum.rotate_left(S[i]));
            a = temp;
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }

    let mut digest = [0u8; 16];
    digest[0..4].copy_from_slice(&a0.to_le_bytes());
    digest[4..8].copy_from_slice(&b0.to_le_bytes());
    digest[8..12].copy_from_slice(&c0.to_le_bytes());
    digest[12..16].copy_from_slice(&d0.to_le_bytes());

    let mut hex = String::with_capacity(32);
    for b in digest {
        hex.push_str(&format!("{:02x}", b));
    }
    hex
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn md5_rfc1321_vectors() {
        assert_eq!(md5_hex(b""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(md5_hex(b"a"), "0cc175b9c0f1b6a831c399e269772661");
        assert_eq!(md5_hex(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(
            md5_hex(b"message digest"),
            "f96b697d7cb7938d525a2f31aaf161d0"
        );
    }

    #[test]
    fn url_encode_handles_spaces_and_unicode() {
        assert_eq!(url_encode("hello world"), "hello%20world");
        assert_eq!(url_encode("a-b_c.d~e"), "a-b_c.d~e");
        assert_eq!(url_encode("a&b=c"), "a%26b%3Dc");
    }

    #[test]
    fn sanitize_strips_crlf() {
        assert_eq!(sanitize_header_part("abc\r\nX-Evil: 1"), "abcX-Evil: 1");
    }
}
