//! The security review of the second pass (2026-11-14): a full waiting room
//! must not shut the engine out, and an image or a PDF is counted at its
//! worst case, not at its bytes.

use std::time::Instant;

use base64::Engine as _;
use tokio::net::TcpStream;

use super::super::*;
use super::*;

async fn call(bench: &Bench, grant: &Grant, body: &str) -> Answer {
    send(
        bench.port,
        Some(("authorization", &bearer(grant))),
        "",
        body,
    )
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_full_waiting_room_never_shuts_the_engine_out() {
    let bench = bench().await;
    let grant = bench.open("run-flood", Some(50.0)).await;
    let port = bench.port;
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flood = {
        let stop = stop.clone();
        tokio::spawn(async move {
            while !stop.load(std::sync::atomic::Ordering::SeqCst) {
                let mut silent = Vec::new();
                for _ in 0..WAITING_CONNECTIONS + 16 {
                    if let Ok(stream) = TcpStream::connect(("127.0.0.1", port)).await {
                        silent.push(stream);
                    }
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
    };
    tokio::time::sleep(Duration::from_millis(300)).await;
    for round in 0..10 {
        bench.script(ok_stream(recorded_stream()));
        let started = Instant::now();
        let answer = call(&bench, &grant, &request_body("claude-haiku-5-5", 64)).await;
        let waited = started.elapsed();
        assert_eq!(answer.status, 200, "round {round}");
        assert!(waited < Duration::from_secs(3), "round {round}: {waited:?}");
    }
    stop.store(true, std::sync::atomic::Ordering::SeqCst);
    let _ = flood.await;
}

/// A PNG header saying 4 000 by 4 000, and a few kilobytes of data.
fn big_png() -> Vec<u8> {
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.extend_from_slice(&13_u32.to_be_bytes());
    png.extend_from_slice(b"IHDR");
    png.extend_from_slice(&4000_u32.to_be_bytes());
    png.extend_from_slice(&4000_u32.to_be_bytes());
    png.extend_from_slice(&[8, 2, 0, 0, 0, 0, 0, 0, 0]);
    png.extend_from_slice(&[0_u8; 3000]);
    png
}

/// A PDF of `pages` empty pages, its page tree in the clear.
fn empty_pdf(pages: usize) -> Vec<u8> {
    let mut pdf = String::from("%PDF-1.4\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n");
    pdf.push_str(&format!(
        "2 0 obj << /Type /Pages /Count {pages} /Kids [] >> endobj\n"
    ));
    for page in 0..pages {
        pdf.push_str(&format!(
            "{} 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >> endobj\n",
            page + 3
        ));
    }
    pdf.push_str("%%EOF\n");
    pdf.into_bytes()
}

fn with_block(block: serde_json::Value) -> String {
    serde_json::json!({
        "model": "claude-haiku-5-5", "max_tokens": 64, "stream": true,
        "messages": [{"role": "user", "content": [block, {"type": "text", "text": "Describe it."}]}]
    })
    .to_string()
}

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

#[tokio::test]
async fn a_small_file_of_a_large_image_is_counted_at_its_pixels() {
    let png = big_png();
    assert!(png.len() < 4 * 1024, "a few kilobytes");
    let body = with_block(serde_json::json!({
        "type": "image", "source": {"type": "base64", "media_type": "image/png", "data": b64(&png)}
    }));
    let filtered = body::filter(body.as_bytes()).unwrap();
    assert!(
        filtered.input_bound >= 16_000_000 / 750,
        "{}",
        filtered.input_bound
    );
    // A budget its bytes fit and its pixels do not: refused, not relayed.
    let bench = bench().await;
    let budget = HAIKU.ceiling_usd(body.len() as u64, 64, false) + 0.001;
    let grant = bench.open("run-png", Some(budget)).await;
    let answer = call(&bench, &grant, &body).await;
    assert_eq!(answer.status, 402, "{}", answer.body);
    assert!(bench.fake.messages().is_empty());
}

#[tokio::test]
async fn a_pdf_is_refused_whatever_it_says_it_is() {
    let bench = bench().await;
    let grant = bench.open("run-pdf", Some(2.0)).await;
    let pdf = empty_pdf(200);
    for block in [
        // A PDF, as Anthropic documents it.
        serde_json::json!({"type": "document", "source": {"type": "base64",
            "media_type": "application/pdf", "data": b64(&pdf)}}),
        // A PDF in text clothing.
        serde_json::json!({"type": "document", "source": {"type": "base64",
            "media_type": "text/plain", "data": b64(&pdf)}}),
        serde_json::json!({"type": "document", "source": {"type": "text",
            "media_type": "text/plain", "data": String::from_utf8(pdf.clone()).unwrap()}}),
        // A text source that says it is a PDF.
        serde_json::json!({"type": "document", "source": {"type": "text",
            "media_type": "application/pdf", "data": "hello"}}),
    ] {
        let answer = call(&bench, &grant, &with_block(block.clone())).await;
        assert_eq!(answer.status, 400, "{block}");
        assert!(answer.body.contains("PDF"), "{}", answer.body);
    }
    assert!(bench.fake.messages().is_empty());
}

#[tokio::test]
async fn a_text_document_is_relayed_and_counted_at_its_bytes() {
    let text = "A plain note, in text.\n".repeat(100);
    let body = with_block(
        serde_json::json!({"type": "document", "source": {"type": "text",
        "media_type": "text/plain", "data": text}}),
    );
    let filtered = body::filter(body.as_bytes()).unwrap();
    assert_eq!(filtered.input_bound, filtered.body.len() as u64);
    let encoded = with_block(
        serde_json::json!({"type": "document", "source": {"type": "base64",
        "media_type": "text/plain", "data": b64(text.as_bytes())}}),
    );
    let filtered = body::filter(encoded.as_bytes()).unwrap();
    assert_eq!(filtered.input_bound, filtered.body.len() as u64);
    let bench = bench().await;
    let grant = bench.open("run-text", Some(2.0)).await;
    bench.script(ok_stream(recorded_stream()));
    assert_eq!(call(&bench, &grant, &body).await.status, 200);
}

#[tokio::test]
async fn a_file_whose_size_cannot_be_read_is_refused() {
    let bench = bench().await;
    let grant = bench.open("run-unreadable", Some(2.0)).await;
    for block in [
        // A document of another kind.
        serde_json::json!({"type": "document", "source": {"type": "base64",
            "media_type": "text/html", "data": b64(b"<p>x</p>")}}),
        // An image without readable dimensions.
        serde_json::json!({"type": "image", "source": {"type": "base64",
            "media_type": "image/png", "data": b64(b"not an image")}}),
        // Data that is not base64.
        serde_json::json!({"type": "image", "source": {"type": "base64",
            "media_type": "image/png", "data": "@@@"}}),
    ] {
        let answer = call(&bench, &grant, &with_block(block.clone())).await;
        assert_eq!(answer.status, 400, "{block}");
    }
    assert!(bench.fake.messages().is_empty());
}

#[test]
fn image_sizes_are_read_from_their_headers() {
    assert_eq!(body::image_size(&big_png()), Some((4000, 4000)));
    let mut gif = b"GIF89a".to_vec();
    gif.extend_from_slice(&640_u16.to_le_bytes());
    gif.extend_from_slice(&480_u16.to_le_bytes());
    assert_eq!(body::image_size(&gif), Some((640, 480)));
    // A JPEG: an APP0 segment, then a baseline frame of 1024 by 768.
    let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00];
    jpeg.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x11, 0x08]);
    jpeg.extend_from_slice(&768_u16.to_be_bytes());
    jpeg.extend_from_slice(&1024_u16.to_be_bytes());
    assert_eq!(body::image_size(&jpeg), Some((1024, 768)));
    // A WebP (VP8X): 24-bit sizes less one.
    let mut webp = b"RIFF\0\0\0\0WEBPVP8X".to_vec();
    webp.extend_from_slice(&[0_u8; 8]);
    webp.extend_from_slice(&[0xFF, 0x0F, 0x00, 0x7F, 0x07, 0x00]);
    assert_eq!(body::image_size(&webp), Some((4096, 1920)));
    assert_eq!(body::image_size(b"nothing"), None);
}
