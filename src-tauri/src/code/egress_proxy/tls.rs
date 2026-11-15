//! The name a TLS client greets with (`server_name`), read without
//! decrypting anything: a tunnel opened for one host must greet that host,
//! or a host the list never named could be reached through a shared front.

/// What the first bytes of a tunnel say.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Hello {
    /// Not a whole greeting yet: read more.
    Incomplete,
    /// A greeting that names this host (lower case, no final dot).
    Names(String),
    /// A greeting with no name, or one the proxy cannot read whole in its
    /// first record: refused, since it cannot be checked.
    Unreadable,
    /// Not TLS.
    NotTls,
}

/// The most bytes the proxy waits for: one TLS record.
pub(crate) const MAX_HELLO: usize = 5 + 16_384;

/// Reads the client's first record.
pub(crate) fn read(bytes: &[u8]) -> Hello {
    if bytes.is_empty() {
        return Hello::Incomplete;
    }
    if bytes[0] != 0x16 {
        return Hello::NotTls;
    }
    if bytes.len() < 5 {
        return Hello::Incomplete;
    }
    if bytes[1] != 0x03 {
        return Hello::NotTls;
    }
    let length = usize::from(u16::from_be_bytes([bytes[3], bytes[4]]));
    if length > 16_384 {
        return Hello::Unreadable;
    }
    if bytes.len() < 5 + length {
        return Hello::Incomplete;
    }
    server_name(&bytes[5..5 + length]).map_or(Hello::Unreadable, Hello::Names)
}

/// `encrypted_client_hello` and `ech_outer_extensions`
/// (draft-ietf-tls-esni).
const ECH: usize = 0xfe0d;
const ECH_OUTER_EXTENSIONS: usize = 0xfd00;

/// A cursor over a byte slice that refuses to read past it.
struct Cursor<'a>(&'a [u8]);

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if self.0.len() < n {
            return None;
        }
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Some(head)
    }
    fn u8(&mut self) -> Option<usize> {
        self.take(1).map(|b| usize::from(b[0]))
    }
    fn u16(&mut self) -> Option<usize> {
        self.take(2)
            .map(|b| usize::from(u16::from_be_bytes([b[0], b[1]])))
    }
    fn u24(&mut self) -> Option<usize> {
        self.take(3)
            .map(|b| (usize::from(b[0]) << 16) | (usize::from(b[1]) << 8) | usize::from(b[2]))
    }
}

/// The `host_name` of the `server_name` extension of a whole ClientHello
/// held in `record`; `None` for anything else.
fn server_name(record: &[u8]) -> Option<String> {
    let mut at = Cursor(record);
    if at.u8()? != 1 {
        return None;
    }
    let length = at.u24()?;
    let mut hello = Cursor(at.take(length)?);
    hello.take(2 + 32)?;
    let session = hello.u8()?;
    hello.take(session)?;
    let suites = hello.u16()?;
    hello.take(suites)?;
    let compression = hello.u8()?;
    hello.take(compression)?;
    let extensions = hello.u16()?;
    let mut extensions = Cursor(hello.take(extensions)?);
    let mut name = None;
    while !extensions.0.is_empty() {
        let kind = extensions.u16()?;
        let size = extensions.u16()?;
        let data = extensions.take(size)?;
        // An encrypted ClientHello hides the real name behind the outer
        // one: the proxy cannot judge it, so it refuses it (D6).
        if kind == ECH || kind == ECH_OUTER_EXTENSIONS {
            return None;
        }
        if kind != 0 {
            continue;
        }
        // Two `server_name` extensions: which one the server reads is not
        // the proxy's to guess.
        if name.is_some() {
            return None;
        }
        let mut list = Cursor(data);
        let total = list.u16()?;
        let mut entries = Cursor(list.take(total)?);
        let mut found = None;
        while !entries.0.is_empty() {
            let kind = entries.u8()?;
            let size = entries.u16()?;
            let value = entries.take(size)?;
            if kind == 0 {
                if found.is_some() {
                    return None;
                }
                found = Some(std::str::from_utf8(value).ok()?.to_ascii_lowercase());
            }
        }
        let found = found?;
        name = Some(found.strip_suffix('.').unwrap_or(&found).to_string());
    }
    name.filter(|name| !name.is_empty())
}
