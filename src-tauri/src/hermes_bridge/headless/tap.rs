//! What a code run's completion proxy does besides answering (lot C8.8,
//! ADR-0143): record each completion for a bundle, or, in a bundle's
//! replay, answer from the recorded ones and never forward anything.

use std::io;
use std::sync::Arc;

/// The proxy's tap.
#[derive(Clone)]
pub(crate) enum Tap {
    Record(Arc<crate::code::bundle::record::Recorder>),
    Play(Arc<crate::code::bundle::replay::Player>),
}

/// Forwards one completion as the proxy does, through a loopback pair whose
/// far end relays every byte to the runtime and keeps a copy for
/// `recorder` (the answer's head and body, as the runtime received them).
pub(super) async fn forward_recorded(
    stream: &mut tokio::net::TcpStream,
    request: &super::super::HttpRequest,
    app: Option<&tauri::AppHandle>,
    run: Option<&super::super::provider_proxy::RunScope>,
    recorder: &crate::code::bundle::record::Recorder,
) -> io::Result<()> {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let ticket = recorder.begin(&request.body);
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
    let address = listener.local_addr()?;
    let (near, far) = tokio::join!(tokio::net::TcpStream::connect(address), listener.accept());
    drop(listener);
    let mut near = near?;
    let (mut far, _) = far?;
    let forward = async move {
        let done =
            super::super::provider_proxy::forward_chat_completions(&mut far, request, app, run)
                .await;
        let _ = far.shutdown().await;
        done
    };
    let relay = async {
        let mut kept = Vec::new();
        let mut buffer = vec![0u8; 16 * 1024];
        loop {
            let read = near.read(&mut buffer).await?;
            if read == 0 {
                break;
            }
            stream.write_all(&buffer[..read]).await?;
            if kept.len() < crate::code::bundle::record::MAX_ANSWER {
                kept.extend_from_slice(&buffer[..read]);
            }
        }
        Ok::<_, io::Error>(kept)
    };
    let (forwarded, kept) = tokio::join!(forward, relay);
    let kept = kept?;
    recorder.finish(ticket, &kept);
    let _ = stream.shutdown().await;
    forwarded
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use std::path::Path;

    /// One POST of `body` to a proxy with `token`: the status.
    fn post(port: u16, token: &str, body: &str) -> u16 {
        use std::io::{Read as _, Write as _};
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(20)))
            .unwrap();
        write!(
            stream,
            "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut answer = String::new();
        let _ = stream.read_to_string(&mut answer);
        answer
            .split_whitespace()
            .nth(1)
            .and_then(|code| code.parse().ok())
            .unwrap_or(0)
    }

    /// A bundle's replay (lot C8.8): a request the bundle has no answer for
    /// is refused by the proxy itself and stops the replay; nothing is
    /// forwarded to a model (no backend runs here: a forward would be a
    /// 502).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_replay_s_proxy_never_forwards_a_request_it_has_no_answer_for() {
        let player = Arc::new(crate::code::bundle::replay::Player::new(
            &[],
            Path::new("/r"),
        ));
        player.begin_turn(1);
        let proxy = super::super::start_tapped_completion_proxy(
            None,
            "m".into(),
            None,
            None,
            Some(Tap::Play(player.clone())),
        )
        .await
        .unwrap();
        let (port, token) = (proxy.port, proxy.token.clone());
        let body = r#"{"model":"m","stream":true,"messages":[{"role":"user","content":"hi"}],"tools":[{"type":"function","function":{"name":"terminal","parameters":{}}}]}"#;
        let status = tokio::task::spawn_blocking(move || post(port, &token, body))
            .await
            .unwrap();
        assert_eq!(status, 400);
        assert!(player.is_halted());
    }
}
