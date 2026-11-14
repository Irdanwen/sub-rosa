//! The one cut of a value into its pieces, each labelled with its position
//! ([`PieceKind`]), and the one decision on a piece ([`keeps`]) (lot C3.5,
//! fifteenth pass, ADR-0126 addendum of 2026-11-13).
//!
//! - The cut sees the value alone: [`value_pieces`] takes no name and no
//!   class, so no name can change where a value is cut.
//! - The decision takes a class and a piece: `neutral(piece)` depends on
//!   the piece alone, and every class keeps it and more
//!   (`neutral || extra`), except a published name, which keeps a part of
//!   it (`neutral && marker`). That is the invariant of monotony, by
//!   construction.
//! - The positions are a closed list, the enum, and [`PieceKind::ALL`] is
//!   written by the same macro: a position cannot be added without being
//!   listed, and the property's generator matches on every one of them
//!   without a wildcard.

use super::*;

macro_rules! piece_kinds {
    ($($(#[$doc:meta])* $variant:ident,)*) => {
        /// Where a piece sits in a value: a closed list of positions.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub(crate) enum PieceKind {
            $($(#[$doc])* $variant,)*
        }

        #[cfg(test)]
        impl PieceKind {
            /// Every position, written by the same macro as the enum: none
            /// can be left out. The property and the coverage test read it.
            pub(crate) const ALL: &'static [PieceKind] = &[$(PieceKind::$variant,)*];
        }
    };
}

piece_kinds! {
    /// A field's value whole.
    Whole,
    /// A line of a value over several lines, or its lines joined.
    Line,
    /// A piece of a value cut on blanks.
    Blank,
    /// A recovery phrase, as written and in its canonical form.
    Phrase,
    /// An address's user.
    User,
    /// An address's password (`user:pass@`), or each reading's in doubt.
    Password,
    /// An address's host and port: never kept.
    Host,
    /// An address's path, query and fragment whole.
    Tail,
    /// A segment of an address's path.
    PathSegment,
    /// A `;` parameter of an address's path: its value, or the parameter
    /// whole when it has no `=`.
    PathParam,
    /// A query parameter's value.
    QueryValue,
    /// A query part without a key, or padded (`?<base64>==`), whole.
    QueryPart,
    /// A fragment parameter's value.
    FragmentValue,
    /// A fragment part without a key, or padded, whole.
    FragmentPart,
    /// The key of a parameter (`?<token>=1`).
    ParamKey,
    /// An address whose reading is in doubt, whole.
    UrlWhole,
    /// The key of a `k=v` pair outside an address.
    PairKey,
    /// The value of a `k=v` pair outside an address (a connection string).
    PairValue,
    /// The value of an inline map's entry (`{ k = v }`).
    MapEntry,
    /// The value of a JSON object's field inside a value.
    JsonField,
    /// A value past a bound of nesting, whole.
    BoundWhole,
    /// A token of a value past a bound, by the flat scan.
    BoundToken,
    /// A database's token past what a record glues in front of it (D11-2,
    /// D15-4): a suffix past an email or a header's bytes.
    Glued,
}

/// One piece of a value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Piece {
    pub(crate) kind: PieceKind,
    pub(crate) text: String,
    /// The name it sits under inside the value: a parameter's key, or the
    /// key of the pair, map entry or JSON field it is the value of.
    pub(crate) key: Option<String>,
    /// The inner field it belongs to (a pair's, a map's or a JSON field's
    /// key): its class is that name's.
    pub(crate) owner: Option<String>,
    /// Read inside a PEM private key.
    pub(crate) pem: bool,
    /// Its owner is no name's characters (`aws/secret_key`, `db:password`):
    /// judged under the stricter of the outer name's class and the owner's
    /// words', never less than a clean key (D15-6).
    pub(crate) rough: bool,
}

/// Where the cut is: how deep, in which inner field, inside a PEM.
#[derive(Clone, Default)]
struct Ctx {
    depth: usize,
    owner: Option<String>,
    pem: bool,
    rough: bool,
}

impl Ctx {
    fn deeper(&self) -> Ctx {
        Ctx {
            depth: self.depth + 1,
            ..self.clone()
        }
    }

    fn field(&self, key: &str) -> Ctx {
        Ctx {
            depth: self.depth + 1,
            owner: Some(key.to_string()),
            pem: false,
            rough: false,
        }
    }

    /// An inner field of a pair or a map, its key kept whatever its
    /// characters: a key that is no name is `rough` (D15-6).
    fn entry(&self, key: &str) -> Ctx {
        Ctx {
            rough: !key_name(key),
            ..self.field(key)
        }
    }
}

/// The one cut of a value into its pieces (D12-3, pass 15). It takes the
/// value alone: no name, no class.
#[must_use]
pub(crate) fn value_pieces(value: &str) -> Vec<Piece> {
    let mut out = Vec::new();
    cut_value(value, &Ctx::default(), PieceKind::Whole, None, &mut out);
    out
}

fn push(out: &mut Vec<Piece>, kind: PieceKind, text: &str, key: Option<&str>, ctx: &Ctx) {
    if !text.is_empty() {
        out.push(Piece {
            kind,
            text: text.to_string(),
            key: key.map(str::to_string),
            owner: ctx.owner.clone(),
            pem: ctx.pem,
            rough: ctx.rough,
        });
    }
}

/// A value, read as its form says (`whole` is the position of the value
/// itself). Past [`MAX_KEEP_DEPTH`] nested readings, the value whole and
/// its tokens alone (D12-1, D13-3).
fn cut_value(value: &str, ctx: &Ctx, whole: PieceKind, key: Option<&str>, out: &mut Vec<Piece>) {
    if ctx.depth >= MAX_KEEP_DEPTH {
        push(out, PieceKind::BoundWhole, value.trim(), key, ctx);
        flat_tokens(value, ctx, out);
        return;
    }
    let value = unquoted(value.trim());
    // A recovery phrase (BIP39), as written and canonical (D7-3, D8-3). A
    // JSON is read on as well: its keys can be BIP39's words and make the
    // whole one phrase longer, and a field's phrase must stay a piece of
    // its own (D15-2).
    if let Some(canonical) = bip39_phrase(value) {
        push(out, PieceKind::Phrase, value, key, ctx);
        push(out, PieceKind::Phrase, &canonical, key, ctx);
        if !json_like(value) {
            return;
        }
    }
    let ctx = &Ctx {
        pem: ctx.pem || private_key_pem(value),
        ..ctx.clone()
    };
    if value.contains('\n') {
        for line in value.lines() {
            let line = line.trim();
            if !(line.starts_with("-----") && line.ends_with("-----")) {
                cut_value(line, &ctx.deeper(), PieceKind::Line, key, out);
            }
        }
        let joined: String = value
            .lines()
            .filter(|line| !line.trim().starts_with("-----"))
            .collect::<String>()
            .split_whitespace()
            .collect();
        cut_value(&joined, &ctx.deeper(), PieceKind::Line, key, out);
        return;
    }
    if address(value) {
        cut_address(value, ctx, out);
        return;
    }
    // A JSON object or array inside a value (D14-1): field by field. Its
    // `"key": "value"` pairs are also read flat, every duplicate kept, past
    // the bound too; and when it does not parse (truncated, a trailing
    // comma, escaped twice, deeper than the parser goes), the flat scan
    // as well: it fails closed (D15-1). A JSON that parses is not read as
    // a map or as pairs too: its `=` sit inside its strings, and the text
    // before one is no key (D15-2).
    let json = json_like(value)
        .then(|| {
            (value.ends_with('}') || value.ends_with(']'))
                .then(|| serde_json::from_str::<serde_json::Value>(value).ok())
                .flatten()
        })
        .flatten();
    if json.is_none() {
        // An inline map (`{ password = "x", user = "y" }`, HCL or TOML): its
        // inner text cut on `,`, `;` and line breaks, each `k=v` an entry.
        if let Some(inner) = value
            .strip_prefix('{')
            .and_then(|rest| rest.strip_suffix('}'))
        {
            for pair in inner.split([',', ';', '\n']) {
                if let Some((name, field)) = pair.split_once('=') {
                    let name = unquoted(name.trim());
                    cut_value(
                        unquoted(field.trim()),
                        &ctx.entry(name),
                        PieceKind::MapEntry,
                        Some(name),
                        out,
                    );
                }
            }
        } else if let Some(pairs) = pairs(value) {
            // `k=v` pairs joined by `;` or `&`, one alone included (a
            // connection string): each key a piece, each value an inner
            // field's, its key kept whatever its characters (D15-6). Not
            // inside a map, which the map's reading cuts already: one
            // reading a level keeps the nesting linear.
            for (name, field) in pairs {
                push(out, PieceKind::PairKey, name, None, ctx);
                cut_value(
                    field,
                    &ctx.entry(name),
                    PieceKind::PairValue,
                    Some(name),
                    out,
                );
            }
        }
    }
    if json_like(value) {
        match json {
            Some(json) => cut_json(&json, ctx, out),
            None => flat_tokens(value, ctx, out),
        }
        tolerant_fields(value, ctx, out);
    }
    push(out, whole, value, key, ctx);
    if value.contains(char::is_whitespace) {
        for piece in value.split_whitespace() {
            if address(piece) {
                cut_address(piece, ctx, out);
            } else {
                push(out, PieceKind::Blank, piece, key, ctx);
            }
        }
    }
}

/// A JSON object or array inside a value: each string field read as an
/// inner field of its own key; nested objects one level deeper.
fn cut_json(json: &serde_json::Value, ctx: &Ctx, out: &mut Vec<Piece>) {
    let inner = |name: Option<&str>| match name {
        Some(name) => ctx.field(name),
        None => ctx.deeper(),
    };
    let field = |name: Option<&str>, value: &serde_json::Value, out: &mut Vec<Piece>| {
        let ctx = inner(name);
        match value {
            serde_json::Value::String(text) => {
                cut_value(text, &ctx, PieceKind::JsonField, name, out)
            }
            serde_json::Value::Object(_) | serde_json::Value::Array(_) => {
                if ctx.depth >= MAX_KEEP_DEPTH {
                    let text = value.to_string();
                    push(out, PieceKind::BoundWhole, &text, name, &ctx);
                    flat_tokens(&text, &ctx, out);
                } else {
                    cut_json(value, &ctx, out);
                }
            }
            serde_json::Value::Number(number) => {
                cut_value(&number.to_string(), &ctx, PieceKind::JsonField, name, out);
            }
            _ => {}
        }
    };
    match json {
        serde_json::Value::Object(fields) => {
            for (name, value) in fields {
                field(Some(name), value, out);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                field(None, item, out);
            }
        }
        _ => {}
    }
}

/// The `"key": "value"` pairs of a text that looks like JSON, read by a
/// flat automaton (D15-1): no recursion and no parser, so a truncated
/// text, a trailing comma, a duplicate key or a depth past any bound is
/// read the same. Each string after a key is that key's field; a number
/// too; a string after none is a field without a key. A text escaped once
/// more (`{\"password\": ...}`) is read again unescaped, twice at most.
/// Linear: three passes at most over the text.
fn tolerant_fields(text: &str, ctx: &Ctx, out: &mut Vec<Piece>) {
    let mut current = text.to_string();
    for pass in 0..3 {
        if pass > 0 {
            if !current.contains("\\\"") {
                break;
            }
            current = unescaped_once(string_content(&current));
        }
        read_pairs(&current, ctx, out);
    }
}

/// A value that looks like JSON: an object or an array, also when written
/// as a JSON string or escaped (`"{\"k\": ...}"`, `\"{...`).
fn json_like(value: &str) -> bool {
    value
        .trim_start_matches(['\\', '"'])
        .starts_with(['{', '['])
}

/// The content of a JSON string written whole (`"..."`), the text
/// otherwise.
fn string_content(text: &str) -> &str {
    let text = text.trim();
    text.strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .unwrap_or(text)
}

/// A key of a name's characters, spaces included (`Data Source`); any
/// other key is `rough` (D15-6).
pub(crate) fn key_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || "_-. ".contains(c))
}

