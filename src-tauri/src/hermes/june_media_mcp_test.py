"""The june_media MCP's own tests (ADR-0173), run by a real Python from
`cargo test` (`carpe_diem::chat_media::tests::the_media_mcp_suite_passes`)
and by hand: `python3 -I src-tauri/src/hermes/june_media_mcp_test.py`.

The app's loopback proxy is replaced by a recorder: every call the script
would send is kept, and the answers are the ones the app and the operator
give. Nothing here reaches a network.
"""

from __future__ import annotations

import base64
import importlib.util
import json
import os
import struct
import sys
import tempfile
import unittest
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))
SPEC = importlib.util.spec_from_file_location("june_media_mcp", os.path.join(HERE, "june_media_mcp.py"))
mcp = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(mcp)


def png(width: int, height: int) -> bytes:
    """A real, tiny PNG of the given size."""
    raw = b"".join(b"\x00" + b"\x00\x00\x00" * width for _ in range(height))
    def chunk(kind: bytes, body: bytes) -> bytes:
        return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", zlib.crc32(kind + body))
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(raw))
        + chunk(b"IEND", b"")
    )


def jpeg_header(width: int, height: int) -> bytes:
    """The start of a JPEG: SOI, an APP0 segment, then a baseline SOF0."""
    app0 = b"\xff\xe0" + struct.pack(">H", 16) + b"JFIF\x00\x01\x01\x00\x00\x01\x00\x01\x00\x00"
    sof0 = b"\xff\xc0" + struct.pack(">HBHHB", 17, 8, height, width, 3) + b"\x00" * 9
    return b"\xff\xd8" + app0 + sof0 + b"\xff\xd9"


CATALOG = {
    "backend": "carpe-diem",
    "priceMultiplier": 0.55,
    "models": [
        {"id": "venice-sd35", "mediaType": "image", "traits": ["default"], "costCredits": 1.1},
        {"id": "qwen-image-2-1-turbo-edit", "mediaType": "imageEdit", "costCredits": 1.1},
        {"id": "gpt-image-2-edit", "mediaType": "imageEdit", "costCredits": 18.7},
        {"id": "upscaler", "mediaType": "upscale"},
        {"id": "tts-kokoro", "mediaType": "tts"},
        {"id": "elevenlabs-tts-v4", "mediaType": "music", "constraints": {"voices": ["Rachel"]}},
        {"id": "minimax-music-v26", "mediaType": "music"},
        {"id": "nvidia/parakeet-tdt-0.6b-v3", "mediaType": "asr"},
    ],
}


class Proxy:
    """Records what the script asks the app, answers like the app."""

    def __init__(self) -> None:
        self.calls: list[tuple[str, object]] = []
        self.answers: dict[str, object] = {}
        self.quote = {"kind": "edit", "model": "qwen-image-2-1-turbo-edit", "credits": 1.1, "basis": "per edit", "spent": 0}

    def __call__(self, base_url, token, path, payload, timeout):
        self.calls.append((path, payload))
        if path == "/media/catalog":
            return json.loads(json.dumps(CATALOG))
        if path == "/media/quote":
            return dict(self.quote)
        if path in self.answers:
            answer = self.answers[path]
            return answer(payload) if callable(answer) else json.loads(json.dumps(answer))
        if path == "/media/paid":
            # The app's gate: its own price against the ceiling named.
            ceiling = payload.get("max_credits")
            price = self.quote.get("credits")
            if not isinstance(ceiling, (int, float)) or (price is not None and ceiling < price):
                return {"status": "needs_agreement", "credits": price, "spent": 0}
            path = "/media/request"
            if path in self.answers:
                answer = self.answers[path]
                return answer(payload) if callable(answer) else json.loads(json.dumps(answer))
        if path == "/media/request":
            return {"status": 200, "ok": True, "bodyBase64": base64.b64encode(b"out").decode(), "contentType": "image/png"}
        if path == "/media/save":
            return {"path": "/gallery/out.png", "fileName": "out.png", "bytes": 3}
        raise AssertionError(f"unexpected call {path}")

    def paths(self) -> list[str]:
        return [path for path, _ in self.calls]

    def requests(self) -> list[dict]:
        """Every operator request: free ones through the proxy, paid ones
        through the app's gate."""
        return [payload for path, payload in self.calls if path in ("/media/request", "/media/paid")]

    def paid(self) -> list[dict]:
        return [payload for path, payload in self.calls if path == "/media/paid"]


