//! What one relayed request cost, read from the answer as it passes
//! (ADR-0128). Pure: no network, no clock, so every rule here is a test.
//!
//! A streamed answer carries its usage in two frames: `message_start` (the
//! upstream may leave it at zero: Carpe Diem does, measured 2026-11-14) and
//! `message_delta`, whose usage is cumulative. Each field is the larger of
//! the two. An answer is metered only when it said it was over
//! (`message_stop`), carried no error frame, reported its output and some
//! input: anything else is counted at the request's ceiling, the most it
//! could have cost.

use crate::sse_lines::{data_frame, SseLines};

/// The longest SSE line kept whole: a usage frame is a few hundred bytes.
const MAX_LINE_BYTES: usize = 64 * 1024;
/// The largest non-streamed answer whose usage is read; a larger one is
/// relayed all the same and counted at its ceiling.
pub(crate) const MAX_JSON_ANSWER: usize = 8 * 1024 * 1024;
/// Tokens the operator may add to a prompt on its own (its system prompt:
/// 1 767 input tokens for "Say hi.", measured 2026-11-14), on top of the
/// request's bytes, in the ceiling.
pub(crate) const OPERATOR_PROMPT_ALLOWANCE: u64 = 8 * 1024;
/// Characters per token, for the running estimate that decides a cut: the
/// runtime's rough rule, as the run guards use it.
pub(crate) const CHARS_PER_TOKEN: u64 = crate::code::guard::CHARS_PER_TOKEN;
/// Without a published cache write price, a cache write is counted at this
/// multiple of the input price (Anthropic's own surcharge): more than any
/// price the operator lists for a model without one.
pub(crate) const CACHE_WRITE_FALLBACK: f64 = 1.25;
/// A one-hour cache write costs this multiple of the input price
/// (Anthropic's rate; the operator's table carries none).
pub(crate) const LONG_CACHE_WRITE: f64 = 2.0;
/// Output tokens an answer may report beyond its `max_tokens`: Carpe Diem
/// reported 16 for a `max_tokens` of 5 (2026-11-14), so the ceiling allows
/// for it.
pub(crate) const OUTPUT_ALLOWANCE: u64 = 1024;

/// A model's prices, USD per million tokens, from the operator's table.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rates {
    pub input: f64,
    pub output: f64,
    pub cache_read: Option<f64>,
    pub cache_write: Option<f64>,
}

impl Rates {
    /// A cache read without a published price costs what a fresh token does.
    #[must_use]
    pub fn cache_read_rate(&self) -> f64 {
        self.cache_read.unwrap_or(self.input)
    }

    /// A cache write without a published price costs the surcharged input.
    #[must_use]
    pub fn cache_write_rate(&self) -> f64 {
        self.cache_write
            .unwrap_or(self.input * CACHE_WRITE_FALLBACK)
    }

    /// A one-hour cache write.
    #[must_use]
    pub fn long_write_rate(&self) -> f64 {
        self.cache_write_rate().max(self.input * LONG_CACHE_WRITE)
    }

    /// The dearest way one input token can be billed; with the one-hour
    /// cache asked for (`long_cache`), its writes included.
    #[must_use]
    pub fn dearest_input(&self, long_cache: bool) -> f64 {
        let dearest = self
            .input
            .max(self.cache_read_rate())
            .max(self.cache_write_rate());
        if long_cache {
            dearest.max(self.long_write_rate())
        } else {
            dearest
        }
    }

    /// Field by field, the dearer of two price lines for one model (two rows
    /// of the table, or a price that changed during a run).
    #[must_use]
    pub fn dearer(self, other: Self) -> Self {
        let either = |a: Option<f64>, b: Option<f64>, a_rate: f64, b_rate: f64| {
            (a.is_some() || b.is_some()).then(|| a_rate.max(b_rate))
        };
        Self {
            input: self.input.max(other.input),
            output: self.output.max(other.output),
            cache_read: either(
                self.cache_read,
                other.cache_read,
                self.cache_read_rate(),
                other.cache_read_rate(),
            ),
            cache_write: either(
                self.cache_write,
                other.cache_write,
                self.cache_write_rate(),
                other.cache_write_rate(),
            ),
        }
    }

