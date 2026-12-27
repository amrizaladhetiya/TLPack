use std::ffi::c_void;
use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::ptr;

use windows::Win32::Foundation::GetLastError;
use windows::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
    WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_ADDREQ_FLAG_ADD, WINHTTP_ADDREQ_FLAG_REPLACE,
    WINHTTP_FLAG_SECURE, WINHTTP_OPEN_REQUEST_FLAGS, WINHTTP_QUERY_CONTENT_LENGTH,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpAddRequestHeaders,
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
    WinHttpSendRequest, WinHttpSetTimeouts,
};
use windows::core::{HSTRING, PCWSTR, w};

const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024; // 4 MiB safety cap
const BROWSER_USER_AGENT: PCWSTR = w!(
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36"
);

/// Response returned by the native Windows WinHTTP client.
pub struct HttpResponse {
    pub status: u16,
    pub body: Vec<u8>,
}

impl HttpResponse {
    pub fn text_lossy(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    /// Returns a compact, single-line snippet of the response body suitable for log diagnostics.
    pub fn body_snippet(&self, max_chars: usize) -> String {
        let raw = self.text_lossy();
        let compact: String = raw
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .take(max_chars)
            .collect();
        compact.trim().to_string()
    }
}

/// Lightweight native Windows WinHTTP session (TLS via OS SChannel, zero OpenSSL/Tokio).
pub struct WinHttpClient {
    session: WinHttpHandle,
}

impl WinHttpClient {
    pub fn new(timeout_ms: u32) -> Result<Self, String> {
        let session = open_session()?;
        let t = timeout_ms.clamp(1_000, 60_000) as i32;
        // SAFETY: `session.0` is a valid non-null HINTERNET session handle.
        unsafe {
            WinHttpSetTimeouts(session.0, t, t, t, t)
                .map_err(|e| format!("WinHttpSetTimeouts failed: {e}"))?;
        }
        Ok(Self { session })
    }

    pub fn get(&self, url: &str, headers: &[(&str, &str)]) -> Result<HttpResponse, String> {
        self.request("GET", url, headers, None)
    }

    pub fn download_to_file<F>(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        dest: &Path,
        max_bytes: u64,
        mut on_progress: F,
    ) -> Result<u64, String>
    where
        F: FnMut(u64, Option<u64>),
    {
        let parsed = ParsedUrl::parse(url)?;
        let host_w = HSTRING::from(parsed.host.as_str());
        let method_w = HSTRING::from("GET");
        let path_w = HSTRING::from(parsed.path_and_query.as_str());

        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create download dir {}: {e}", parent.display()))?;
        }
        let mut out_file = File::create(dest)
            .map_err(|e| format!("failed to create download file {}: {e}", dest.display()))?;

        // SAFETY: Standard synchronous WinHTTP GET stream with RAII handles.
        unsafe {
            let hconnect = WinHttpConnect(self.session.0, &host_w, parsed.port, 0);
            if hconnect.is_null() {
                return Err(format!(
                    "WinHttpConnect({}) failed: {:?}",
                    parsed.host,
                    GetLastError()
                ));
            }
            let connect_guard = WinHttpHandle(hconnect);

            let flags = if parsed.is_https {
                WINHTTP_FLAG_SECURE
            } else {
                WINHTTP_OPEN_REQUEST_FLAGS(0)
            };

            let hrequest = WinHttpOpenRequest(
                connect_guard.0,
                &method_w,
                &path_w,
                PCWSTR::null(),
                PCWSTR::null(),
                ptr::null(),
                flags,
            );
            if hrequest.is_null() {
                return Err(format!("WinHttpOpenRequest failed: {:?}", GetLastError()));
            }
            let request_guard = WinHttpHandle(hrequest);

            for (name, value) in headers {
                let header_line = format!("{name}: {value}\r\n");
                let wide: Vec<u16> = header_line.encode_utf16().collect();
                WinHttpAddRequestHeaders(
                    request_guard.0,
                    &wide,
                    WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE,
                )
                .map_err(|e| format!("WinHttpAddRequestHeaders('{name}') failed: {e}"))?;
            }

            WinHttpSendRequest(request_guard.0, None, None, 0, 0, 0)
                .map_err(|e| format!("WinHttpSendRequest({}) failed: {e}", parsed.host))?;

            WinHttpReceiveResponse(request_guard.0, ptr::null_mut())
                .map_err(|e| format!("WinHttpReceiveResponse({}) failed: {e}", parsed.host))?;

            let mut status_code: u32 = 0;
            let mut status_len: u32 = size_of::<u32>() as u32;
            let mut header_idx: u32 = 0;
            WinHttpQueryHeaders(
                request_guard.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some(&mut status_code as *mut u32 as *mut c_void),
                &mut status_len,
                &mut header_idx,
            )
            .map_err(|e| format!("WinHttpQueryHeaders(STATUS_CODE) failed: {e}"))?;

            if !(200..300).contains(&status_code) {
                return Err(format!("download failed with HTTP {status_code}"));
            }

            let mut content_len: u32 = 0;
            let mut cl_size: u32 = size_of::<u32>() as u32;
            let mut cl_idx: u32 = 0;
            let total_opt = if WinHttpQueryHeaders(
                request_guard.0,
                WINHTTP_QUERY_CONTENT_LENGTH | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some(&mut content_len as *mut u32 as *mut c_void),
                &mut cl_size,
                &mut cl_idx,
            )
            .is_ok()
                && content_len > 0
            {
                Some(u64::from(content_len))
            } else {
                None
            };

            let mut downloaded: u64 = 0;
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                let mut available: u32 = 0;
                WinHttpQueryDataAvailable(request_guard.0, &mut available)
                    .map_err(|e| format!("WinHttpQueryDataAvailable failed: {e}"))?;
                if available == 0 {
                    break;
                }

                let to_read = (available as usize).min(buf.len()) as u32;
                let mut read_now: u32 = 0;
                WinHttpReadData(
                    request_guard.0,
                    buf.as_mut_ptr() as *mut c_void,
                    to_read,
                    &mut read_now,
                )
                .map_err(|e| format!("WinHttpReadData failed: {e}"))?;
                if read_now == 0 {
                    break;
                }

                downloaded = downloaded.saturating_add(u64::from(read_now));
                if downloaded > max_bytes {
                    return Err(format!("download exceeded {} MiB safety limit", max_bytes / (1024 * 1024)));
                }
                out_file
                    .write_all(&buf[..read_now as usize])
                    .map_err(|e| format!("failed writing update file: {e}"))?;
                on_progress(downloaded, total_opt);
            }

