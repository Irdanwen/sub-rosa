#!/usr/bin/env python3
"""MCP server exposing June media generation tools (image, video, music,
retouch, enlargement, voice, transcription, price and balance; ADR-0173).

The June app writes this script into the managed Hermes home and registers it
as the built-in `june_media` MCP server. The tools call the June app's local
provider proxy (loopback only), which holds the user's media API key in the
Rust process and forwards requests to the configured media backend through an
allowlisted path proxy. Generated files are saved by the app into the Studio
gallery and the tools return their absolute paths, so the agent never needs
the API key, network access, or write access outside its sandbox.

Image generation is synchronous (with an automatic fallback to the async
queue when the sync path hits the edge cap). Video and music are queued:
`generate_video` / `generate_music` return a `queue_id` immediately and
`check_media` polls once per call, downloading the file into the gallery when
the render completes.

The proxy's coordinates (base URL + token) are NOT baked in at spawn time:
argv[1] is the path to a JSON file the app rewrites on every runtime spawn,
and this server re-reads it on every tool call (same contract as the
`june_web` MCP, and the same coordinates file).

Every tool that spends states its price first: `quote_media` prices a
request without spending, and the paid tools added for ADR-0173
(`edit_image`, `upscale_image`, `make_speech`, `transcribe_audio`) refuse to
start unless `max_credits` covers that price. Their sources are the user's
own files or gallery pictures, never links.

It depends only on the Python standard library so it can run inside the
Hermes runtime venv without extra packaging.
"""

from __future__ import annotations

import base64
import json
import os
import struct
import sys
import time
import urllib.error
import urllib.request
from typing import Any


PROTOCOL_VERSION = "2025-03-26"
SERVER_INFO = {"name": "june-media", "version": "0.2.0"}
TOKEN_ENV_VAR = "JUNE_WEB_PROXY_TOKEN"

# One generous timeout for sync image generation (the backend's edge cap is
# ~60 s; the queue fallback below covers anything slower), a long one for
# downloads the app performs on our behalf, a short one for everything else.
IMAGE_SYNC_TIMEOUT_SECONDS = 150
SAVE_TIMEOUT_SECONDS = 300
REQUEST_TIMEOUT_SECONDS = 60

# Async image queue fallback: poll every 3 s for up to ~3 minutes, inside the
# single generate_image call.
IMAGE_QUEUE_POLL_SECONDS = 3
IMAGE_QUEUE_MAX_ATTEMPTS = 60

# A refine pass is a vision critique plus, when something is wrong, one edit
# the app queues and waits for (12 to 45 s measured, up to six minutes before
# it answers "pending"). At most two passes.
REFINE_TIMEOUT_SECONDS = 420
MAX_REFINE_PASSES = 2
# The whole tool call must answer inside the MCP entry's timeout (300 s in the
# Hermes config): refining stops waiting in time, and a version still
# rendering lands in the gallery on its own.
TOOL_DEADLINE_SECONDS = 270
MIN_PASS_SECONDS = 45

# Models the backend refuses (409 MODEL_REQUIRES_ASYNC) or drops (edge-cap
# 502) on the sync path: queue from the start (mirrors the Studio's list).
# Best-effort — a model missing here still lands on the queue via the
# fallback in generate_image, at the cost of one wasted sync round-trip.
HEAVY_IMAGE_MODELS = (
    "gpt-image",
    "nano-banana-pro",
    "recraft-v4-pro",
    "qwen-image-3-pro",
)

# When the agent names no model, prefer the catalog entry carrying the
# "default" trait, then these ids (in order). The catalog's own ordering is
# alphabetical, which would "default" to special-purpose or adult models
# (bria-bg-remover, lustify-*) — never an acceptable surprise. Falls back to
# the first standard-tier entry, then the first entry.
PREFERRED_DEFAULT_MODELS = {
    "image": ("venice-sd35", "qwen-image", "flux-2-pro", "chroma"),
    "music": (
        "minimax-music-v26",
        "minimax-music-v25",
        "minimax-music-v2",
        "ace-step-15",
        "stable-audio-25",
    ),
}

# The constraint keys worth relaying to the agent (aspect ratios and durations
# drive valid generate_* arguments); the rest of the Venice constraint blob is
# noise at tool-choice time.
RELAYED_CONSTRAINT_KEYS = (
    "aspectRatios",
    "durations",
    "resolutions",
    "promptCharacterLimit",
    # Music queue limits (ADR-0076): which of generate_music's arguments a
    # model accepts. Venice refuses a key the model does not take, even when
    # its value is a no-op, so the agent needs these before it calls.
    "supports_lyrics",
    "lyrics_required",
    "supports_force_instrumental",
    "supports_lyrics_optimizer",
    "supports_loop",
    "duration_options",
    "min_duration",
    "max_duration",
    "default_duration",
    "prompt_character_limit",
    "lyrics_character_limit",
    "voices",
    "default_voice",
    "supports_speed",
    "min_speed",
    "max_speed",
)

# The loopback proxy caps request bodies at 3 MiB; leave headroom for the
# JSON envelope around a base64 reference image.
MAX_REFERENCE_IMAGE_BYTES = 2 * 1024 * 1024

# The sources a retouch or an enlargement takes, and the files a
# transcription reads: the user's own, by absolute path or gallery file name.
IMAGE_EXTENSIONS = {".png": "image/png", ".jpg": "image/jpeg", ".jpeg": "image/jpeg", ".webp": "image/webp"}
AUDIO_EXTENSIONS = (".mp3", ".m4a", ".wav", ".flac", ".ogg", ".aac", ".mp4", ".mov")
# The operator takes images of up to about 5 MB each, at least 256 px a side,
# and composes at most three (Studio's MULTI_EDIT_OPERATOR_CAP).
MAX_SOURCE_IMAGE_BYTES = 5 * 1024 * 1024
MIN_SOURCE_SIDE = 256
MAX_EDIT_SOURCES = 3
# Inside the loopback proxy's 48 MiB media cap once base64-encoded.
MAX_AUDIO_BYTES = 32 * 1024 * 1024
# Edits that outrun the sync edge cap: queue from the start (edit-image.ts).
HEAVY_EDIT_MODELS = ("gpt-image", "nano-banana-pro")

# Said by every tool that spends (ADR-0173). The desktop SOUL says it too.
SPEND_RULE = (
    "Every spend shows its price first and waits for the user's agreement: "
    "call quote_media, tell the user the price, and only then call this tool "
    "with max_credits set to the price they agreed to. A request the provider "
    "refused cost nothing; never resend it on your own."
)

MEDIA_TYPES = (
    "image",
    "imageEdit",
    "video",
    "imageToVideo",
    # Reference-to-video: the photo steers style/subject instead of being the
    # opening frame. Its own catalog type, so it needs listing explicitly or
    # the agent never sees those models.
    "referenceToVideo",
    "music",
    "tts",
    "upscale",
    "asr",
)

CATALOG_TTL_SECONDS = 600
_catalog_cache: dict[str, Any] = {"at": 0.0, "backend": "", "models": []}


