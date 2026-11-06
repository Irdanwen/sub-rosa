//! A fake of the walk, for tests only: no volume of macOS keeps a name
//! that is not UTF-8 (APFS refuses it, HFS+ and FAT rewrite it as `%FF`,
//! measured on disk images), so the walk is handed one in place of a real
//! file's name.

thread_local! {
    /// A leaf the walk reads as a name that is not UTF-8 (its bytes and a
    /// `0xff`): a fake, tests only (`fake_not_utf8`).
    pub(crate) static FAKE_NOT_UTF8: std::cell::RefCell<Option<String>> =
        const { std::cell::RefCell::new(None) };
}

/// The bytes `readdir` gave, or, for the leaf `FAKE_NOT_UTF8` names, the
/// same bytes made not UTF-8 (tests only).
pub(crate) fn fake_not_utf8(raw: Vec<u8>) -> Vec<u8> {
    FAKE_NOT_UTF8.with(|fake| match fake.borrow().as_deref() {
        Some(leaf) if leaf.as_bytes() == raw.as_slice() => {
            let mut bytes = raw;
            bytes.push(0xff);
            bytes
        }
        _ => raw,
    })
}
