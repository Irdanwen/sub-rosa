//! The client side of one ACP connection: a reader thread that turns the
//! engine's stdout into messages, a writer thread that sends the client's
//! lines, and request ids. The engine's process is someone else's
//! (`headless::engine`); this only talks to it.

use std::io::{BufRead, BufReader, Read, Write};

use serde_json::Value;
use tokio::sync::mpsc;

use super::wire::{self, Incoming, WireError, MAX_LINE};

/// What the reader hands on: a message, or why the stream must end.
pub type Received = Result<Incoming, WireError>;

/// One connection to an engine.
pub struct Connection {
    incoming: mpsc::Receiver<Received>,
    outgoing: std::sync::mpsc::Sender<Vec<u8>>,
    next_id: u64,
}

impl Connection {
    /// Starts reading `stdout` and writing `stdin` on threads of their own.
    pub fn start(stdin: impl Write + Send + 'static, stdout: impl Read + Send + 'static) -> Self {
        let (in_tx, in_rx) = mpsc::channel::<Received>(256);
        std::thread::Builder::new()
            .name("subrosa-acp-reader".into())
            .spawn(move || read_lines(stdout, &in_tx))
            .ok();
        let (out_tx, out_rx) = std::sync::mpsc::channel::<Vec<u8>>();
        std::thread::Builder::new()
            .name("subrosa-acp-writer".into())
            .spawn(move || {
                let mut stdin = stdin;
                while let Ok(bytes) = out_rx.recv() {
                    if stdin.write_all(&bytes).is_err() || stdin.flush().is_err() {
                        break;
                    }
                }
            })
            .ok();
        Self {
            incoming: in_rx,
            outgoing: out_tx,
            next_id: 1,
        }
    }

    /// Sends a request and returns its id.
    pub fn request(&mut self, method: &str, params: &Value) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        let _ = self.outgoing.send(wire::request(id, method, params));
        id
    }

    pub fn notify(&self, method: &str, params: &Value) {
        let _ = self.outgoing.send(wire::notification(method, params));
    }

    pub fn respond(&self, id: &Value, result: &Value) {
        let _ = self.outgoing.send(wire::respond(id, result));
    }

    pub fn refuse(&self, id: &Value, code: i64, message: &str) {
        let _ = self.outgoing.send(wire::respond_error(id, code, message));
    }

    /// The next message; `None` once the engine's output closed.
    pub async fn next(&mut self) -> Option<Received> {
        self.incoming.recv().await
    }
}

/// Reads lines of at most [`MAX_LINE`] bytes; a longer one, or one that is
/// not JSON-RPC, ends the stream (the engine's output is not to be
/// guessed at). Blank lines are skipped.
fn read_lines(stdout: impl Read, sink: &mpsc::Sender<Received>) {
    let mut reader = BufReader::new(stdout);
    loop {
        let mut line = Vec::new();
        let read = reader
            .by_ref()
            .take(MAX_LINE as u64 + 1)
            .read_until(b'\n', &mut line);
        match read {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        if line.last() == Some(&b'\n') {
            line.pop();
        } else if line.len() > MAX_LINE {
            let _ = sink.blocking_send(Err(WireError::TooLong));
            return;
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let parsed = wire::parse_line(&line);
        let stop = parsed.is_err();
        if sink.blocking_send(parsed).is_err() || stop {
            return;
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn lines_in_messages_out_and_a_bad_line_ends_the_stream() {
        let input = b"{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{}}\n\n{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}\nnot json\n{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{}}\n".to_vec();
        let mut connection = Connection::start(std::io::sink(), std::io::Cursor::new(input));
        assert!(matches!(
            connection.next().await,
            Some(Ok(Incoming::Notification { .. }))
        ));
        assert!(matches!(
            connection.next().await,
            Some(Ok(Incoming::Response { id: 1, .. }))
        ));
        assert_eq!(connection.next().await, Some(Err(WireError::NotJson)));
        assert_eq!(connection.next().await, None);
        assert_eq!(connection.request("x", &json!({})), 1);
        assert_eq!(connection.request("y", &json!({})), 2);
    }

    #[tokio::test]
    async fn a_line_past_the_bound_ends_the_stream() {
        let mut input = vec![b'a'; MAX_LINE + 10];
        input.push(b'\n');
        let mut connection = Connection::start(std::io::sink(), std::io::Cursor::new(input));
        assert_eq!(connection.next().await, Some(Err(WireError::TooLong)));
        assert_eq!(connection.next().await, None);
    }
}