TOOLS: list[dict[str, Any]] = [
    {
        "name": "generate_image",
        "description": (
            "Generate an image from a text prompt. The file is saved into the "
            "user's Studio gallery and the absolute path is returned. Runs "
            "synchronously (up to a few minutes for heavy models). Costs "
            "credits from the user's media balance. Pick the model to fit the "
            "request: call list_media_models (type=image) and choose by "
            "traits, tier, and price - e.g. a cheap default/fastest model for "
            "quick or iterative asks, highest_quality or a premium/frontier "
            "model when the user wants photorealism, fine detail, or "
            "legible text in the image. Omit model only for generic requests. "
            "With refine_passes (1 or 2) the picture is then checked against "
            "the prompt and fixed with one edit per pass; each pass may cost "
            "one edit, so call quote_media (kind=refine) first, tell the user "
            "the price and only refine once they agree. "
            "Every spend shows its price first and waits for the user's "
            "agreement (quote_media prices any request without spending)."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "prompt": {
                    "type": "string",
                    "description": "What to draw, as a detailed visual description.",
                },
                "model": {
                    "type": "string",
                    "description": (
                        "Image model id (see list_media_models). When omitted, "
                        "the catalog's default-trait model is used."
                    ),
                },
                "aspect_ratio": {
                    "type": "string",
                    "description": 'Aspect ratio such as "1:1", "16:9", "9:16" (model dependent).',
                },
                "width": {"type": "integer", "description": "Width in pixels (model dependent)."},
                "height": {"type": "integer", "description": "Height in pixels (model dependent)."},
                "style_preset": {
                    "type": "string",
                    "description": "Optional style preset name (model dependent).",
                },
                "refine_passes": {
                    "type": "integer",
                    "minimum": 0,
                    "maximum": MAX_REFINE_PASSES,
                    "description": (
                        "0 (default), 1 or 2 critique-and-edit passes after "
                        "generation. Only after the user agreed to the price "
                        "quote_media (kind=refine) returned."
                    ),
                },
            },
            "required": ["prompt"],
        },
    },
    {
        "name": "generate_video",
        "description": (
            "Queue a video generation from a text prompt (optionally animating "
            "a local reference image). Returns a queue_id immediately; call "
            "check_media to poll and download the finished file. Video is the "
            "most expensive media kind (roughly $0.4 to $10+ per clip depending "
            "on the model): call quote_media (kind=video) with the exact "
            "settings, tell the user the price and wait for their agreement "
            "before queueing."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "prompt": {
                    "type": "string",
                    "description": "What should happen in the video.",
                },
                "model": {
                    "type": "string",
                    "description": "Video model id (required; see list_media_models).",
                },
                "duration": {
                    "type": "string",
                    "description": 'Clip duration as a string with unit, e.g. "5s" (model dependent). Defaults to "5s".',
                },
                "aspect_ratio": {
                    "type": "string",
                    "description": 'Aspect ratio such as "16:9" (model dependent).',
                },
                "resolution": {
                    "type": "string",
                    "description": 'Resolution such as "720p" (model dependent).',
                },
                "image_path": {
                    "type": "string",
                    "description": (
                        "Absolute path of a local image. With an image-to-video "
                        "model it is the opening frame to animate; with a "
                        "reference-to-video model it steers style and subject "
                        "while the prompt drives the action (a kling reference "
                        "model takes it as a character: name it @Element1 in the "
                        "prompt). Requires a model of one of those two types."
                    ),
                },
            },
            "required": ["prompt", "model"],
        },
    },
    {
        "name": "generate_music",
        "description": (
            "Queue a music/audio-track generation from a text prompt. Returns "
            "a queue_id immediately; call check_media to poll and download the "
            "finished file. Costs credits from the user's media balance: "
            "call quote_media (kind=music) first, tell the user the price and "
            "wait for their agreement."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "prompt": {
                    "type": "string",
                    "description": "Style, mood, instrumentation, tempo of the track.",
                },
                "model": {
                    "type": "string",
                    "description": (
                        "Music model id (see list_media_models). Defaults to a "
                        "music model from the catalog."
                    ),
                },
                "lyrics": {
                    "type": "string",
                    "description": (
                        "Lyrics to sing. Some models require lyrics, some forbid "
                        "them - check the model's constraints if the queue call "
                        "is rejected."
                    ),
                },
                "duration_seconds": {
                    "type": "integer",
                    "description": (
                        "Track duration in seconds. Only for a model whose "
                        "constraints publish duration_options or "
                        "min_duration/max_duration; omit it otherwise."
                    ),
                },
                "instrumental": {
                    "type": "boolean",
                    "description": (
                        "Force an instrumental track (no vocals). Only where "
                        "supports_force_instrumental is true."
                    ),
                },
                "write_lyrics": {
                    "type": "boolean",
                    "description": (
                        "Let the model write the lyrics from the prompt. Only "
                        "where supports_lyrics_optimizer is true; send no lyrics."
                    ),
                },
                "loop": {
                    "type": "boolean",
                    "description": (
                        "Render a clip whose end splices back into its start "
                        "(ambience beds). Only where supports_loop is true."
                    ),
                },
                "voice": {
                    "type": "string",
                    "description": (
                        "Some models on this queue speak instead of play: they "
                        "list voices in their constraints and read the prompt "
                        "aloud. Pick one of those voices for them."
                    ),
                },
                "speed": {
                    "type": "number",
                    "description": (
                        "Speaking speed, where supports_speed is true, between "
                        "min_speed and max_speed."
                    ),
                },
            },
            "required": ["prompt"],
        },
    },
    {
        "name": "check_media",
        "description": (
            "Check a queued image, video, music or voice generation. While "
            "rendering it returns a pending status (wait ~30 seconds between "
            "checks); once complete it downloads the file into the user's "
            "Studio gallery and returns the absolute path. Checking is free."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "kind": {"type": "string", "enum": ["image", "video", "music", "speech"]},
                "queue_id": {
                    "type": "string",
                    "description": "The queue_id a generate, edit or speech tool returned.",
                },
                "operation": {
                    "type": "string",
                    "enum": ["generate", "edit", "multi-edit"],
                    "description": "For kind=image: the operation that queued it, as the queued result says. Defaults to generate.",
                },
                "model": {
                    "type": "string",
                    "description": "The model id the job was queued with (required by the backend).",
                },
            },
            "required": ["kind", "queue_id", "model"],
        },
    },
    {
        "name": "estimate_image_refine",
        "description": (
            "Kept for one version: the same as quote_media with kind=refine. "
            "Price of refining a generated image: the edit model a refine "
            "uses and the most it can cost in credits for the given number of "
            "passes (one edit per pass, nothing for a pass that finds nothing "
            "to fix). Spends nothing. Quote it to the user before setting "
            "refine_passes on generate_image."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "passes": {"type": "integer", "minimum": 1, "maximum": MAX_REFINE_PASSES},
            },
        },
    },
    {
        "name": "list_media_models",
        "description": (
            "List the media models available to the user: id, type, tier "
            "(standard < premium < frontier), traits (default, fastest, "
            "highest_quality, most_uncensored), price per generation, and "
            "generation constraints (aspect ratios, durations, resolutions). "
            "For tts it also lists the user's own cloned voices (my_voices). "
            "Call this before generating and choose the model that best fits "
            "the request and the user's budget; quote_media gives the exact "
            "price of a request."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "type": {
                    "type": "string",
                    "enum": list(MEDIA_TYPES),
                    "description": "Only return models of this type.",
                },
            },
        },
    },
    {
        "name": "edit_image",
        "description": (
            "Retouch a picture, or compose two or three into one, from a "
            "prompt: one source is a plain edit, two or three a multi-image "
            "edit (put the people or objects of each into one scene, swap a "
            "background, apply one picture's style to another). Sources are "
            "the user's files: an absolute local path (an attachment or a "
            "file the user named) or a gallery file name; never a link. Each "
            "source is a PNG, JPEG or WebP of at least 256 px a side and at "
            "most 5 MB. The result is saved into the Studio gallery and its "
            "path returned. " + SPEND_RULE
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "prompt": {"type": "string", "description": "What to change, or how to combine the sources."},
                "images": {
                    "type": "array",
                    "items": {"type": "string"},
                    "minItems": 1,
                    "maxItems": MAX_EDIT_SOURCES,
                    "description": "1 to 3 sources: absolute paths or gallery file names.",
                },
                "model": {
                    "type": "string",
                    "description": "Edit model id (quote_media kind=edit lists them with prices). Defaults to the catalog's default edit model.",
                },
                "aspect_ratio": {"type": "string", "description": 'Output format such as "16:9" (model dependent).'},
                "max_credits": {
                    "type": "number",
                    "description": "The price the user agreed to, from quote_media. The tool spends nothing above it.",
                },
            },
            "required": ["prompt", "images", "max_credits"],
        },
    },
    {
        "name": "upscale_image",
        "description": (
            "Enlarge a picture 2 to 4 times, sharpening detail. The source is "
            "the user's file (absolute path) or a gallery file name, never a "
            "link; PNG, JPEG or WebP, at least 256 px a side. Saved into the "
            "Studio gallery. " + SPEND_RULE
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "image": {"type": "string", "description": "Absolute path or gallery file name."},
                "scale": {"type": "integer", "minimum": 2, "maximum": 4, "description": "Defaults to 2."},
                "max_credits": {"type": "number", "description": "The price the user agreed to, from quote_media."},
            },
            "required": ["image", "max_credits"],
        },
    },
    {
        "name": "make_speech",
        "description": (
            "Read a text aloud and save the audio into the Studio gallery. "
            "Pick a model and a voice from quote_media (kind=speech) or "
            "list_media_models (type=tts). The user's own cloned voice "
            "(my_voices in list_media_models, as cloned:<id>) speaks only "
            "on the model it was made for, and only because they made it "
            "with their consent; use it only when they ask for their voice. "
            "A voice model of the music queue answers with a queue_id: call "
            "check_media with kind=speech. " + SPEND_RULE
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "text": {"type": "string", "description": "What to say, in the language to be spoken."},
                "model": {"type": "string", "description": "Voice model id. Defaults to the cheapest voice model."},
                "voice": {"type": "string", "description": "One of the model's voices, or cloned:<id>."},
                "speed": {"type": "number", "description": "0.25 to 4 where the model takes a speed."},
                "format": {"type": "string", "enum": ["mp3", "wav", "flac"], "description": "Defaults to mp3."},
                "max_credits": {"type": "number", "description": "The price the user agreed to, from quote_media."},
            },
            "required": ["text", "max_credits"],
        },
    },
    {
        "name": "transcribe_audio",
        "description": (
            "Turn a short audio or video clip (up to ten minutes) of the "
            "user's into text, with the app's own transcription model. The "
            "file is an absolute local path or a gallery file name, never a "
            "link; MP3, M4A, WAV, FLAC, OGG or MP4. For a longer recording, "
            "suggest importing it as a note instead. Without max_credits it "
            "only returns the price; call again with max_credits once the "
            "user agrees. " + SPEND_RULE
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "file": {"type": "string", "description": "Absolute path or gallery file name."},
                "language": {"type": "string", "description": 'Spoken language code such as "fr", when known.'},
                "max_credits": {"type": "number", "description": "The price the user agreed to."},
            },
            "required": ["file"],
        },
    },
    {
        "name": "quote_media",
        "description": (
            "The price of a media request, in credits (100 credits = 1 US "
            "dollar), without spending anything. With only kind, lists the "
            "models of that kind with their prices, cheapest first (for edit "
            "and upscale also the latest gallery pictures). With a model, "
            "prices that exact request: text for speech, duration_seconds "
            "for music, scale for upscale, images (how many) for edit, "
            "duration/resolution/aspect_ratio for video (the operator's own "
            "quote), file for transcription, passes for refine. Always tell "
            "the user the price and wait for their agreement before a tool "
            "that spends."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "kind": {
                    "type": "string",
                    "enum": ["image", "edit", "upscale", "video", "music", "speech", "transcription", "refine"],
                },
                "model": {"type": "string"},
                "text": {"type": "string"},
                "duration_seconds": {"type": "number"},
                "scale": {"type": "integer", "minimum": 2, "maximum": 4},
                "images": {"type": "integer", "minimum": 1, "maximum": MAX_EDIT_SOURCES},
                "duration": {"type": "string"},
                "resolution": {"type": "string"},
                "aspect_ratio": {"type": "string"},
                "file": {"type": "string", "description": "For transcription: the clip, by path or gallery name."},
                "passes": {"type": "integer", "minimum": 1, "maximum": MAX_REFINE_PASSES},
            },
            "required": ["kind"],
        },
    },
    {
        "name": "media_balance",
        "description": (
            "The user's Carpe Diem balance in credits and the payment rail "
            "in use. Read only. Never suggest switching the payment rail or "
            "topping up: that decision is the user's, in Settings."
        ),
        "inputSchema": {"type": "object", "properties": {}},
    },
    {
        # Word, Excel and PowerPoint files (ADR-0090). The app's own writers
        # make them, the same ones the phone's assistant uses, so a request
        # makes the same file on both. Both descriptions are the Rust ones,
        # verbatim (a Rust test reads this file to keep them so).
        "name": "make_document",
        "description": "Make a Word document (docx), an Excel workbook (xlsx) or a PowerPoint deck (pptx) the user can open, share and save. Use it when the user asks for a file, a spreadsheet, slides or a document to send, not for an answer that belongs in the chat. The file is saved in the user's gallery; copy the subrosa:file block the tool returns into your reply.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "kind": {"type": "string", "enum": ["docx", "xlsx", "pptx"]},
                "title": {
                    "type": "string",
                    "description": "The file's title, in the user's language.",
                },
                "content": {
                    "type": "object",
                    "description": "docx: {markdown} (headings, lists, tables, bold, links) or {sections: [{heading, level, paragraphs, bullets, numbered, table: {header, rows}, quote}]}. xlsx: {sheets: [{name, columns: [{width, format}], rows: [[cell]], header, freezeHeader}]}; a cell is a number, text, true/false, null, an ISO date, a formula starting with = (like =SUM(B2:B9)), or {value or formula, format, bold}; formats like #,##0.00, 0.0%, yyyy-mm-dd. pptx: {slides: [{layout: title|bullets|two_column|image, title, subtitle, bullets: [text or {text, level}], left: {heading, bullets}, right: {heading, bullets}, image: a gallery picture's file name, caption, notes}]}; notes are the speaker notes.",
                },
            },
            "required": ["kind", "title", "content"],
        },
    },
]


