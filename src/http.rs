//! A small HTTP/1.1 server for one local user: one thread per connection, one request each.
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const MAX_CONNECTIONS: usize = 64;
const MAX_HEAD: u64 = 16 * 1024;

pub struct Request {
    pub method: String,
    pub path: String,
    query: Vec<(String, String)>,
    pub host: String,
    pub origin: String,
    /// What the browser says of the page that asks: `Sec-Fetch-Site`.
    pub site: String,
    pub length: Option<u64>,
    pub body: BufReader<TcpStream>,
}

impl Request {
    /// A query parameter, or `None` when missing or empty.
    pub fn param(&self, name: &str) -> Option<&str> {
        self.query.iter().find(|(k, v)| k == name && !v.is_empty()).map(|(_, v)| v.as_str())
    }

    /// Whether a browser sends it for a page of another site or port. Such a page cannot read the answer, but could keep asking for exports.
    pub fn is_foreign(&self) -> bool {
        !matches!(self.site.as_str(), "" | "none" | "same-origin")
    }

    /// Whether the request was addressed to this Mac by name. Blocks DNS rebinding.
    pub fn is_local(&self) -> bool {
        matches!(self.host.split(':').next(), Some("127.0.0.1" | "localhost"))
    }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = b.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        match (b[i], hex) {
            (b'%', Some(v)) => {
                out.push(v);
                i += 2;
            }
            (b'+', _) => out.push(b' '),
            (c, _) => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn read_request(stream: TcpStream) -> io::Result<Request> {
    let bad = || io::Error::new(io::ErrorKind::InvalidData, "bad request");
    let mut reader = BufReader::with_capacity(8 * 1024, stream);
    let mut line = |left: &mut u64| -> io::Result<String> {
        let mut s = Vec::new();
        *left -= reader.by_ref().take(*left).read_until(b'\n', &mut s)? as u64;
        if s.last() != Some(&b'\n') {
            return Err(bad());
        }
        Ok(String::from_utf8_lossy(&s).trim_end().to_string())
    };
    let mut left = MAX_HEAD;
    let first = line(&mut left)?;
    let mut parts = first.split(' ');
    let (method, target) = (parts.next().ok_or_else(bad)?.to_string(), parts.next().ok_or_else(bad)?);
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let query = query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| p.split_once('=').unwrap_or((p, "")))
        .map(|(k, v)| (percent_decode(k), percent_decode(v)))
        .collect();
    let (path, mut host, mut origin, mut site, mut length) = (path.to_string(), String::new(), String::new(), String::new(), None);
    loop {
        let h = line(&mut left)?;
        if h.is_empty() {
            break;
        }
        let Some((k, v)) = h.split_once(':') else { continue };
        let v = v.trim();
        match k.to_ascii_lowercase().as_str() {
            "host" => host = v.to_string(),
            "origin" => origin = v.to_string(),
            "sec-fetch-site" => site = v.to_ascii_lowercase(),
            "content-length" => length = v.parse().ok(),
            _ => {}
        }
    }
    Ok(Request { method, path, query, host, origin, site, length, body: reader })
}

pub struct Response<'a>(pub &'a mut TcpStream);

impl Response<'_> {
    pub fn head(&mut self, status: &str, kind: &str, length: Option<u64>, extra: &str) -> io::Result<()> {
        let length = length.map_or(String::new(), |n| format!("content-length: {n}\r\n"));
        write!(
            self.0,
            "HTTP/1.1 {status}\r\ncontent-type: {kind}\r\n{length}cache-control: no-store\r\nx-content-type-options: nosniff\r\nx-frame-options: DENY\r\ncross-origin-resource-policy: same-origin\r\nconnection: close\r\n{extra}\r\n"
        )
    }

    pub fn send(&mut self, status: &str, kind: &str, body: &[u8]) -> io::Result<()> {
        self.head(status, kind, Some(body.len() as u64), "")?;
        self.0.write_all(body)
    }

    pub fn json(&mut self, body: &str) -> io::Result<()> {
        self.send("200 OK", "application/json; charset=utf-8", body.as_bytes())
    }

    pub fn error(&mut self, status: &str, message: &str) -> io::Result<()> {
        self.send(status, "application/json; charset=utf-8", serde_json::json!({"error": message}).to_string().as_bytes())
    }

    pub fn redirect(&mut self, to: &str) -> io::Result<()> {
        self.head("307 Temporary Redirect", "text/plain", Some(0), &format!("location: {to}\r\n"))
    }

    /// Whether the page on the other side has gone away.
    pub fn closed(&self) -> bool {
        let mut b = [0u8; 1];
        let _ = self.0.set_nonblocking(true);
        let gone = match self.0.peek(&mut b) {
            Ok(n) => n == 0,
            Err(e) => e.kind() != io::ErrorKind::WouldBlock,
        };
        let _ = self.0.set_nonblocking(false);
        gone
    }
}

type Handler = dyn Fn(Request, &mut Response) -> io::Result<()> + Send + Sync;

/// Answers connections until the process ends.
pub fn serve(listener: &TcpListener, handler: Arc<Handler>) {
    static OPEN: AtomicUsize = AtomicUsize::new(0);
    struct Slot;
    impl Drop for Slot {
        fn drop(&mut self) {
            OPEN.fetch_sub(1, Ordering::Relaxed);
        }
    }
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else {
            std::thread::sleep(Duration::from_millis(100));
            continue;
        };
        let slot = Slot;
        if OPEN.fetch_add(1, Ordering::Relaxed) >= MAX_CONNECTIONS {
            continue; // dropping the stream closes it
        }
        let handler = handler.clone();
        let work = move || {
            let _slot = slot;
            let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
            let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));
            let request = stream.try_clone().and_then(read_request);
            let mut response = Response(&mut stream);
            // Errors here mean the page went away: nobody is left to tell.
            let _ = match request {
                Ok(r) => handler(r, &mut response),
                Err(_) => response.error("400 Bad Request", "bad request"),
            };
        };
        let _ = std::thread::Builder::new().stack_size(512 * 1024).spawn(work);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(head: &str) -> Request {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut page = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        page.write_all(format!("GET /api/health HTTP/1.1\r\n{head}\r\n").as_bytes()).unwrap();
        read_request(listener.accept().unwrap().0).unwrap()
    }

    #[test]
    fn tells_the_requests_of_other_pages() {
        assert!(!asked("Host: localhost:4711\r\n").is_foreign(), "the menu bar app and curl say nothing");
        for (site, foreign) in [("none", false), ("same-origin", false), ("same-site", true), ("cross-site", true)] {
            assert_eq!(asked(&format!("Host: localhost\r\nSec-Fetch-Site: {site}\r\n")).is_foreign(), foreign, "{site}");
        }
        assert!(asked("Host: 127.0.0.1:4711\r\n").is_local() && !asked("Host: example.com\r\n").is_local());
    }

    #[test]
    fn decodes_query_values() {
        assert_eq!(percent_decode("a+b%20%C3%B1%"), "a b ñ%");
        assert_eq!(percent_decode("%zz"), "%zz");
    }
}