/// One flat pass of [`tolerant_fields`].
fn read_pairs(text: &str, ctx: &Ctx, out: &mut Vec<Piece>) {
    let field = |key: Option<&str>, value: &str, out: &mut Vec<Piece>| {
        let ctx = key.map_or_else(|| ctx.deeper(), |key| ctx.field(key));
        push(out, PieceKind::JsonField, value, key, &ctx);
    };
    let mut chars = text.char_indices().peekable();
    // The last string read, its role not known yet; the key awaiting its
    // value.
    let mut pending: Option<String> = None;
    let mut key: Option<String> = None;
    while let Some((at, c)) = chars.next() {
        match c {
            '"' => {
                let mut string = String::new();
                while let Some((_, c)) = chars.next() {
                    match c {
                        '"' => break,
                        '\\' => match chars.next() {
                            Some((_, 'n')) => string.push('\n'),
                            Some((_, 't')) => string.push('\t'),
                            Some((_, 'r')) => string.push('\r'),
                            Some((_, 'u')) => string.push_str("\\u"),
                            Some((_, other)) => string.push(other),
                            None => {}
                        },
                        other => string.push(other),
                    }
                }
                if let Some(key) = key.take() {
                    field(Some(&key), &string, out);
                } else if let Some(before) = pending.replace(string) {
                    field(None, &before, out);
                }
            }
            ':' => {
                if let Some(name) = pending.take() {
                    key = Some(name);
                }
            }
            c if c.is_ascii_digit() || c == '-' => {
                let mut end = at + c.len_utf8();
                while let Some(&(next, c)) = chars.peek() {
                    if !(c.is_ascii_alphanumeric() || "+-.".contains(c)) {
                        break;
                    }
                    end = next + c.len_utf8();
                    chars.next();
                }
                if let Some(key) = key.take() {
                    field(Some(&key), &text[at..end], out);
                }
            }
            c if c.is_whitespace() => {}
            _ => {
                if let Some(before) = pending.take() {
                    field(None, &before, out);
                }
                key = None;
            }
        }
    }
    if let Some(before) = pending {
        field(None, &before, out);
    }
}