def main() -> None:
    if len(sys.argv) < 2:
        raise SystemExit("Usage: june_media_mcp.py <coordinates_json_path>")

    target = sys.argv[1]
    while True:
        message = read_message()
        if message is None:
            return
        response_message = handle_message(target, message)
        if response_message is not None:
            write_message(response_message)


def resolve_coordinates(target: str) -> tuple[str, str]:
    """Resolve the proxy base URL and token for THIS call (re-read per call so
    a gateway-hosted server keeps working across app restarts)."""
    if target.startswith("http://") or target.startswith("https://"):
        return target.rstrip("/"), os.environ.get(TOKEN_ENV_VAR, "")

    try:
        with open(target, encoding="utf-8") as handle:
            coordinates = json.load(handle)
    except (OSError, json.JSONDecodeError) as exc:
        raise RuntimeError(
            "Could not read the June media proxy coordinates "
            f"({target}): {exc}. The June app rewrites this file at "
            "startup; is the app running?"
        )

    base_url = str(coordinates.get("base_url") or "").rstrip("/")
    token = str(coordinates.get("token") or "")
    if not base_url:
        raise RuntimeError(
            f"The June media proxy coordinates file ({target}) has no base_url."
        )
    return base_url, token


def read_message() -> dict[str, Any] | None:
    while True:
        first = sys.stdin.buffer.readline()
        if first == b"":
            return None
        if first.strip():
            break
    if not first.lower().startswith(b"content-length:"):
        stripped = first.strip()
        return json.loads(stripped.decode("utf-8"))

    headers: dict[str, str] = {}
    name, _, value = first.decode("ascii", "replace").partition(":")
    headers[name.lower()] = value.strip()
    while True:
        line = sys.stdin.buffer.readline()
        if line == b"":
            return None
        if line in (b"\r\n", b"\n"):
            break
        name, _, value = line.decode("ascii", "replace").partition(":")
        headers[name.lower()] = value.strip()

    length = int(headers.get("content-length", "0"))
    if length <= 0:
        return None
    body = sys.stdin.buffer.read(length)
    return json.loads(body.decode("utf-8"))


def write_message(payload: dict[str, Any]) -> None:
    sys.stdout.write(json.dumps(payload, ensure_ascii=False, separators=(",", ":")))
    sys.stdout.write("\n")
    sys.stdout.flush()


def handle_message(target: str, message: dict[str, Any]) -> dict[str, Any] | None:
    method = message.get("method")
    request_id = message.get("id")

    if method == "initialize":
        return response(
            request_id,
            {
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {"tools": {}},
                "serverInfo": SERVER_INFO,
            },
        )
    if method == "notifications/initialized":
        return None
    if method == "ping":
        return response(request_id, {})
    if method == "tools/list":
        return response(request_id, {"tools": TOOLS})
    if method == "tools/call":
        return call_tool(target, request_id, message.get("params") or {})

    if request_id is None:
        return None
    return error_response(request_id, -32601, f"Unknown method: {method}")