class MediaToolsTest(unittest.TestCase):
    def setUp(self) -> None:
        self.proxy = Proxy()
        self.original = mcp.call_proxy
        mcp.call_proxy = self.proxy
        mcp._catalog_cache.update({"at": 0.0, "backend": "", "models": []})
        self.dir = tempfile.TemporaryDirectory()

    def tearDown(self) -> None:
        mcp.call_proxy = self.original
        self.dir.cleanup()

    def file(self, name: str, data: bytes) -> str:
        path = os.path.join(self.dir.name, name)
        with open(path, "wb") as handle:
            handle.write(data)
        return path

    def call(self, name: str, arguments: dict) -> dict:
        answer = mcp.call_tool("coords.json", 1, {"name": name, "arguments": arguments})
        result = answer["result"]
        if result.get("isError"):
            return {"error": json.loads(result["content"][0]["text"])["error"]}
        return result["structuredContent"]

    def resolve(self):
        mcp.resolve_coordinates = lambda target: ("http://127.0.0.1:1/v1", "tok")

    # -- the list ------------------------------------------------------------

    def test_every_tool_is_listed_and_every_paid_one_states_the_rule(self) -> None:
        names = {tool["name"] for tool in mcp.TOOLS}
        for name in ("edit_image", "upscale_image", "make_speech", "transcribe_audio", "check_media", "quote_media", "media_balance", "estimate_image_refine"):
            self.assertIn(name, names)
        for tool in mcp.TOOLS:
            if tool["name"] in ("edit_image", "upscale_image", "make_speech", "transcribe_audio"):
                self.assertIn("waits for the user's agreement", tool["description"])
                self.assertIn("max_credits", tool["inputSchema"]["properties"])
            if tool["name"] in ("generate_image", "generate_video", "generate_music"):
                self.assertIn("quote_media", tool["description"])
        balance = next(t for t in mcp.TOOLS if t["name"] == "media_balance")
        self.assertIn("Never suggest switching the payment rail", balance["description"])

    # -- edit_image ------------------------------------------------------------

    def test_an_edit_without_agreement_spends_nothing_and_names_the_price(self) -> None:
        self.resolve()
        source = self.file("photo.png", png(512, 512))
        result = self.call("edit_image", {"prompt": "make it night", "images": [source]})
        self.assertEqual(result["status"], "needs_agreement")
        self.assertEqual(result["credits"], 1.1)
        self.assertEqual(self.proxy.requests(), [])
        result = self.call("edit_image", {"prompt": "make it night", "images": [source], "max_credits": 1.0})
        self.assertEqual(result["status"], "needs_agreement")
        self.assertEqual(self.proxy.requests(), [])

    def test_one_source_is_a_plain_edit_and_lands_in_the_gallery(self) -> None:
        self.resolve()
        source = self.file("photo.png", png(512, 300))
        result = self.call("edit_image", {"prompt": "make it night", "images": [source], "max_credits": 1.1})
        self.assertEqual(result["status"], "completed", result)
        self.assertEqual(result["file_path"], "/gallery/out.png")
        request = self.proxy.requests()[0]
        self.assertEqual(request["path"], "/image/edit")
        self.assertEqual(self.proxy.paid()[0]["max_credits"], 1.1)
        self.assertTrue(request["body"]["image"].startswith("data:image/png;base64,"))
        self.assertEqual(request["body"]["model"], "qwen-image-2-1-turbo-edit")
        quote = next(p for path, p in self.proxy.calls if path == "/media/quote")
        self.assertEqual(quote["images"], 1)
        self.assertTrue(quote["price_default"])

    def test_two_or_three_sources_queue_a_multi_image_edit(self) -> None:
        self.resolve()
        mcp.IMAGE_QUEUE_POLL_SECONDS = 0
        sources = [self.file("a.png", png(300, 300)), self.file("b.jpg", jpeg_header(800, 600))]
        answers = iter([
            {"status": 200, "ok": True, "json": {"queue_id": "q1"}},
            {"status": 200, "ok": True, "json": {"status": "PROCESSING"}},
            {"status": 200, "ok": True, "bodyBase64": "aW1n", "contentType": "image/webp"},
        ])
        self.proxy.answers["/media/request"] = lambda payload: next(answers)
        result = self.call("edit_image", {"prompt": "both in one room", "images": sources, "max_credits": 2})
        self.assertEqual(result["status"], "completed", result)
        self.assertEqual(result["operation"], "multi-edit")
        paths = [r["path"] for r in self.proxy.requests()]
        self.assertEqual(paths, ["/image/multi-edit/queue", "/image/multi-edit/retrieve", "/image/multi-edit/retrieve"])
        body = self.proxy.requests()[0]["body"]
        self.assertEqual(len(body["images"]), 2)
        self.assertTrue(body["images"][1].startswith("data:image/jpeg;base64,"))
        self.assertEqual(self.proxy.requests()[1]["body"]["queue_id"], "q1")
        save = next(p for path, p in self.proxy.calls if path == "/media/save")
        self.assertEqual(save["extension"], "webp")

    def test_a_refused_edit_is_reported_and_never_resent(self) -> None:
        self.resolve()
        source = self.file("photo.png", png(512, 512))
        self.proxy.answers["/media/request"] = {"status": 400, "ok": False, "json": {"error": "Content policy"}}
        result = self.call("edit_image", {"prompt": "x", "images": [source], "max_credits": 5})
        self.assertIn("Content policy", result["error"])
        self.assertIn("Nothing was retried", result["error"])
        self.assertEqual(len(self.proxy.requests()), 1)

    def test_sources_are_files_or_gallery_names_never_links_or_tiny_or_many(self) -> None:
        self.resolve()
        for bad in ("https://example.com/a.png", "data:image/png;base64,AAAA", "file:///etc/passwd", "relative/a.png"):
            result = self.call("edit_image", {"prompt": "x", "images": [bad], "max_credits": 5})
            self.assertIn("error", result, bad)
        tiny = self.file("tiny.png", png(100, 400))
        result = self.call("edit_image", {"prompt": "x", "images": [tiny], "max_credits": 5})
        self.assertIn("at least 256 px", result["error"])
        text = self.file("note.txt", b"hello")
        self.assertIn("PNG, JPEG or WebP", self.call("edit_image", {"prompt": "x", "images": [text], "max_credits": 5})["error"])
        four = [self.file(f"{n}.png", png(300, 300)) for n in "abcd"]
        self.assertIn("one to three", self.call("edit_image", {"prompt": "x", "images": four, "max_credits": 5})["error"])
        self.assertEqual(self.proxy.requests(), [])

    def test_a_gallery_name_is_read_by_the_app(self) -> None:
        self.resolve()
        self.proxy.answers["/media/gallery"] = {"base64": base64.b64encode(png(400, 400)).decode(), "extension": "png"}
        result = self.call("edit_image", {"prompt": "x", "images": ["8f2c.png"], "max_credits": 2})
        self.assertEqual(result["status"], "completed", result)
        gallery = next(p for path, p in self.proxy.calls if path == "/media/gallery")
        self.assertEqual(gallery, {"file_name": "8f2c.png", "max_bytes": mcp.MAX_SOURCE_IMAGE_BYTES})

    def test_the_apps_gate_refuses_a_ceiling_the_script_let_through(self) -> None:
        # The script's own check passes on a stale quote; the app's price is
        # higher and wins: nothing reaches the operator.
        self.resolve()
        source = self.file("photo.png", png(512, 512))
        original = self.proxy.__call__
        quotes = iter([{"kind": "edit", "model": "m", "credits": 1.0}])
        def stale(base_url, token, path, payload, timeout):
            if path == "/media/quote":
                self.proxy.calls.append((path, payload))
                self.proxy.quote = {"kind": "edit", "model": "m", "credits": 9.0}
                return next(quotes)
            return original(base_url, token, path, payload, timeout)
        mcp.call_proxy = stale
        result = self.call("edit_image", {"prompt": "x", "images": [source], "max_credits": 1.0})
        self.assertEqual(result["status"], "needs_agreement")
        self.assertEqual(self.proxy.paths().count("/media/request"), 0)

    def test_a_busy_check_does_not_lose_a_paid_picture(self) -> None:
        self.resolve()
        mcp.IMAGE_QUEUE_POLL_SECONDS = 0
        attempts = mcp.IMAGE_QUEUE_MAX_ATTEMPTS
        mcp.IMAGE_QUEUE_MAX_ATTEMPTS = 3
        try:
            sources = [self.file("a.png", png(300, 300)), self.file("b.png", png(300, 300))]
            answers = iter([
                {"status": 200, "ok": True, "json": {"queue_id": "q9"}},
                {"status": 502, "ok": False, "json": {"error": "Bad gateway"}},
                {"status": 429, "ok": False, "json": {"error": "Slow down"}},
                {"status": 200, "ok": True, "json": {"status": "PROCESSING"}},
            ])
            self.proxy.answers["/media/request"] = lambda payload: next(answers)
            result = self.call("edit_image", {"prompt": "x", "images": sources, "max_credits": 2})
            self.assertEqual(result["status"], "queued", result)
            self.assertEqual(result["queue_id"], "q9")
            self.assertEqual(result["operation"], "multi-edit")
            self.assertIn("do not start it again", result["note"])
        finally:
            mcp.IMAGE_QUEUE_MAX_ATTEMPTS = attempts

    def test_a_network_share_is_never_read(self) -> None:
        self.resolve()
        for share in ("\\\\server\\share\\a.png", "//server/share/a.png"):
            result = self.call("edit_image", {"prompt": "x", "images": [share], "max_credits": 5})
            self.assertIn("network shares", result["error"], share)
        self.assertEqual(self.proxy.calls, [])

    # -- upscale_image ---------------------------------------------------------

    def test_an_enlargement_sends_raw_base64_and_its_scale_after_agreement(self) -> None:
        self.resolve()
        self.proxy.quote = {"kind": "upscale", "model": "upscaler", "credits": 4.4, "basis": "per enlargement"}
        source = self.file("p.webp", b"RIFF\x00\x00\x00\x00WEBPVP8X" + b"\x00" * 8 + (599).to_bytes(3, "little") + (399).to_bytes(3, "little"))
        self.assertEqual(self.call("upscale_image", {"image": source, "scale": 4, "max_credits": 1})["status"], "needs_agreement")
        result = self.call("upscale_image", {"image": source, "scale": 4, "max_credits": 4.4})
        self.assertEqual(result["status"], "completed", result)
        request = self.proxy.requests()[0]
        self.assertEqual(request["path"], "/image/upscale")
        self.assertEqual(request["body"]["scale"], 4)
        self.assertFalse(request["body"]["image"].startswith("data:"))
        self.assertIn("scale must be", self.call("upscale_image", {"image": source, "scale": 8, "max_credits": 9})["error"])

    # -- make_speech -----------------------------------------------------------

    def test_a_voice_goes_through_the_app_which_holds_the_cloned_handle(self) -> None:
        self.resolve()
        self.proxy.quote = {"kind": "speech", "model": "tts-kokoro", "credits": 0.02}
        self.proxy.answers["/media/speech"] = {"status": "completed", "base64": "bXAz", "extension": "mp3", "credits": 0.02}
        result = self.call("make_speech", {"text": "Bonjour", "voice": "cloned:abc", "max_credits": 0.02})
        self.assertEqual(result["status"], "completed", result)
        self.assertEqual(result["kind"], "speech")
        speech = next(p for path, p in self.proxy.calls if path == "/media/speech")
        self.assertEqual(speech["voice"], "cloned:abc")
        self.assertEqual(speech["max_credits"], 0.02)
        save = next(p for path, p in self.proxy.calls if path == "/media/save")
        self.assertEqual(save["generation"]["kind"], "speech")
        self.assertEqual(self.proxy.requests(), [])

    def test_a_voice_of_the_music_queue_is_queued_and_checked_as_speech(self) -> None:
        self.resolve()
        self.proxy.quote = {"kind": "speech", "model": "elevenlabs-tts-v4", "credits": 0.1}
        self.proxy.answers["/media/request"] = {"status": 200, "ok": True, "json": {"queue_id": "s1"}}
        result = self.call("make_speech", {"text": "Bonjour", "model": "elevenlabs-tts-v4", "voice": "Rachel", "max_credits": 0.1})
        self.assertEqual(result["status"], "queued")
        self.assertEqual(result["kind"], "speech")
        self.assertEqual(self.proxy.paid()[0]["path"], "/audio/music/queue")
        self.assertIn("cloned", self.call("make_speech", {"text": "x", "model": "elevenlabs-tts-v4", "voice": "cloned:a", "max_credits": 1})["error"])

    def test_speech_without_agreement_spends_nothing(self) -> None:
        self.resolve()
        self.proxy.quote = {"kind": "speech", "model": "tts-kokoro", "credits": 0.02}
        result = self.call("make_speech", {"text": "Bonjour"})
        self.assertEqual(result["status"], "needs_agreement")
        self.assertNotIn("/media/speech", self.proxy.paths())

    # -- transcribe_audio ------------------------------------------------------

    def test_a_transcription_is_priced_first_then_run_on_agreement(self) -> None:
        self.resolve()
        clip = self.file("memo.m4a", b"\x00\x00\x00\x18ftypM4A ")
        def answer(payload):
            if payload.get("estimate_only"):
                return {"model": "nvidia/parakeet-tdt-0.6b-v3", "seconds": 42, "credits": 0.24, "spent": 0}
            return {"status": "completed", "text": "Bonjour", "credits": 0.24}
        self.proxy.answers["/media/transcribe"] = answer
        first = self.call("transcribe_audio", {"file": clip})
        self.assertEqual(first["status"], "needs_agreement")
        self.assertEqual(first["credits"], 0.24)
        second = self.call("transcribe_audio", {"file": clip, "max_credits": 0.24, "language": "fr"})
        self.assertEqual(second["text"], "Bonjour")
        sent = [p for path, p in self.proxy.calls if path == "/media/transcribe"]
        self.assertTrue(sent[0]["estimate_only"])
        self.assertEqual(sent[1]["max_credits"], 0.24)
        self.assertEqual(sent[1]["extension"], "m4a")
        self.assertIn("MP3, M4A", self.call("transcribe_audio", {"file": self.file("x.txt", b"x")})["error"])

    # -- check_media, quote_media, media_balance --------------------------------

    def test_check_media_finishes_an_image_left_in_its_queue(self) -> None:
        self.resolve()
        self.proxy.answers["/media/request"] = {"status": 200, "ok": True, "json": {"status": "PROCESSING"}}
        pending = self.call("check_media", {"kind": "image", "operation": "edit", "queue_id": "q", "model": "m"})
        self.assertEqual(pending["status"], "pending")
        self.assertEqual(self.proxy.requests()[0]["path"], "/image/edit/retrieve")
        self.proxy.answers["/media/request"] = {"status": 200, "ok": True, "bodyBase64": "aW1n", "contentType": "image/png"}
        done = self.call("check_media", {"kind": "image", "operation": "edit", "queue_id": "q", "model": "m"})
        self.assertEqual(done["status"], "completed")
        self.assertIn("operation must be", self.call("check_media", {"kind": "image", "operation": "x", "queue_id": "q", "model": "m"})["error"])

    def test_check_media_reads_a_queued_voice_like_music(self) -> None:
        self.resolve()
        self.proxy.answers["/media/request"] = {"status": 200, "ok": True, "json": {"status": "COMPLETED", "audio_url": "https://x/a.mp3"}}
        done = self.call("check_media", {"kind": "speech", "queue_id": "s1", "model": "elevenlabs-tts-v4"})
        self.assertEqual(done["kind"], "speech")
        self.assertEqual(self.proxy.requests()[0]["path"], "/audio/music/retrieve")

    def test_quote_media_reaches_the_app_and_refine_keeps_its_alias(self) -> None:
        self.resolve()
        self.proxy.answers["/media/refine"] = {"estimateOnly": True, "credits": 2.2}
        refine = self.call("quote_media", {"kind": "refine", "passes": 1})
        alias = self.call("estimate_image_refine", {"passes": 1})
        self.assertEqual(refine, alias)
        self.call("quote_media", {"kind": "video", "model": "kling", "duration": "5s", "resolution": ""})
        quote = [p for path, p in self.proxy.calls if path == "/media/quote"][-1]
        self.assertEqual(quote, {"kind": "video", "model": "kling", "duration": "5s"})

    def test_media_balance_reads_and_writes_nothing(self) -> None:
        self.resolve()
        self.proxy.answers["/media/balance"] = {"available_credits": 3121.89, "rail": "credits"}
        self.assertEqual(self.call("media_balance", {})["available_credits"], 3121.89)
        self.assertEqual(self.proxy.paths(), ["/media/balance"])

    def test_list_media_models_adds_the_users_own_voices(self) -> None:
        self.resolve()
        self.proxy.answers["/media/voices"] = {"voices": [{"voice": "cloned:a", "name": "Ma voix", "model": "tts-chatterbox-hd"}]}
        listed = self.call("list_media_models", {"type": "tts"})
        self.assertEqual(listed["my_voices"][0]["voice"], "cloned:a")
        self.assertIn("asr", mcp.MEDIA_TYPES)

    def test_image_sizes_are_read_from_headers(self) -> None:
        self.assertEqual(mcp.image_size(png(640, 480)), (640, 480))
        self.assertEqual(mcp.image_size(jpeg_header(1024, 768)), (1024, 768))
        self.assertIsNone(mcp.image_size(b"not an image"))


if __name__ == "__main__":
    result = unittest.main(exit=False, verbosity=1).result
    sys.exit(0 if result.wasSuccessful() else 1)
