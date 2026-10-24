//! The little HTTP the code service speaks: one request per connection,
//! JSON in and out, bounded sizes and a deadline. Hand-written like the
//! provider proxy's: four routes do not justify a server crate.

use std::time::Duration;

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;

const MAX_HEAD_BYTES: usize = 16 * 1024;
// The edit veto sends a file before and after its edit (`/structure/parse`).
pub(super) const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;
const READ_DEADLINE: Duration = Duration::from_secs(10);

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

pub(super) async fn read_request(stream: &mut TcpStream) -> Result<Request, ReadError> {
    tokio::time::timeout(READ_DEADLINE, read_inner(stream))
        .await
        .unwrap_or(Err(ReadError::Io))
}

async fn read_inner(stream: &mut TcpStream) -> Result<Request, ReadError> {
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
    let length = headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case("content-length"))
        .map(|(_, value)| value.parse::<usize>())
        .transpose()
        .map_err(|_| ReadError::Malformed("the content length is not a number"))?
        .unwrap_or(0);
    if length > MAX_BODY_BYTES {
        return Err(ReadError::TooLarge);
    }
    let mut body = buffer[head_end + 4..].to_vec();
    while body.len() < length {
        let mut chunk = vec![0u8; (length - body.len()).min(16 * 1024)];
        let read = stream.read(&mut chunk).await.map_err(|_| ReadError::Io)?;
        if read == 0 {
            return Err(ReadError::Malformed("the body ended early"));
        }
        body.extend_from_slice(&chunk[..read]);
    }
    body.truncate(length);
    Ok(Request {
        method,
        path,
        headers,
        body,
    })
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