def call_tool(target: str, request_id: Any, params: dict[str, Any]) -> dict[str, Any]:
    name = params.get("name")
    arguments = params.get("arguments") or {}
    handlers = {
        "generate_image": generate_image,
        "generate_video": generate_video,
        "generate_music": generate_music,
        "check_media": check_media,
        "estimate_image_refine": estimate_image_refine,
        "list_media_models": list_media_models,
        "make_document": make_document,
        "edit_image": edit_image,
        "upscale_image": upscale_image,
        "make_speech": make_speech,
        "transcribe_audio": transcribe_audio,
        "quote_media": quote_media,
        "media_balance": media_balance,
    }
    try:
        handler = handlers.get(str(name))
        if handler is None:
            return error_response(request_id, -32602, f"Unknown tool: {name}")
        # Resolved inside the try so a missing/corrupt coordinates file
        # surfaces as a tool error the agent can report, not a dead server.
        base_url, token = resolve_coordinates(target)
        result = handler(base_url, token, arguments)
    except Exception as exc:
        return response(
            request_id,
            {
                "isError": True,
                "content": [
                    {
                        "type": "text",
                        "text": json.dumps(
                            {"error": str(exc)}, ensure_ascii=False, indent=2
                        ),
                    }
                ],
            },
        )

    # A tool whose answer is prose for the agent to act on (a block to copy
    # verbatim) says so with `_text`; JSON would escape its newlines.
    text = result.pop("_text", None)
    return response(
        request_id,
        {
            "content": [
                {
                    "type": "text",
                    "text": text
                    if isinstance(text, str)
                    else json.dumps(result, ensure_ascii=False, indent=2),
                }
            ],
            "structuredContent": result,
        },
    )


# --- tools --------------------------------------------------------------------


def generate_image(base_url: str, token: str, arguments: dict[str, Any]) -> dict[str, Any]:
    started = time.monotonic()
    prompt = str(arguments.get("prompt") or "").strip()
    if not prompt:
        raise ValueError("prompt is required")
    model = str(arguments.get("model") or "").strip() or default_model(
        base_url, token, "image"
    )
    body: dict[str, Any] = {
        "model": model,
        "prompt": prompt,
        "format": "png",
        "variants": 1,
        "hide_watermark": True,
    }
    for field in ("aspect_ratio", "style_preset"):
        value = arguments.get(field)
        if isinstance(value, str) and value.strip():
            body[field] = value.strip()
    for field in ("width", "height"):
        value = arguments.get(field)
        if isinstance(value, int) and value > 0:
            body[field] = value

    if is_heavy_image_model(model):
        rendered = generate_image_via_queue(base_url, token, body)
    else:
        dto = proxy_request(
            base_url, token, "POST", "/image/generate", body, IMAGE_SYNC_TIMEOUT_SECONDS
        )
        if dto.get("ok"):
            rendered = (first_image(dto), "png")
        elif wants_async_queue(dto):
            # The backend redirects heavy models to its async queue: either
            # the ~60 s edge cap 502s, or the model is rejected upfront with
            # 409 MODEL_REQUIRES_ASYNC. The queue renders the same request.
            rendered = generate_image_via_queue(base_url, token, body)
        else:
            raise RuntimeError(upstream_error(dto, "Image generation failed."))
    if isinstance(rendered, dict):
        return rendered
    b64, extension = rendered

    artifact = save_artifact(
        base_url,
        token,
        {
            "base64": b64,
            "extension": extension,
            "generation": {"kind": "image", "model": model, "prompt": prompt},
        },
    )
    result: dict[str, Any] = {
        "status": "completed",
        "kind": "image",
        "model": model,
        "file_path": artifact.get("path"),
        "file_name": artifact.get("fileName"),
        "note": "Saved into the user's Studio gallery.",
    }
    passes = refine_passes_of(arguments)
    if passes:
        deadline = started + TOOL_DEADLINE_SECONDS
        result.update(refine_image(base_url, token, artifact, prompt, passes, deadline))
    return result


def refine_passes_of(arguments: dict[str, Any]) -> int:
    value = arguments.get("refine_passes")
    if isinstance(value, bool) or not isinstance(value, int):
        return 0
    return max(0, min(MAX_REFINE_PASSES, value))


def refine_image(
    base_url: str,
    token: str,
    artifact: dict[str, Any],
    prompt: str,
    passes: int,
    deadline: float,
) -> dict[str, Any]:
    """Run up to `passes` critique-and-edit rounds through the app. Each new
    version is saved in the gallery as a version of the first image, so the
    Studio shows them as one lineage. Stops early once the picture passes."""
    root = str(artifact.get("fileName") or "")
    current = root
    current_path = artifact.get("path")
    versions: list[dict[str, Any]] = []
    critiques: list[dict[str, Any]] = []
    for n in range(1, passes + 1):
        remaining = int(deadline - time.monotonic())
        if remaining < MIN_PASS_SECONDS:
            break
        outcome = call_proxy(
            base_url,
            token,
            "/media/refine",
            {
                "fileName": current,
                "prompt": prompt,
                "root": root,
                "n": n,
                # The critique comes first; leave it a margin.
                "waitSeconds": max(5, remaining - 30),
            },
            REFINE_TIMEOUT_SECONDS,
        )
        critiques.append(outcome.get("critique") or {})
        if outcome.get("pending"):
            versions.append({"n": n, "status": "pending"})
            break
        if not outcome.get("fileName"):
            break
        current = str(outcome["fileName"])
        current_path = outcome.get("path")
        versions.append({"n": n, "file_name": current, "file_path": current_path})
    return {
        "file_path": current_path,
        "file_name": current,
        "refine": {"versions": versions, "critiques": critiques},
        "note": (
            "Saved into the user's Studio gallery. Refined versions are kept "
            "next to the first image as versions of it."
            if versions
            else "Saved into the user's Studio gallery. The check found nothing to fix."
        ),
    }


def estimate_image_refine(
    base_url: str, token: str, arguments: dict[str, Any]
) -> dict[str, Any]:
    passes = refine_passes_of({"refine_passes": arguments.get("passes")}) or MAX_REFINE_PASSES
    return call_proxy(
        base_url, token, "/media/refine", {"estimateOnly": True, "passes": passes}, REQUEST_TIMEOUT_SECONDS
    )


def generate_image_via_queue(
    base_url: str,
    token: str,
    body: dict[str, Any],
    operation: str = "generate",
    ceiling: Any = None,
) -> tuple[str, str] | dict[str, Any]:
    """Queue an image (`generate`, `edit` or `multi-edit`) and wait for it a
    few minutes. Answers the picture, or a queued result `check_media`
    finishes when it takes longer."""
    if operation == "generate":
        dto = proxy_request(base_url, token, "POST", f"/image/{operation}/queue", body)
    else:
        dto = paid_request(base_url, token, f"/image/{operation}/queue", body, ceiling)
        if dto.get("status") == "needs_agreement":
            return dto
    if not dto.get("ok"):
        raise RuntimeError(
            upstream_error(dto, "The image failed to queue.") + NOT_RETRIED
        )
    queue_id = queue_id_of(dto.get("json") or {})
    model = str(body.get("model") or "")
    for _ in range(IMAGE_QUEUE_MAX_ATTEMPTS):
        rendered = retrieve_image(base_url, token, operation, queue_id, model)
        if rendered is not None:
            return rendered
        time.sleep(IMAGE_QUEUE_POLL_SECONDS)
    result = queued_result("image", queue_id, model)
    result["operation"] = operation
    result["note"] = (
        "The picture is taking longer than expected. Call check_media with "
        f"kind=image, operation={operation}, this queue_id and this model in "
        "about a minute; it is paid for already, so do not start it again."
    )
    return result


def retrieve_image(
    base_url: str, token: str, operation: str, queue_id: str, model: str
) -> tuple[str, str] | None:
    """One poll of an image queue: the picture once done, None while pending.
    Superset body: Venice reads `id`, Carpe Diem `queue_id` + `model`."""
    dto = proxy_request(
        base_url,
        token,
        "POST",
        f"/image/{operation}/retrieve",
        {"id": queue_id, "queue_id": queue_id, "model": model},
    )
    # The retrieve endpoint answers JSON while pending and raw image bytes
    # once done; the proxy base64-encodes raw bytes for us. Some models
    # deliver the bytes inside a JSON envelope instead.
    raw = dto.get("bodyBase64")
    if isinstance(raw, str) and raw:
        return raw, extension_of(dto.get("contentType"), "png")
    payload = dto.get("json") or {}
    if isinstance(payload, dict) and payload.get("images"):
        return first_image(dto), "png"
    status = str(payload.get("status") or "").lower()
    if status in ("failed", "error", "cancelled", "canceled"):
        raise RuntimeError(str(payload.get("error") or "The image generation failed."))
    # A busy or failing check (429, 5xx) is not a failed picture: it is paid
    # for already, so keep waiting and, at worst, hand back its queue_id.
    code = dto.get("status")
    if not dto.get("ok") and isinstance(code, int) and 400 <= code < 500 and code not in (408, 409, 425, 429):
        raise RuntimeError(upstream_error(dto, "Checking the image failed."))
    return None