/// A text with one level of JSON string escapes undone (`\"` to `"`,
/// `\\` to `\`).
fn unescaped_once(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some(next @ ('"' | '\\' | '/')) => out.push(next),
                Some(next) => {
                    out.push('\\');
                    out.push(next);
                }
                None => out.push('\\'),
            },
            other => out.push(other),
        }
    }
    out
}

/// The suffixes of a database's token past what a record glues in front of
/// it ([`glued_cuts`]), each a [`PieceKind::Glued`] piece judged by the one
/// decision (D15-4).
#[must_use]
pub(crate) fn glued_pieces(token: &str) -> Vec<Piece> {
    let mut out = Vec::new();
    for at in glued_cuts(token) {
        push(
            &mut out,
            PieceKind::Glued,
            &token[at..],
            None,
            &Ctx::default(),
        );
    }
    out
}

/// An address, cut once ([`url_pieces_into`]); nested too deep, the value
/// whole and its tokens alone (D12-1, D13-3).
fn cut_address(value: &str, ctx: &Ctx, out: &mut Vec<Piece>) {
    let start = out.len();
    if !url_pieces_into(value, 1, ctx, out) {
        out.truncate(start);
        push(out, PieceKind::BoundWhole, value, None, ctx);
        flat_tokens(value, ctx, out);
    }
}