    /// What `usage` costs, in dollars.
    #[must_use]
    #[allow(
        clippy::cast_precision_loss,
        reason = "token counts are far below 2^52"
    )]
    pub fn cost_usd(&self, usage: Usage) -> f64 {
        (usage.input as f64 * self.input
            + usage.cache_read as f64 * self.cache_read_rate()
            + usage.cache_creation as f64 * self.cache_write_rate()
            + usage.cache_creation_1h.min(usage.cache_creation) as f64
                * (self.long_write_rate() - self.cache_write_rate()).max(0.0)
            + usage.output as f64 * self.output)
            / 1_000_000.0
    }

    /// The most a request of `request_bytes` (its relayed body, reduced to
    /// the closed list) asking for at most `max_tokens` can cost: every
    /// byte a token at the dearest input price, plus what the operator may
    /// add, plus `max_tokens` and the output allowance. A maximum only
    /// because the body can carry nothing billed outside tokens
    /// (`body::filter`).
    #[must_use]
    #[allow(
        clippy::cast_precision_loss,
        reason = "byte and token counts are far below 2^52"
    )]
    pub fn ceiling_usd(&self, request_bytes: u64, max_tokens: u64, long_cache: bool) -> f64 {
        let input = request_bytes.saturating_add(OPERATOR_PROMPT_ALLOWANCE);
        let output = max_tokens.saturating_add(OUTPUT_ALLOWANCE);
        (input as f64 * self.dearest_input(long_cache) + output as f64 * self.output) / 1_000_000.0
    }
}

/// One answer's token counts, as Anthropic names them: `input` excludes the
/// cache's reads and writes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_creation: u64,
    /// Of the cache writes, those asked for an hour.
    pub cache_creation_1h: u64,
}

impl Usage {
    /// Every input token, read from the cache or not.
    #[must_use]
    pub fn all_input(&self) -> u64 {
        self.input
            .saturating_add(self.cache_read)
            .saturating_add(self.cache_creation)
    }

    fn max(self, other: Self) -> Self {
        Self {
            input: self.input.max(other.input),
            output: self.output.max(other.output),
            cache_read: self.cache_read.max(other.cache_read),
            cache_creation: self.cache_creation.max(other.cache_creation),
            cache_creation_1h: self.cache_creation_1h.max(other.cache_creation_1h),
        }
    }
}

/// How an answer's cost is known once it ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Its own usage, complete.
    Metered(Usage),
    /// Not known: counted at the ceiling.
    Unmetered(Unmetered),
}

/// Why an answer's usage could not be trusted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unmetered {
    /// The stream ended before it said it was over.
    Cut,
    /// It said it was over, with no usage, or an unreadable one.
    NoUsage,
    /// It carried an error frame.
    Error,
    /// A non-streamed answer too large, or not JSON.
    Unreadable,
    /// A usage beyond what the model can do (its context, its output), or
    /// an operator cost beyond any it could bill: not believed.
    Absurd,
    /// The operator's cost header was there and unreadable.
    CostUnreadable,
}

impl Unmetered {
    /// A word for the log line.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cut => "cut",
            Self::NoUsage => "no usage",
            Self::Error => "error frame",
            Self::Unreadable => "unreadable",
            Self::Absurd => "absurd usage",
            Self::CostUnreadable => "unreadable cost header",
        }
    }
}