def generate_video(base_url: str, token: str, arguments: dict[str, Any]) -> dict[str, Any]:
    prompt = str(arguments.get("prompt") or "").strip()
    model = str(arguments.get("model") or "").strip()
    if not prompt:
        raise ValueError("prompt is required")
    if not model:
        raise ValueError("model is required (call list_media_models with type=video)")
    body: dict[str, Any] = {
        "model": model,
        "prompt": prompt,
        "duration": str(arguments.get("duration") or "5s"),
    }
    for field in ("aspect_ratio", "resolution"):
        value = arguments.get(field)
        if isinstance(value, str) and value.strip():
            body[field] = value.strip()
    image_path = str(arguments.get("image_path") or "").strip()
    if image_path:
        data_uri = local_image_data_uri(image_path)
        # Reference-to-video models take the photo as a style/subject reference
        # (a list), image-to-video as the opening frame.
        lowered = model.lower()
        if lowered.startswith("kling-") and "reference-to-video" in lowered:
            # Kling ignores the flat reference field and refuses a render
            # with no visual input; it reads references as elements. Its V3
            # variant also refuses to start without an opening frame.
            body["elements"] = [{"frontal_image_url": data_uri}]
            if lowered.startswith("kling-v3-"):
                body["image_url"] = data_uri
        elif "reference-to-video" in lowered:
            body["reference_image_urls"] = [data_uri]
        else:
            body["image_url"] = data_uri

    dto = proxy_request(base_url, token, "POST", "/video/queue", body)
    if not dto.get("ok"):
        raise RuntimeError(upstream_error(dto, "Video generation failed to queue."))
    return queued_result("video", queue_id_of(dto.get("json") or {}), model)


def generate_music(base_url: str, token: str, arguments: dict[str, Any]) -> dict[str, Any]:
    prompt = str(arguments.get("prompt") or "").strip()
    if not prompt:
        raise ValueError("prompt is required")
    model = str(arguments.get("model") or "").strip() or default_model(
        base_url, token, "music"
    )
    body: dict[str, Any] = {"model": model, "prompt": prompt}
    lyrics = arguments.get("lyrics")
    if isinstance(lyrics, str) and lyrics.strip():
        body["lyrics_prompt"] = lyrics
    duration = arguments.get("duration_seconds")
    if isinstance(duration, int) and duration > 0:
        body["duration_seconds"] = duration
    # Only a true flag goes out: Venice refuses `force_instrumental: false`
    # on the models that have no such key, so "false" is said by omission.
    if arguments.get("instrumental") is True:
        body["force_instrumental"] = True
    if arguments.get("write_lyrics") is True:
        body["lyrics_optimizer"] = True
        body.pop("lyrics_prompt", None)
    if arguments.get("loop") is True:
        body["loop"] = True
    voice = arguments.get("voice")
    if isinstance(voice, str) and voice.strip():
        body["voice"] = voice.strip()
    speed = arguments.get("speed")
    if isinstance(speed, (int, float)) and not isinstance(speed, bool) and speed > 0:
        body["speed"] = speed

    dto = proxy_request(base_url, token, "POST", music_paths(base_url, token)["queue"], body)
    if not dto.get("ok"):
        raise RuntimeError(upstream_error(dto, "Music generation failed to queue."))
    return queued_result("music", queue_id_of(dto.get("json") or {}), model)


def check_media(base_url: str, token: str, arguments: dict[str, Any]) -> dict[str, Any]:
    kind = str(arguments.get("kind") or "").strip()
    queue_id = str(arguments.get("queue_id") or "").strip()
    model = str(arguments.get("model") or "").strip()
    if kind not in ("image", "video", "music", "speech"):
        raise ValueError('kind must be "image", "video", "music" or "speech"')
    if not queue_id or not model:
        raise ValueError("queue_id and model are required")

    if kind == "image":
        operation = str(arguments.get("operation") or "generate").strip()
        if operation not in ("generate", "edit", "multi-edit"):
            raise ValueError('operation must be "generate", "edit" or "multi-edit"')
        rendered = retrieve_image(base_url, token, operation, queue_id, model)
        if rendered is None:
            return {
                "status": "pending",
                "kind": kind,
                "operation": operation,
                "queue_id": queue_id,
                "model": model,
                "note": "Still rendering. Check again in about 30 seconds.",
            }
        b64, extension = rendered
        artifact = save_artifact(
            base_url,
            token,
            {"base64": b64, "extension": extension, "generation": {"kind": "image", "model": model}},
        )
        return completed("image", model, artifact)

    if kind == "video":
        retrieve_path = "/video/retrieve"
        url_fields = ("video_url", "url")
        extension = "mp4"
    else:
        retrieve_path = music_paths(base_url, token)["retrieve"]
        url_fields = ("audio_url", "url")
        extension = "mp3"

    # Superset body: Venice reads `id`, Carpe Diem reads `queue_id` + `model`.
    dto = proxy_request(
        base_url,
        token,
        "POST",
        retrieve_path,
        {"id": queue_id, "queue_id": queue_id, "model": model},
    )
    if not dto.get("ok"):
        raise RuntimeError(upstream_error(dto, "Checking the job failed."))
    payload = dto.get("json") or {}
    status = str(payload.get("status") or "").lower()
    if status in ("failed", "error", "cancelled", "canceled"):
        raise RuntimeError(str(payload.get("error") or "The generation failed."))
    if status in ("completed", "complete", "succeeded", "success", "done"):
        url = next(
            (payload[field] for field in url_fields if isinstance(payload.get(field), str)),
            "",
        )
        if not url:
            raise RuntimeError("The job completed but returned no file URL.")
        artifact = save_artifact(
            base_url,
            token,
            {"url": url, "extension": extension, "generation": {"kind": kind, "model": model}},
        )
        return completed(kind, model, artifact)
    return {
        "status": status or "pending",
        "kind": kind,
        "queue_id": queue_id,
        "model": model,
        "note": "Still rendering. Check again in about 30 seconds.",
    }


def list_media_models(base_url: str, token: str, arguments: dict[str, Any]) -> dict[str, Any]:
    backend, models = catalog(base_url, token)
    wanted = str(arguments.get("type") or "").strip()
    if wanted:
        models = [model for model in models if model["type"] == wanted]
    result: dict[str, Any] = {"backend": backend, "models": models}
    if wanted in ("", "tts"):
        # Best effort: a list without them still lets the agent work.
        try:
            mine = call_proxy(base_url, token, "/media/voices", {}, REQUEST_TIMEOUT_SECONDS)
            if mine.get("voices"):
                result["my_voices"] = mine["voices"]
        except RuntimeError:
            pass
    return result


# --- the Carpe Diem set (ADR-0173) --------------------------------------------

NOT_RETRIED = " Nothing was retried; tell the user what failed."


def quote_media(base_url: str, token: str, arguments: dict[str, Any]) -> dict[str, Any]:
    kind = str(arguments.get("kind") or "").strip()
    if kind == "refine":
        return estimate_image_refine(base_url, token, {"passes": arguments.get("passes")})
    if kind == "transcription":
        source = str(arguments.get("file") or "").strip()
        if not source:
            return call_proxy(base_url, token, "/media/quote", {"kind": kind}, REQUEST_TIMEOUT_SECONDS)
        data, extension = read_audio_source(base_url, token, source)
        return call_proxy(
            base_url,
            token,
            "/media/transcribe",
            {"base64": data, "extension": extension, "estimate_only": True},
            SAVE_TIMEOUT_SECONDS,
        )
    query = {
        key: arguments[key]
        for key in ("kind", "model", "text", "duration_seconds", "scale", "images", "duration", "resolution", "aspect_ratio")
        if key in arguments and arguments[key] not in (None, "")
    }
    return call_proxy(base_url, token, "/media/quote", query, REQUEST_TIMEOUT_SECONDS)