/// The one cut of an address into its pieces (D12-3, D13-1, D14-2), the
/// same under every name; `false` when it holds addresses nested deeper
/// than [`MAX_NESTED_ADDRESSES`]. The cost is linear in the value: each
/// level is read once, and at most two are.
///
/// - The authority ends at the first `/ ? # ;`; its userinfo ends at its
///   last `@`, and gives a user and a password; the host is a piece never
///   kept.
/// - Without an `@` there, a later `@` after a `:` of the authority (a
///   password written with a `/` or a `#`, or an `@` in the path after a
///   port) is a doubt (D11-3, D12-5): the address whole is a piece, each
///   such reading's password is one, and the path is read as if there were
///   no user, so that a token in it stands alone.
/// - The path's `;` parameters are read both ways, their union: up to the
///   next `/` (a URI's) and up to the next `;` (a JDBC string's), and each
///   segment of the path stands alone too (D13-1).
/// - A segment of the path is never a `k=v`; the query and the fragment are
///   cut on `&` and `;`. A part's key is a piece too, and a part whose value
///   is empty or only `=` (`?<base64>==`) is a piece whole (D14-2).
/// - An address in a parameter's value (decoded) is read too, one level.
fn url_pieces_into(value: &str, level: usize, ctx: &Ctx, out: &mut Vec<Piece>) -> bool {
    let Some((_, rest)) = value.split_once("://") else {
        return true;
    };
    let end = rest.find(['/', '?', '#', ';']).unwrap_or(rest.len());
    let after = match rest[..end].rfind('@') {
        Some(at) => {
            let info = &rest[..at];
            let (user, password) = match info.split_once(':') {
                Some((user, password)) => (user, Some(password)),
                None => (info, None),
            };
            push(out, PieceKind::User, user, None, ctx);
            if let Some(password) = password {
                push(out, PieceKind::Password, password, None, ctx);
            }
            &rest[at + 1..]
        }
        None => {
            let colon = rest[..end].find(':');
            let doubts: Vec<&str> = rest
                .char_indices()
                .filter(|(at, c)| *c == '@' && *at > end && colon.is_some())
                .map(|(at, _)| &rest[..at])
                .collect();
            if !doubts.is_empty() {
                push(out, PieceKind::UrlWhole, value, None, ctx);
                for info in doubts {
                    if let Some((_, password)) = info.split_once(':') {
                        push(out, PieceKind::Password, password, None, ctx);
                    }
                }
            }
            rest
        }
    };
    let host_end = after.find(['/', '?', '#', ';']).unwrap_or(after.len());
    push(out, PieceKind::Host, &after[..host_end], None, ctx);
    let tail = &after[host_end..];
    if tail != "/" {
        push(out, PieceKind::Tail, tail, None, ctx);
    }
    let (before_fragment, fragment) = tail.split_once('#').unwrap_or((tail, ""));
    let (path, query) = before_fragment
        .split_once('?')
        .unwrap_or((before_fragment, ""));
    // Both readings of the path's `;` parameters (D13-1).
    let mut path_parameters = Vec::new();
    for segment in path.split('/') {
        let mut parts = segment.split(';');
        if let Some(head) = parts.next() {
            push(out, PieceKind::PathSegment, head, None, ctx);
        }
        path_parameters.extend(parts);
    }
    let jdbc_parameters = path.split_once(';').map_or("", |(_, rest)| rest);
    let parts = path_parameters
        .into_iter()
        .chain(jdbc_parameters.split(';'))
        .map(|part| (part, PieceKind::PathParam, PieceKind::PathParam))
        .chain(
            query
                .split(['&', ';'])
                .map(|part| (part, PieceKind::QueryValue, PieceKind::QueryPart)),
        )
        .chain(
            fragment
                .split(['&', ';'])
                .map(|part| (part, PieceKind::FragmentValue, PieceKind::FragmentPart)),
        )
        .filter(|(part, _, _)| !part.is_empty());
    for (part, value_kind, part_kind) in parts {
        match part.split_once('=') {
            Some((key, field)) => {
                let inner = percent_decoded(field);
                if address(&inner) {
                    if level >= MAX_NESTED_ADDRESSES {
                        return false;
                    }
                    if !url_pieces_into(&inner, level + 1, ctx, out) {
                        return false;
                    }
                }
                let key = percent_decoded(key);
                push(out, PieceKind::ParamKey, &key, None, ctx);
                push(out, value_kind, field, Some(&key), ctx);
                if field.chars().all(|c| c == '=') {
                    push(out, part_kind, part, None, ctx);
                }
            }
            None => push(out, part_kind, part, None, ctx),
        }
    }
    true
}