/// Reads one answer's usage as its bytes pass, never holding a stream.
#[derive(Debug)]
pub struct Meter {
    streamed: bool,
    lines: SseLines,
    start: Option<Usage>,
    delta: Option<Usage>,
    /// A `message_delta` usage without a readable `output_tokens`.
    malformed: bool,
    stopped: bool,
    errored: bool,
    /// Characters of generated text, thinking and tool input so far: the
    /// running estimate's output.
    generated_chars: u64,
    /// The input `message_start` reported, if it reported any.
    start_input: u64,
    /// A non-streamed answer, kept up to [`MAX_JSON_ANSWER`].
    json: Vec<u8>,
    json_overflow: bool,
    /// Bytes of the line being read, and how many of them, the line being
    /// too long to be read, were counted as generated.
    line_bytes: u64,
    long_counted: u64,
}

impl Meter {
    /// A meter for an answer that is an event stream (`streamed`) or JSON.
    #[must_use]
    pub fn new(streamed: bool) -> Self {
        Self {
            streamed,
            lines: SseLines::bounded(MAX_LINE_BYTES),
            start: None,
            delta: None,
            malformed: false,
            stopped: false,
            errored: false,
            generated_chars: 0,
            start_input: 0,
            json: Vec::new(),
            json_overflow: false,
            line_bytes: 0,
            long_counted: 0,
        }
    }

    /// One chunk of the answer, as it passes.
    pub fn feed(&mut self, chunk: &[u8]) {
        if !self.streamed {
            if self.json.len().saturating_add(chunk.len()) > MAX_JSON_ANSWER {
                self.json_overflow = true;
                self.json = Vec::new();
            } else if !self.json_overflow {
                self.json.extend_from_slice(chunk);
            }
            return;
        }
        self.count_long_lines(chunk);
        for line in self.lines.push(chunk) {
            self.scan(&line);
        }
    }

    /// A line longer than the splitter keeps (a huge tool input delta) is
    /// dropped by it unread: its bytes count as generated characters, all
    /// of them, from the moment it is known to be too long, so the running
    /// estimate never loses them.
    fn count_long_lines(&mut self, chunk: &[u8]) {
        let mut segments = chunk.split(|byte| *byte == b'\n').peekable();
        while let Some(segment) = segments.next() {
            self.line_bytes = self
                .line_bytes
                .saturating_add(u64::try_from(segment.len()).unwrap_or(u64::MAX));
            if self.line_bytes > MAX_LINE_BYTES as u64 {
                self.generated_chars = self
                    .generated_chars
                    .saturating_add(self.line_bytes - self.long_counted);
                self.long_counted = self.line_bytes;
            }
            // A newline followed this segment: the next one starts a line.
            if segments.peek().is_some() {
                self.line_bytes = 0;
                self.long_counted = 0;
            }
        }
    }

    fn scan(&mut self, line: &str) {
        let trimmed = line.trim();
        if trimmed == "event: error" {
            self.errored = true;
            return;
        }
        let Some(frame) = data_frame(line) else {
            return;
        };
        match frame.get("type").and_then(serde_json::Value::as_str) {
            Some("message_start") => {
                let usage = frame.pointer("/message/usage").and_then(read_usage);
                if let Some(usage) = usage {
                    self.start_input = usage.all_input();
                    self.start = Some(self.start.map_or(usage, |seen| seen.max(usage)));
                }
            }
            Some("message_delta") => match frame.get("usage") {
                Some(usage) => match read_usage(usage) {
                    Some(read) if has_output(usage) => {
                        self.delta = Some(self.delta.map_or(read, |seen| seen.max(read)));
                    }
                    _ => self.malformed = true,
                },
                None => self.malformed = true,
            },
            Some("content_block_delta") => {
                let delta = frame.get("delta");
                let chars = ["text", "thinking", "partial_json"]
                    .iter()
                    .filter_map(|key| delta.and_then(|d| d.get(*key)))
                    .filter_map(serde_json::Value::as_str)
                    .map(str::len)
                    .sum::<usize>();
                self.generated_chars = self
                    .generated_chars
                    .saturating_add(u64::try_from(chars).unwrap_or(u64::MAX));
            }
            Some("message_stop") => self.stopped = true,
            Some("error") => self.errored = true,
            _ => {}
        }
    }