def media_balance(base_url: str, token: str, arguments: dict[str, Any]) -> dict[str, Any]:
    return call_proxy(base_url, token, "/media/balance", {}, REQUEST_TIMEOUT_SECONDS)


def priced(base_url: str, token: str, query: dict[str, Any]) -> dict[str, Any]:
    """The price of the request about to run: the named model's, or the one
    the app would pick when none is named."""
    query = dict(query)
    query["price_default"] = True
    return call_proxy(base_url, token, "/media/quote", query, REQUEST_TIMEOUT_SECONDS)


def paid_request(
    base_url: str,
    token: str,
    path: str,
    body: dict[str, Any],
    ceiling: Any,
    timeout: int = REQUEST_TIMEOUT_SECONDS,
) -> dict[str, Any]:
    """A paid submission of this set, through the app's gate: the app prices
    it itself and sends it only when `ceiling` covers that price. Answers the
    media proxy's response, or `needs_agreement` with the price."""
    return call_proxy(
        base_url,
        token,
        "/media/paid",
        {"path": path, "body": body, "max_credits": ceiling},
        timeout,
    )


def agreed(arguments: dict[str, Any], credits: Any) -> bool:
    """Whether max_credits covers the price. An unpublished price needs a
    ceiling all the same: the user agreed to spend something."""
    ceiling = arguments.get("max_credits")
    if isinstance(ceiling, bool) or not isinstance(ceiling, (int, float)) or ceiling <= 0:
        return False
    if not isinstance(credits, (int, float)) or isinstance(credits, bool):
        return True
    return credits <= ceiling + 1e-9


def needs_agreement(quote: dict[str, Any]) -> dict[str, Any]:
    return {
        "status": "needs_agreement",
        "model": quote.get("model"),
        "credits": quote.get("credits"),
        "basis": quote.get("basis"),
        "spent": 0,
        "note": (
            "Nothing was spent. Tell the user this price and call again with "
            "max_credits set to it once they agree."
            if quote.get("credits") is not None
            else "Nothing was spent. This model publishes no price, yet it costs "
            "credits: say so, and call again with max_credits once the user agrees."
        ),
    }


def edit_image(base_url: str, token: str, arguments: dict[str, Any]) -> dict[str, Any]:
    prompt = str(arguments.get("prompt") or "").strip()
    if not prompt:
        raise ValueError("prompt is required")
    refs = arguments.get("images")
    if isinstance(refs, str):
        refs = [refs]
    if not isinstance(refs, list) or not 1 <= len(refs) <= MAX_EDIT_SOURCES:
        raise ValueError("images takes one to three sources (paths or gallery file names).")
    sources = [read_image_source(base_url, token, str(ref)) for ref in refs]
    model = str(arguments.get("model") or "").strip()
    query: dict[str, Any] = {"kind": "edit", "images": len(sources)}
    if model:
        query["model"] = model
    quote = priced(base_url, token, query)
    if not agreed(arguments, quote.get("credits")):
        return needs_agreement(quote)
    model = str(quote.get("model") or model)
    uris = [f"data:{mime};base64,{data}" for data, mime in sources]
    aspect_ratio = str(arguments.get("aspect_ratio") or "").strip()
    body: dict[str, Any] = {"model": model, "prompt": prompt, "safe_mode": False}
    # A format, or more than one source, goes to the multi-image route (the
    # plain edit follows its input's format; edit-image.ts measured it).
    if len(uris) > 1 or aspect_ratio:
        body["images"] = uris
        if aspect_ratio:
            body["aspect_ratio"] = aspect_ratio
        operation = "multi-edit"
    else:
        body["image"] = uris[0]
        operation = "edit"
    rendered = run_image_operation(base_url, token, operation, body, arguments.get("max_credits"))
    if isinstance(rendered, dict):
        return rendered
    b64, extension = rendered
    artifact = save_artifact(
        base_url,
        token,
        {
            "base64": b64,
            "extension": extension,
            "generation": {"kind": "image", "model": model, "prompt": prompt, "operation": operation},
        },
    )
    result = completed("image", model, artifact)
    result["operation"] = operation
    result["credits"] = quote.get("credits")
    return result


def run_image_operation(
    base_url: str, token: str, operation: str, body: dict[str, Any], ceiling: Any
) -> tuple[str, str] | dict[str, Any]:
    """An edit or a multi-image edit, the way the Studio runs them: a light
    edit answers on the spot, a heavy one or a refused sync call queues. The
    multi-image route is a queue on Carpe Diem and answers on the spot on
    Venice."""
    backend, _ = catalog(base_url, token)
    model = str(body.get("model") or "")
    queue_first = operation == "multi-edit" or any(m in model.lower() for m in HEAVY_EDIT_MODELS)
    if queue_first and backend == "carpe-diem":
        return generate_image_via_queue(base_url, token, body, operation, ceiling)
    dto = paid_request(base_url, token, f"/image/{operation}", body, ceiling, IMAGE_SYNC_TIMEOUT_SECONDS)
    if dto.get("status") == "needs_agreement":
        return dto
    raw = dto.get("bodyBase64")
    if dto.get("ok") and isinstance(raw, str) and raw:
        return raw, extension_of(dto.get("contentType"), "png")
    if dto.get("ok"):
        return first_image(dto), "png"
    if wants_async_queue(dto) and backend == "carpe-diem":
        # The sync call was refused before rendering: the queue renders the
        # same request, once (the edge cap's answer is not a charge).
        return generate_image_via_queue(base_url, token, body, operation, ceiling)
    raise RuntimeError(upstream_error(dto, "The edit failed.") + NOT_RETRIED)


def upscale_image(base_url: str, token: str, arguments: dict[str, Any]) -> dict[str, Any]:
    data, _ = read_image_source(base_url, token, str(arguments.get("image") or ""))
    scale = arguments.get("scale", 2)
    if isinstance(scale, bool) or not isinstance(scale, int) or not 2 <= scale <= 4:
        raise ValueError("scale must be 2, 3 or 4.")
    quote = priced(base_url, token, {"kind": "upscale", "scale": scale})
    if not agreed(arguments, quote.get("credits")):
        return needs_agreement(quote)
    dto = paid_request(
        base_url,
        token,
        "/image/upscale",
        {"image": data, "scale": scale},
        arguments.get("max_credits"),
        IMAGE_SYNC_TIMEOUT_SECONDS,
    )
    if dto.get("status") == "needs_agreement":
        return dto
    raw = dto.get("bodyBase64")
    if not dto.get("ok") or not isinstance(raw, str) or not raw:
        raise RuntimeError(upstream_error(dto, "The enlargement failed.") + NOT_RETRIED)
    model = str(quote.get("model") or "upscaler")
    artifact = save_artifact(
        base_url,
        token,
        {
            "base64": raw,
            "extension": extension_of(dto.get("contentType"), "png"),
            "generation": {"kind": "image", "model": model, "operation": "upscale", "scale": scale},
        },
    )
    result = completed("image", model, artifact)
    result["credits"] = quote.get("credits")
    return result


def make_speech(base_url: str, token: str, arguments: dict[str, Any]) -> dict[str, Any]:
    text = str(arguments.get("text") or "").strip()
    if not text:
        raise ValueError("text is required")
    model = str(arguments.get("model") or "").strip()
    query: dict[str, Any] = {"kind": "speech", "text": text}
    if model:
        query["model"] = model
    quote = priced(base_url, token, query)
    model = str(quote.get("model") or model)
    if not agreed(arguments, quote.get("credits")):
        return needs_agreement(quote)
    voice = str(arguments.get("voice") or "").strip()
    speed = arguments.get("speed")
    _, models = catalog(base_url, token)
    entry = next((m for m in models if m["id"] == model), {})
    if entry.get("type") == "music":
        # A voice of the music queue reads its prompt aloud (ADR-0076).
        if voice.startswith("cloned:"):
            raise ValueError("A cloned voice speaks only on the model it was made for, a tts model.")
        body: dict[str, Any] = {"model": model, "prompt": text}
        if voice:
            body["voice"] = voice
        if isinstance(speed, (int, float)) and not isinstance(speed, bool) and speed > 0:
            body["speed"] = speed
        dto = paid_request(
            base_url, token, music_paths(base_url, token)["queue"], body, arguments.get("max_credits")
        )
        if dto.get("status") == "needs_agreement":
            return dto
        if not dto.get("ok"):
            raise RuntimeError(upstream_error(dto, "The voice failed to queue.") + NOT_RETRIED)
        result = queued_result("speech", queue_id_of(dto.get("json") or {}), model)
        result["credits"] = quote.get("credits")
        return result
    request: dict[str, Any] = {
        "model": model,
        "input": text,
        "response_format": str(arguments.get("format") or "mp3"),
        "max_credits": arguments.get("max_credits"),
    }
    if voice:
        request["voice"] = voice
    if isinstance(speed, (int, float)) and not isinstance(speed, bool):
        request["speed"] = speed
    spoken = call_proxy(base_url, token, "/media/speech", request, SAVE_TIMEOUT_SECONDS)
    if spoken.get("status") != "completed":
        return spoken
    artifact = save_artifact(
        base_url,
        token,
        {
            "base64": spoken["base64"],
            "extension": spoken.get("extension") or "mp3",
            "generation": {"kind": "speech", "model": model, "prompt": text},
        },
    )
    result = completed("speech", model, artifact)
    result["credits"] = spoken.get("credits")
    return result