/// At a bound, the tokens of `value` alone (D13-3, D14-4): one flat, linear
/// scan without recursion. The value is decoded from percent escapes (at
/// most [`MAX_NESTED_ADDRESSES`] + 2 times, a nested address being encoded
/// once a level); the union of three readings is kept: the maximal runs of
/// a token's characters, `[A-Za-z0-9+/=._~-]` (a standard base64 and a JWT
/// whole), what follows a run's last `=` before its padding (the token of a
/// `k=<token>`), and
/// the runs cut at `/`, `=` and `.`.
fn flat_tokens(value: &str, ctx: &Ctx, out: &mut Vec<Piece>) {
    let mut decoded = value.to_string();
    for _ in 0..MAX_NESTED_ADDRESSES + 2 {
        let next = percent_decoded(&decoded);
        if next == decoded {
            break;
        }
        decoded = next;
    }
    for run in decoded.split(|c: char| !token_character(c)) {
        push(out, PieceKind::BoundToken, run, None, ctx);
        // A `k=<token>` run (`k=q=<token>` too): the token after the last
        // key, whole, its padding and dots kept; one cut a run, so linear.
        if let Some(at) = run.trim_end_matches('=').rfind('=') {
            push(out, PieceKind::BoundToken, &run[at + 1..], None, ctx);
        }
        if run.contains(['/', '=', '.']) {
            for part in run.split(['/', '=', '.']) {
                push(out, PieceKind::BoundToken, part, None, ctx);
            }
        }
    }
}