    /// Whether the answer said it was over (`message_stop`).
    #[must_use]
    pub fn stopped(&self) -> bool {
        self.stopped
    }

    /// The usage the answer announced so far, if a readable one came
    /// (`message_delta`), and no error frame.
    #[must_use]
    pub fn announced(&self) -> Option<Usage> {
        if self.errored || self.malformed {
            return None;
        }
        let delta = self.delta?;
        Some(self.start.map_or(delta, |start| start.max(delta)))
    }

    /// The tokens this answer has cost so far, estimated: the input
    /// `message_start` reported, or the request's bytes over
    /// [`CHARS_PER_TOKEN`]; the output from the characters generated.
    #[must_use]
    pub fn running(&self, request_bytes: u64) -> Usage {
        let input = if self.start_input > 0 {
            self.start_input
        } else {
            request_bytes.div_ceil(CHARS_PER_TOKEN)
        };
        let reported = self.delta.map_or(0, |usage| usage.output);
        Usage {
            input,
            output: reported.max(self.generated_chars.div_ceil(CHARS_PER_TOKEN)),
            cache_read: 0,
            cache_creation: 0,
            cache_creation_1h: 0,
        }
    }

    /// How the answer's cost is known, once it ended.
    #[must_use]
    pub fn outcome(mut self) -> Outcome {
        if !self.streamed {
            return self.json_outcome();
        }
        if let Some(line) = self.lines.finish() {
            self.scan(&line);
        }
        if self.errored {
            return Outcome::Unmetered(Unmetered::Error);
        }
        if !self.stopped {
            return Outcome::Unmetered(Unmetered::Cut);
        }
        let Some(delta) = self.delta.filter(|_| !self.malformed) else {
            return Outcome::Unmetered(Unmetered::NoUsage);
        };
        let usage = self.start.map_or(delta, |start| start.max(delta));
        if usage.all_input() == 0 {
            return Outcome::Unmetered(Unmetered::NoUsage);
        }
        Outcome::Metered(usage)
    }

    fn json_outcome(&self) -> Outcome {
        if self.json_overflow {
            return Outcome::Unmetered(Unmetered::Unreadable);
        }
        let Ok(answer) = serde_json::from_slice::<serde_json::Value>(&self.json) else {
            return Outcome::Unmetered(Unmetered::Unreadable);
        };
        if answer.get("type").and_then(serde_json::Value::as_str) == Some("error") {
            return Outcome::Unmetered(Unmetered::Error);
        }
        let Some(usage) = answer.get("usage").filter(|usage| has_output(usage)) else {
            return Outcome::Unmetered(Unmetered::NoUsage);
        };
        match read_usage(usage) {
            Some(usage) if usage.all_input() > 0 => Outcome::Metered(usage),
            _ => Outcome::Unmetered(Unmetered::NoUsage),
        }
    }
}

fn has_output(usage: &serde_json::Value) -> bool {
    usage
        .get("output_tokens")
        .is_some_and(serde_json::Value::is_u64)
}

/// A usage object's counts; `None` when a count is there and not a whole
/// number (a count that is absent is zero, as Anthropic omits them).
fn read_usage(usage: &serde_json::Value) -> Option<Usage> {
    let field = |name: &str| -> Option<u64> {
        match usage.get(name) {
            None | Some(serde_json::Value::Null) => Some(0),
            Some(value) => value.as_u64(),
        }
    };
    let cache_creation = field("cache_creation_input_tokens")?;
    let one_hour = match usage.pointer("/cache_creation/ephemeral_1h_input_tokens") {
        None | Some(serde_json::Value::Null) => 0,
        Some(value) => value.as_u64()?,
    };
    Some(Usage {
        input: field("input_tokens")?,
        output: field("output_tokens")?,
        cache_read: field("cache_read_input_tokens")?,
        cache_creation,
        cache_creation_1h: one_hour.min(cache_creation),
    })
}