def transcribe_audio(base_url: str, token: str, arguments: dict[str, Any]) -> dict[str, Any]:
    data, extension = read_audio_source(base_url, token, str(arguments.get("file") or ""))
    request: dict[str, Any] = {"base64": data, "extension": extension}
    if agreed(arguments, None):
        request["max_credits"] = arguments["max_credits"]
    else:
        request["estimate_only"] = True
    language = str(arguments.get("language") or "").strip()
    if language:
        request["language"] = language
    answer = call_proxy(base_url, token, "/media/transcribe", request, SAVE_TIMEOUT_SECONDS)
    if answer.get("status") == "completed":
        return answer
    return needs_agreement(answer)


def completed(kind: str, model: str, artifact: dict[str, Any]) -> dict[str, Any]:
    return {
        "status": "completed",
        "kind": kind,
        "model": model,
        "file_path": artifact.get("path"),
        "file_name": artifact.get("fileName"),
        "note": "Saved into the user's Studio gallery.",
    }


# --- sources ------------------------------------------------------------------


def refuse_link(reference: str) -> None:
    lowered = reference.strip().lower()
    # A network share (\\server\share, //server/share) would make this
    # machine sign in to it: not the user's file, never read.
    if lowered.startswith(("\\\\", "//")):
        raise ValueError("Sources are files on this computer or gallery pictures, never network shares.")
    if lowered.startswith(("http://", "https://", "data:", "file:", "ftp:")):
        raise ValueError(
            "Sources are the user's own files or gallery pictures, never links: "
            "give an absolute path or a gallery file name."
        )


def read_source(base_url: str, token: str, reference: str, cap: int) -> tuple[bytes, str]:
    """The bytes of a source and its extension: a gallery file name is read
    by the app inside the gallery, an absolute path here (within what this
    session may read)."""
    reference = reference.strip()
    if not reference:
        raise ValueError("A source is required.")
    refuse_link(reference)
    if "/" not in reference and "\\" not in reference:
        answer = call_proxy(
            base_url, token, "/media/gallery", {"file_name": reference, "max_bytes": cap}, SAVE_TIMEOUT_SECONDS
        )
        data = base64.b64decode(str(answer.get("base64") or ""))
        extension = "." + str(answer.get("extension") or "")
    else:
        if not os.path.isabs(reference):
            raise ValueError("A source path must be absolute, or a gallery file name.")
        try:
            size = os.path.getsize(reference)
        except OSError as exc:
            raise ValueError(f"Could not read {reference}: {exc}")
        if size > cap:
            raise ValueError(f"{os.path.basename(reference)} is larger than {cap // (1024 * 1024)} MB.")
        with open(reference, "rb") as handle:
            data = handle.read()
        extension = os.path.splitext(reference)[1]
    if len(data) > cap:
        raise ValueError(f"That file is larger than {cap // (1024 * 1024)} MB.")
    if not data:
        raise ValueError("That file is empty.")
    return data, extension.lower()


def read_image_source(base_url: str, token: str, reference: str) -> tuple[str, str]:
    """A source picture as (base64, mime), checked before anything is spent."""
    data, extension = read_source(base_url, token, reference, MAX_SOURCE_IMAGE_BYTES)
    mime = IMAGE_EXTENSIONS.get(extension)
    if mime is None:
        raise ValueError("A source must be a PNG, JPEG or WebP picture.")
    size = image_size(data)
    if size is None:
        raise ValueError("That picture could not be read as PNG, JPEG or WebP.")
    if min(size) < MIN_SOURCE_SIDE:
        raise ValueError(
            f"That picture is {size[0]} x {size[1]} px; a source needs at least "
            f"{MIN_SOURCE_SIDE} px on each side."
        )
    return base64.b64encode(data).decode("ascii"), mime


def read_audio_source(base_url: str, token: str, reference: str) -> tuple[str, str]:
    data, extension = read_source(base_url, token, reference, MAX_AUDIO_BYTES)
    if extension not in AUDIO_EXTENSIONS:
        raise ValueError("The clip must be an MP3, M4A, WAV, FLAC, OGG, AAC or MP4 file.")
    return base64.b64encode(data).decode("ascii"), extension.lstrip(".")


def image_size(data: bytes) -> tuple[int, int] | None:
    """Width and height from a PNG, JPEG or WebP header, without decoding."""
    if data[:8] == b"\x89PNG\r\n\x1a\n" and len(data) >= 24:
        return struct.unpack(">II", data[16:24])
    if data[:2] == b"\xff\xd8":
        index = 2
        while index + 9 <= len(data):
            if data[index] != 0xFF:
                index += 1
                continue
            marker = data[index + 1]
            if marker in (0xD8, 0x01) or 0xD0 <= marker <= 0xD7 or marker == 0xFF:
                index += 1 if marker == 0xFF else 2
                continue
            length = struct.unpack(">H", data[index + 2 : index + 4])[0]
            if marker in (0xC0, 0xC1, 0xC2, 0xC3, 0xC5, 0xC6, 0xC7, 0xC9, 0xCA, 0xCB, 0xCD, 0xCE, 0xCF):
                height, width = struct.unpack(">HH", data[index + 5 : index + 9])
                return width, height
            index += 2 + length
        return None
    if data[:4] == b"RIFF" and data[8:12] == b"WEBP" and len(data) >= 30:
        chunk = data[12:16]
        if chunk == b"VP8 ":
            width = int.from_bytes(data[26:28], "little") & 0x3FFF
            height = int.from_bytes(data[28:30], "little") & 0x3FFF
            return width, height
        if chunk == b"VP8L":
            bits = int.from_bytes(data[21:25], "little")
            return (bits & 0x3FFF) + 1, ((bits >> 14) & 0x3FFF) + 1
        if chunk == b"VP8X":
            width = int.from_bytes(data[24:27], "little") + 1
            height = int.from_bytes(data[27:30], "little") + 1
            return width, height
    return None


# --- catalog ------------------------------------------------------------------


def catalog(base_url: str, token: str) -> tuple[str, list[dict[str, Any]]]:
    """The app's merged model catalog: backend availability enriched with
    Venice traits/constraints and per-model prices. This is the same data the
    Studio's model pickers run on."""
    now = time.monotonic()
    if _catalog_cache["models"] and now - _catalog_cache["at"] < CATALOG_TTL_SECONDS:
        return _catalog_cache["backend"], _catalog_cache["models"]

    payload = call_proxy(base_url, token, "/media/catalog", None, REQUEST_TIMEOUT_SECONDS)
    backend = str(payload.get("backend") or "carpe-diem")
    multiplier = payload.get("priceMultiplier")
    models: list[dict[str, Any]] = []
    for entry in payload.get("models") or []:
        if not isinstance(entry, dict):
            continue
        media_type = str(entry.get("mediaType") or "")
        model_id = str(entry.get("id") or "")
        if media_type not in MEDIA_TYPES or not model_id:
            continue
        model: dict[str, Any] = {"id": model_id, "type": media_type}
        if isinstance(entry.get("tier"), str):
            model["tier"] = entry["tier"]
        traits = [t for t in entry.get("traits") or [] if isinstance(t, str)]
        if traits:
            model["traits"] = traits
        cost = generation_cost(entry, multiplier)
        if cost is not None:
            model["approx_usd_per_generation"] = cost
        constraints = entry.get("constraints")
        if isinstance(constraints, dict):
            relayed = {
                key: constraints[key]
                for key in RELAYED_CONSTRAINT_KEYS
                if key in constraints
            }
            if relayed:
                model["constraints"] = relayed
        models.append(model)
    _catalog_cache.update({"at": now, "backend": backend, "models": models})
    return backend, models


