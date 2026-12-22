//! Normalized golden-file helpers for prompts and events.
//!
//! Replacements cover ULIDs, ISO timestamps, temporary paths, and revision
//! numbers. Tests compare semantic content, not unstable values.

const ULID_ALPHABET: &[u8] = b"0123456789abcdefghjkmnpqrstvwxyz";

/// Normalize one snapshot string.
///
/// `paths` are literal paths to replace with `<TMP>`.
#[must_use]
pub fn normalize(input: &str, paths: &[&str]) -> String {
    let mut out = input.to_string();
    for path in paths {
        if !path.is_empty() {
            out = out.replace(path, "<TMP>");
        }
    }
    out = replace_ulids(&out);
    out = replace_timestamps(&out);
    replace_revisions(&out)
}

/// Replace 26-character lowercase ULIDs with `<ULID>`.
#[must_use]
pub fn replace_ulids(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index].is_ascii_alphanumeric() {
            let start = index;
            while index < bytes.len() && bytes[index].is_ascii_alphanumeric() {
                index += 1;
            }
            let run = &input[start..index];
            let is_ulid = run.len() == 26
                && run
                    .bytes()
                    .all(|byte| ULID_ALPHABET.contains(&byte.to_ascii_lowercase()));
            if is_ulid {
                out.push_str("<ULID>");
            } else {
                out.push_str(run);
            }
        } else {
            let ch = input[index..].chars().next().expect("valid char boundary");
            out.push(ch);
            index += ch.len_utf8();
        }
    }
    out
}

fn digits_at(bytes: &[u8], index: usize, count: usize) -> bool {
    index + count <= bytes.len() && bytes[index..index + count].iter().all(u8::is_ascii_digit)
}

/// Replace ISO-8601 UTC timestamps such as `2026-12-21T10:11:12.123Z`.
#[must_use]
pub fn replace_timestamps(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut index = 0;
    while index < bytes.len() {
        if digits_at(bytes, index, 4)
            && index + 19 <= bytes.len()
            && bytes[index + 4] == b'-'
            && digits_at(bytes, index + 5, 2)
            && bytes[index + 7] == b'-'
            && digits_at(bytes, index + 8, 2)
            && bytes[index + 10] == b'T'
            && digits_at(bytes, index + 11, 2)
            && bytes[index + 13] == b':'
            && digits_at(bytes, index + 14, 2)
            && bytes[index + 16] == b':'
            && digits_at(bytes, index + 17, 2)
        {
            let mut end = index + 19;
            if end < bytes.len() && bytes[end] == b'.' {
                end += 1;
                let frac_start = end;
                while end < bytes.len() && bytes[end].is_ascii_digit() {
                    end += 1;
                }
                if end == frac_start {
                    end = frac_start - 1;
                }
            }
            if end < bytes.len() && bytes[end] == b'Z' {
                end += 1;
                out.push_str("<TIMESTAMP>");
                index = end;
                continue;
            }
            if end + 6 <= bytes.len()
                && (bytes[end] == b'+' || bytes[end] == b'-')
                && digits_at(bytes, end + 1, 2)
                && bytes[end + 3] == b':'
                && digits_at(bytes, end + 4, 2)
            {
                end += 6;
                out.push_str("<TIMESTAMP>");
                index = end;
                continue;
            }
        }
        let ch = input[index..].chars().next().expect("valid char boundary");
        out.push(ch);
        index += ch.len_utf8();
    }
    out
}

/// Replace numeric revision values after `revision` keys or labels.
///
/// Handles `"revision": 7`, `revision: 7`, and `revision=7`.
#[must_use]
pub fn replace_revisions(input: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut index = 0;
    while index < bytes.len() {
        if lower[index..].starts_with("revision") {
            let word_end = index + "revision".len();
            out.push_str(&input[index..word_end]);
            index = word_end;
            let mut cursor = index;
            let mut skipped = 0;
            while cursor < bytes.len() && skipped < 6 {
                let ch = bytes[cursor];
                if ch.is_ascii_digit() {
                    break;
                }
                if ch.is_ascii_whitespace() || ch == b':' || ch == b'=' || ch == b'"' {
                    cursor += 1;
                    skipped += 1;
                } else {
                    break;
                }
            }
            if digits_at(bytes, cursor, 1) {
                out.push_str(&input[index..cursor]);
                out.push_str("<REVISION>");
                let mut end = cursor;
                while end < bytes.len() && bytes[end].is_ascii_digit() {
                    end += 1;
                }
                index = end;
            }
            continue;
        }
        let ch = input[index..].chars().next().expect("valid char boundary");
        out.push(ch);
        index += ch.len_utf8();
    }
    out
}

/// Compare two snapshots after normalization.
pub fn compare(expected: &str, actual: &str, paths: &[&str]) -> Result<(), String> {
    let expected = normalize(expected, paths);
    let actual = normalize(actual, paths);
    if expected == actual {
        Ok(())
    } else {
        Err(format!(
            "snapshot mismatch\n--- expected ---\n{expected}\n--- actual ---\n{actual}"
        ))
    }
}