/// A token's character, for the flat scan at a bound (D14-4).
pub(crate) fn token_character(c: char) -> bool {
    c.is_ascii_alphanumeric() || "+/=._~-".contains(c)
}

/// The one decision on a piece (pass 15): `class` is the class of the name
/// the piece sits under, its owner's when it belongs to an inner field.
/// The neutral rule depends on the piece alone; every class keeps it and
/// more, a published name a part of it.
#[must_use]
pub(crate) fn keeps(class: Class, piece: &Piece, text: &str, min: usize) -> bool {
    match class {
        Class::Published => neutral(piece, text, min) && marker(piece, text, min),
        Class::Neutral | Class::LocatingWeak | Class::Secret => {
            neutral(piece, text, min) || extra(class, piece, text, min)
        }
    }
}

/// What every name keeps of a piece: the piece alone decides.
fn neutral(piece: &Piece, text: &str, min: usize) -> bool {
    use PieceKind::*;
    let key = piece.key.as_deref();
    match piece.kind {
        Host | Tail => false,
        Phrase | UrlWhole | BoundWhole => !text.is_empty(),
        Password => text.chars().count() >= NAMED_MIN_CHARS,
        PathParam | QueryValue | FragmentValue if key.is_some_and(secret_param) => {
            named_value(text, min)
        }
        PairValue | MapEntry | JsonField if key.is_some_and(named_field) => named_value(text, min),
        Whole | Line | Blank | User | PathSegment | PathParam | QueryValue | QueryPart
        | FragmentValue | FragmentPart | ParamKey | PairKey | PairValue | MapEntry | JsonField
        | BoundToken | Glued => unnamed_value(text, min),
    }
}

/// What a weak locating name or a secret's name keeps more (D11-1, D12-4,
/// V3).
fn extra(class: Class, piece: &Piece, text: &str, min: usize) -> bool {
    use PieceKind::*;
    match piece.kind {
        Tail => class == Class::Secret,
        User | PathSegment | PathParam | QueryValue | QueryPart | FragmentValue | FragmentPart => {
            url_extra(text, class, min)
        }
        Whole | Line | PairValue | MapEntry | JsonField => {
            class == Class::Secret && named_value(text, min)
        }
        Blank => {
            class == Class::Secret
                && text.chars().count() >= min
                && !trivial_form(text)
                && !public_form(text)
        }
        ParamKey | PairKey | Host | Phrase | UrlWhole | BoundWhole | Password | BoundToken
        | Glued => false,
    }
}

/// What a published name keeps of what a neutral one does: the explicit
/// markers of a secret (D10-1).
fn marker(piece: &Piece, text: &str, min: usize) -> bool {
    use PieceKind::*;
    match piece.kind {
        Phrase | UrlWhole | BoundWhole | Password => true,
        _ if piece.pem => true,
        PathParam | QueryValue | FragmentValue | PairValue | MapEntry | JsonField
            if piece.key.as_deref().is_some_and(password_key) =>
        {
            true
        }
        _ => published_secret(text, min),
    }
}

/// A `password=` or `pwd=` key, in any case ([`PASSWORD_PARAMS`]).
fn password_key(key: &str) -> bool {
    PASSWORD_PARAMS.contains(&key.to_ascii_lowercase().as_str())
}

/// An inner field's name that makes it a secret's (as a field of its own
/// would be read): a secret's class, not a published name.
fn named_field(key: &str) -> bool {
    !published_name(key) && class_of(key) == Class::Secret
}

impl Piece {
    /// A secret's position, whatever the name: an origin named so
    /// ("already readable" then needs its key beside it).
    pub(crate) fn secret_position(&self) -> bool {
        use PieceKind::*;
        let key = self.key.as_deref();
        match self.kind {
            Password | Phrase => true,
            PathParam | QueryValue | FragmentValue => key.is_some_and(secret_param),
            PairValue | MapEntry | JsonField => key.is_some_and(named_field),
            Whole | Line | Blank | User | Host | Tail | PathSegment | QueryPart | FragmentPart
            | ParamKey | UrlWhole | PairKey | BoundWhole | BoundToken | Glued => false,
        }
    }
}