def generation_cost(entry: dict[str, Any], multiplier: Any) -> float | None:
    """Approximate per-generation USD: the backend's flat credit price when
    published (1 credit = $0.01), else Venice's list price scaled by the
    backend's price multiplier."""
    credits = entry.get("costCredits")
    if isinstance(credits, (int, float)):
        return round(credits / 100.0, 4)
    pricing = entry.get("pricing")
    if isinstance(pricing, dict):
        usd = (pricing.get("generation") or {}).get("usd")
        if isinstance(usd, (int, float)):
            scale = multiplier if isinstance(multiplier, (int, float)) else 1.0
            return round(usd * scale, 4)
    return None


def default_model(base_url: str, token: str, media_type: str) -> str:
    _, models = catalog(base_url, token)
    candidates = [model for model in models if model["type"] == media_type]
    if not candidates:
        raise RuntimeError(f"No {media_type} model is available on this backend.")
    for candidate in candidates:
        if "default" in candidate.get("traits", ()):
            return candidate["id"]
    available = {candidate["id"] for candidate in candidates}
    for preferred in PREFERRED_DEFAULT_MODELS.get(media_type, ()):
        if preferred in available:
            return preferred
    for candidate in candidates:
        if candidate.get("tier") == "standard":
            return candidate["id"]
    return candidates[0]["id"]


def music_paths(base_url: str, token: str) -> dict[str, str]:
    # Music lives under /audio/music/* on Carpe Diem but /audio/* on Venice.
    backend, _ = catalog(base_url, token)
    if backend == "carpe-diem":
        return {"queue": "/audio/music/queue", "retrieve": "/audio/music/retrieve"}
    return {"queue": "/audio/queue", "retrieve": "/audio/retrieve"}


# --- proxy plumbing -----------------------------------------------------------


def proxy_request(
    base_url: str,
    token: str,
    method: str,
    path: str,
    body: dict[str, Any] | None,
    timeout: int = REQUEST_TIMEOUT_SECONDS,
) -> dict[str, Any]:
    """Forward `method path body` through the app's media proxy. Returns the
    proxy's response DTO: {status, ok, json?, bodyBase64?, contentType?}."""
    payload: dict[str, Any] = {"method": method, "path": path}
    if body is not None:
        payload["body"] = body
    return call_proxy(base_url, token, "/media/request", payload, timeout)


def save_artifact(
    base_url: str, token: str, payload: dict[str, Any]
) -> dict[str, Any]:
    """Ask the app to persist a generation ({base64|url, extension}) into the
    Studio gallery. Returns {path, fileName, bytes}."""
    return call_proxy(base_url, token, "/media/save", payload, SAVE_TIMEOUT_SECONDS)


def call_proxy(
    base_url: str, token: str, path: str, payload: dict[str, Any] | None, timeout: int
) -> dict[str, Any]:
    data = json.dumps(payload).encode("utf-8") if payload is not None else None
    request = urllib.request.Request(
        f"{base_url}{path}", data=data, method="POST" if data is not None else "GET"
    )
    if data is not None:
        request.add_header("Content-Type", "application/json")
    request.add_header("Authorization", f"Bearer {token}")
    try:
        with urllib.request.urlopen(request, timeout=timeout) as resp:
            body = resp.read().decode("utf-8")
    except urllib.error.HTTPError as exc:
        detail = exc.read().decode("utf-8", "replace")
        try:
            envelope = json.loads(detail) if detail else {}
        except json.JSONDecodeError:
            envelope = {}
        message = (
            (envelope.get("error") or {}).get("message")
            if isinstance(envelope.get("error"), dict)
            else None
        )
        raise RuntimeError(str(message or f"The June media proxy answered HTTP {exc.code}."))
    except urllib.error.URLError as exc:
        raise RuntimeError(f"Could not reach the June media proxy: {exc.reason}")

    try:
        return json.loads(body) if body else {}
    except json.JSONDecodeError:
        raise RuntimeError("The June media proxy returned an unreadable response.")


def make_document(base_url: str, token: str, arguments: dict[str, Any]) -> dict[str, Any]:
    """Asks the app to write the file into the gallery; the app answers with
    the file's path and the text to give the agent, block included."""
    result = call_proxy(base_url, token, "/media/document", arguments, REQUEST_TIMEOUT_SECONDS)
    reply = result.pop("reply", None)
    if isinstance(reply, str) and reply:
        path = result.get("path")
        result["_text"] = f"{reply}\n\nThe file is at {path}." if path else reply
    return result


# --- helpers ------------------------------------------------------------------


def is_heavy_image_model(model: str) -> bool:
    lowered = model.lower()
    return any(marker in lowered for marker in HEAVY_IMAGE_MODELS)


def wants_async_queue(dto: dict[str, Any]) -> bool:
    """A failed sync call the backend wants retried on its async queue."""
    if dto.get("status") in (409, 502):
        return True
    payload = dto.get("json")
    return isinstance(payload, dict) and payload.get("code") == "MODEL_REQUIRES_ASYNC"


def first_image(dto: dict[str, Any]) -> str:
    images = (dto.get("json") or {}).get("images") or []
    for image in images:
        if isinstance(image, str) and image.strip():
            return image
        if isinstance(image, dict):
            b64 = image.get("b64_json")
            if isinstance(b64, str) and b64.strip():
                return b64
    raise RuntimeError("The backend returned no image.")


def queue_id_of(payload: dict[str, Any]) -> str:
    queue_id = payload.get("queue_id") or payload.get("id")
    if not isinstance(queue_id, str) or not queue_id:
        raise RuntimeError("The backend did not return a job id.")
    return queue_id


def queued_result(kind: str, queue_id: str, model: str) -> dict[str, Any]:
    return {
        "status": "queued",
        "kind": kind,
        "queue_id": queue_id,
        "model": model,
        "note": (
            f"Rendering started. Call check_media with kind={kind}, this "
            "queue_id and this model after ~30-60 seconds; renders typically "
            "take one to five minutes."
        ),
    }


def upstream_error(dto: dict[str, Any], fallback: str) -> str:
    payload = dto.get("json")
    if isinstance(payload, dict):
        for field in ("error", "message", "detail"):
            value = payload.get(field)
            if isinstance(value, str) and value.strip():
                return f"{value} (HTTP {dto.get('status')})"
    return f"{fallback} (HTTP {dto.get('status')})"


def extension_of(content_type: Any, fallback: str) -> str:
    if isinstance(content_type, str):
        subtype = content_type.split(";")[0].strip().split("/")[-1].lower()
        if subtype == "jpeg":
            return "jpg"
        if subtype.isalnum() and 1 <= len(subtype) <= 5:
            return subtype
    return fallback


def local_image_data_uri(path: str) -> str:
    b64mod = base64

    mime_by_extension = {
        ".png": "image/png",
        ".jpg": "image/jpeg",
        ".jpeg": "image/jpeg",
        ".webp": "image/webp",
    }
    _, extension = os.path.splitext(path)
    mime = mime_by_extension.get(extension.lower())
    if mime is None:
        raise ValueError(
            "image_path must point to a .png, .jpg, .jpeg, or .webp file."
        )
    try:
        size = os.path.getsize(path)
    except OSError as exc:
        raise ValueError(f"Could not read image_path: {exc}")
    if size > MAX_REFERENCE_IMAGE_BYTES:
        raise ValueError(
            "That reference image is too large to send through the media "
            "proxy (2 MB max). Use a smaller image."
        )
    with open(path, "rb") as handle:
        encoded = b64mod.b64encode(handle.read()).decode("ascii")
    return f"data:{mime};base64,{encoded}"


def response(request_id: Any, result: dict[str, Any]) -> dict[str, Any]:
    return {"jsonrpc": "2.0", "id": request_id, "result": result}


def error_response(request_id: Any, code: int, message: str) -> dict[str, Any]:
    return {"jsonrpc": "2.0", "id": request_id, "error": {"code": code, "message": message}}


if __name__ == "__main__":
    main()
