//! A list of names in a sentence: the first ones, and how many others there
//! are (C7.7 pass 5, B7 and B12).
//!
//! A sentence that cuts a list says the cut. The audits found it three times
//! (the ignored files, then the merge's reasons, then the watch's): a person
//! told "these three files" when there were thirty has been told less than
//! happened. One function now, so that no sentence cuts a list on its own.

/// `names` joined by commas, at most `limit` of them, then the others
/// counted: "a, b, and 3 more". One other is said in the singular, in every
/// language ("et 1 autre", never "et 1 autres").
#[must_use]
pub fn listed(names: &[String], limit: usize) -> String {
    let files = names
        .iter()
        .take(limit)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    match names.len().saturating_sub(limit) {
        0 => files,
        1 => crate::tr!("{files}, and 1 more", files = files),
        more => crate::tr!("{files}, and {more} more", files = files, more = more),
    }
}