            out_file
                .flush()
                .map_err(|e| format!("failed flushing update file: {e}"))?;
            Ok(downloaded)
        }
    }

    pub fn post_form(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        form_body: &[u8],
    ) -> Result<HttpResponse, String> {
        let mut all_headers = Vec::with_capacity(headers.len() + 1);
        all_headers.push((
            "Content-Type",
            "application/x-www-form-urlencoded; charset=utf-8",
        ));
        all_headers.extend_from_slice(headers);
        self.request("POST", url, &all_headers, Some(form_body))
    }

    pub fn post_json(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        json_body: &[u8],
    ) -> Result<HttpResponse, String> {
        self.request("POST", url, headers, Some(json_body))
    }

    fn request(
        &self,
        method: &str,
        url: &str,
        headers: &[(&str, &str)],
        body: Option<&[u8]>,
    ) -> Result<HttpResponse, String> {
        let parsed = ParsedUrl::parse(url)?;
        let host_w = HSTRING::from(parsed.host.as_str());
        let method_w = HSTRING::from(method);
        let path_w = HSTRING::from(parsed.path_and_query.as_str());

        // SAFETY: Standard synchronous WinHTTP connect/open/send/receive sequence with RAII handles.
        unsafe {
            let hconnect = WinHttpConnect(self.session.0, &host_w, parsed.port, 0);
            if hconnect.is_null() {
                return Err(format!(
                    "WinHttpConnect({}) failed: {:?}",
                    parsed.host,
                    GetLastError()
                ));
            }
            let connect_guard = WinHttpHandle(hconnect);

            let flags = if parsed.is_https {
                WINHTTP_FLAG_SECURE
            } else {
                WINHTTP_OPEN_REQUEST_FLAGS(0)
            };

            let hrequest = WinHttpOpenRequest(
                connect_guard.0,
                &method_w,
                &path_w,
                PCWSTR::null(),
                PCWSTR::null(),
                ptr::null(),
                flags,
            );
            if hrequest.is_null() {
                return Err(format!("WinHttpOpenRequest failed: {:?}", GetLastError()));
            }
            let request_guard = WinHttpHandle(hrequest);

            for (name, value) in headers {
                let header_line = format!("{name}: {value}\r\n");
                let wide: Vec<u16> = header_line.encode_utf16().collect();
                WinHttpAddRequestHeaders(
                    request_guard.0,
                    &wide,
                    WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE,
                )
                .map_err(|e| format!("WinHttpAddRequestHeaders('{name}') failed: {e}"))?;
            }

            let (body_ptr, body_len) = match body {
                Some(bytes) if !bytes.is_empty() => {
                    let len = u32::try_from(bytes.len())
                        .map_err(|_| "HTTP request body exceeds u32 length".to_string())?;
                    (Some(bytes.as_ptr() as *const c_void), len)
                }
                _ => (None, 0),
            };

            WinHttpSendRequest(request_guard.0, None, body_ptr, body_len, body_len, 0)
                .map_err(|e| format!("WinHttpSendRequest({}) failed: {e}", parsed.host))?;

            WinHttpReceiveResponse(request_guard.0, ptr::null_mut())
                .map_err(|e| format!("WinHttpReceiveResponse({}) failed: {e}", parsed.host))?;

            let mut status_code: u32 = 0;
            let mut status_len: u32 = size_of::<u32>() as u32;
            let mut header_idx: u32 = 0;
            WinHttpQueryHeaders(
                request_guard.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some(&mut status_code as *mut u32 as *mut c_void),
                &mut status_len,
                &mut header_idx,
            )
            .map_err(|e| format!("WinHttpQueryHeaders(STATUS_CODE) failed: {e}"))?;

            let mut response_body = Vec::new();
            loop {
                let mut available: u32 = 0;
                WinHttpQueryDataAvailable(request_guard.0, &mut available)
                    .map_err(|e| format!("WinHttpQueryDataAvailable failed: {e}"))?;
                if available == 0 {
                    break;
                }

                let chunk_len = available as usize;
                if response_body.len().saturating_add(chunk_len) > MAX_RESPONSE_BYTES {
                    return Err("HTTP response exceeded 4 MiB safety limit".to_string());
                }

                let prev_len = response_body.len();
                response_body.resize(prev_len + chunk_len, 0);
                let mut read_now: u32 = 0;
                WinHttpReadData(
                    request_guard.0,
                    response_body[prev_len..].as_mut_ptr() as *mut c_void,
                    available,
                    &mut read_now,
                )
                .map_err(|e| format!("WinHttpReadData failed: {e}"))?;
                response_body.truncate(prev_len + read_now as usize);
                if read_now == 0 {
                    break;
                }
            }

            Ok(HttpResponse {
                status: status_code as u16,
                body: response_body,
            })
        }
    }
}

