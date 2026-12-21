//! ID validation helpers.

use ulid::Ulid;

/// Return true when `value` is a lowercase, parseable ULID.
#[must_use]
pub fn is_lowercase_ulid(value: &str) -> bool {
    value.len() == 26
        && value == value.to_ascii_lowercase()
        && Ulid::from_string(value).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lowercase_ulids_are_valid_and_uppercase_is_not() {
        let id = Ulid::from_datetime(std::time::SystemTime::now())
            .to_string()
            .to_ascii_lowercase();
        assert!(is_lowercase_ulid(&id));
        assert!(!is_lowercase_ulid(&id.to_ascii_uppercase()));
        assert!(!is_lowercase_ulid("not-an-id"));
        assert!(!is_lowercase_ulid(""));
    }
}
