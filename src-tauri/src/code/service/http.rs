//! The little HTTP the code service speaks: one request per connection,
//! JSON in and out, bounded sizes and a deadline. Hand-written like the
//! provider proxy's: four routes do not justify a server crate.

use std::time::Duration;

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;

const MAX_HEAD_BYTES: usize = 16 * 1024;
// The edit veto sends a file before and after its edit (`/structure/parse`).
// Read only once the request's token was checked (`read_body`).
pub(super) const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;
/// The body a request without a token may send (a ticket).
pub(super) const MAX_UNAUTHENTICATED_BODY: usize = 4 * 1024;
/// A connection that has not said who it is within this is dropped.
const HEAD_DEADLINE: Duration = Duration::from_secs(2);
const BODY_DEADLINE: Duration = Duration::from_secs(10);

pub(super) struct Request {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

#[derive(Debug)]
pub(super) enum ReadError {
    Malformed(&'static str),
    TooLarge,
    Io,
}

/// Reads a request's line and headers, and only them: the caller decides
/// from the headers whether the body is worth reading ([`read_body`]).
pub(super) async fn read_head(stream: &mut TcpStream) -> Result<Request, ReadError> {
    tokio::time::timeout(HEAD_DEADLINE, head_inner(stream))
        .await
        .unwrap_or(Err(ReadError::Io))
}

/// Reads the body the head announced, at most `limit` bytes.
pub(super) async fn read_body(
    stream: &mut TcpStream,
    request: &mut Request,
    limit: usize,
) -> Result<(), ReadError> {
    tokio::time::timeout(BODY_DEADLINE, body_inner(stream, request, limit))
        .await
        .unwrap_or(Err(ReadError::Io))
}

async fn head_inner(stream: &mut TcpStream) -> Result<Request, ReadError> {
    let mut buffer = Vec::with_capacity(2048);
    let head_end = loop {
        let mut chunk = [0u8; 4096];
        let read = stream.read(&mut chunk).await.map_err(|_| ReadError::Io)?;
        if read == 0 {
            return Err(ReadError::Malformed("the request ended early"));
        }
        buffer.extend_from_slice(&chunk[..read]);
        if let Some(index) = buffer.windows(4).position(|w| w == b"\r\n\r\n") {
            break index;
        }
        if buffer.len() > MAX_HEAD_BYTES {
            return Err(ReadError::TooLarge);
        }
    };
    let head = std::str::from_utf8(&buffer[..head_end])
        .map_err(|_| ReadError::Malformed("the request head is not text"))?;
    let mut lines = head.split("\r\n");
    let mut first = lines
        .next()
        .ok_or(ReadError::Malformed("no request line"))?
        .split(' ');
    let method = first
        .next()
        .ok_or(ReadError::Malformed("no method"))?
        .to_string();
    let path = first
        .next()
        .ok_or(ReadError::Malformed("no path"))?
        .to_string();
    let mut headers = Vec::new();
    for line in lines {
        let (name, value) = line
            .split_once(':')
            .ok_or(ReadError::Malformed("a header has no colon"))?;
        headers.push((name.trim().to_string(), value.trim().to_string()));
    }
    // What came after the head in the same reads: the body's first bytes.
    let body = buffer[head_end + 4..].to_vec();
    Ok(Request {
        method,
        path,
        headers,
        body,
    })
}

async fn body_inner(
    stream: &mut TcpStream,
    request: &mut Request,
    limit: usize,
) -> Result<(), ReadError> {
    let length = request
        .header("content-length")
        .map(str::parse::<usize>)
        .transpose()
        .map_err(|_| ReadError::Malformed("the content length is not a number"))?
        .unwrap_or(0);
    if length > limit.min(MAX_BODY_BYTES) {
        return Err(ReadError::TooLarge);
    }
    while request.body.len() < length {
        let mut chunk = vec![0u8; (length - request.body.len()).min(16 * 1024)];
        let read = stream.read(&mut chunk).await.map_err(|_| ReadError::Io)?;
        if read == 0 {
            return Err(ReadError::Malformed("the body ended early"));
        }
        request.body.extend_from_slice(&chunk[..read]);
    }
    request.body.truncate(length);
    Ok(())
}

pub(super) async fn write_json(
    stream: &mut TcpStream,
    status: u16,
    value: &serde_json::Value,
) -> std::io::Result<()> {
    let body = value.to_string();
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        413 => "Payload Too Large",
        503 => "Service Unavailable",
        _ => "Internal Server Error",
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\ncontent-type: application/json\r\ncontent-length: {}\r\ncache-control: no-store\r\nconnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(body.as_bytes()).await?;
    stream.flush().await
}