/// RFC 3986 percent-encoding for UTF-8 form/query values.
pub fn url_encode(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len() * 2);
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0F) as usize] as char);
        }
    }
    out
}

fn open_session() -> Result<WinHttpHandle, String> {
    // SAFETY: Standard WinHttpOpen using OS automatic proxy -> default proxy -> direct fallback.
    unsafe {
        for access_type in [
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
            WINHTTP_ACCESS_TYPE_NO_PROXY,
        ] {
            let h = WinHttpOpen(
                BROWSER_USER_AGENT,
                access_type,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            );
            if !h.is_null() {
                return Ok(WinHttpHandle(h));
            }
        }
        Err(format!("WinHttpOpen failed: {:?}", GetLastError()))
    }
}

struct WinHttpHandle(*mut c_void);

// SAFETY: WinHTTP HINTERNET session handles are thread-safe per Win32 documentation.
unsafe impl Send for WinHttpHandle {}
unsafe impl Sync for WinHttpHandle {}

impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

struct ParsedUrl {
    is_https: bool,
    host: String,
    port: u16,
    path_and_query: String,
}

impl ParsedUrl {
    fn parse(url: &str) -> Result<Self, String> {
        let (is_https, rest, default_port) = if let Some(r) = url.strip_prefix("https://") {
            (true, r, 443u16)
        } else if let Some(r) = url.strip_prefix("http://") {
            (false, r, 80u16)
        } else {
            return Err(format!("unsupported URL scheme (expected http/https): {url}"));
        };

        let (authority, path_and_query) = match rest.find('/') {
            Some(idx) => (&rest[..idx], &rest[idx..]),
            None => (rest, "/"),
        };

        if authority.is_empty() {
            return Err(format!("URL is missing host: {url}"));
        }

        let (host, port) = if let Some(bracket_end) = authority.strip_prefix('[').and_then(|s| s.find(']')) {
            let ipv6 = &authority[1..=bracket_end];
            let after = &authority[bracket_end + 2..];
            let port = if let Some(port_str) = after.strip_prefix(':') {
                port_str
                    .parse::<u16>()
                    .map_err(|_| format!("invalid port in URL: {url}"))?
            } else {
                default_port
            };
            (ipv6.to_string(), port)
        } else if let Some((h, port_str)) = authority.rsplit_once(':') {
            let port = port_str
                .parse::<u16>()
                .map_err(|_| format!("invalid port in URL: {url}"))?;
            (h.to_string(), port)
        } else {
            (authority.to_string(), default_port)
        };

        Ok(Self {
            is_https,
            host,
            port,
            path_and_query: path_and_query.to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_http_and_https_urls_with_custom_ports() {
        let google = ParsedUrl::parse(
            "https://translate.googleapis.com/translate_a/single?client=gtx&sl=auto&tl=id&dt=t",
        )
        .unwrap();
        assert!(google.is_https);
        assert_eq!(google.host, "translate.googleapis.com");
        assert_eq!(google.port, 443);
        assert!(google.path_and_query.starts_with("/translate_a/single?"));

        let ollama = ParsedUrl::parse("http://127.0.0.1:11434/v1/chat/completions").unwrap();
        assert!(!ollama.is_https);
        assert_eq!(ollama.host, "127.0.0.1");
        assert_eq!(ollama.port, 11434);
        assert_eq!(ollama.path_and_query, "/v1/chat/completions");
    }

    #[test]
    fn percent_encodes_spaces_newlines_and_symbols() {
        assert_eq!(url_encode("Hello world!"), "Hello%20world%21");
        assert_eq!(url_encode("a+b=c&d\ne"), "a%2Bb%3Dc%26d%0Ae");
    }
}
