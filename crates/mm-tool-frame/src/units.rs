//! Unit normalization: the gate coerces human quantities into the schema's
//! named units instead of rejecting them.

/// Normalize `raw` into the schema's `units`. Returns the canonical string
/// or `None` when the value is not a quantity in a known unit.
#[must_use]
pub fn normalize(units: &str, raw: &str) -> Option<String> {
    let text = raw.trim().to_lowercase();
    match units {
        "seconds" => parse_duration_s(&text).map(|seconds| seconds.to_string()),
        "usd_cents" => parse_money_cents(&text).map(|cents| cents.to_string()),
        "iso8601_date" => normalize_date(&text),
        _ => None,
    }
}

/// Parse durations like `3 days`, `90s`, `2h`, `30 minutes` into seconds.
fn parse_duration_s(text: &str) -> Option<u64> {
    let (number, unit) = split_number_unit(text)?;
    let amount: f64 = number.parse().ok()?;
    let factor = match unit.trim() {
        "s" | "sec" | "secs" | "second" | "seconds" => 1.0,
        "m" | "min" | "mins" | "minute" | "minutes" => 60.0,
        "h" | "hr" | "hrs" | "hour" | "hours" => 3_600.0,
        "d" | "day" | "days" => 86_400.0,
        _ => return None,
    };
    Some((amount * factor).round() as u64)
}

/// Parse money like `$12.50`, `12.50 usd`, `1200 cents` into usd_cents.
fn parse_money_cents(text: &str) -> Option<i64> {
    let text = text.replace(['$', ','], "");
    let text = text.trim();
    if let Some(rest) = text.strip_suffix("cents").map(str::trim) {
        return rest.parse::<i64>().ok();
    }
    if let Some(rest) = text.strip_suffix("usd").map(str::trim) {
        return rest
            .parse::<f64>()
            .ok()
            .map(|dollars| (dollars * 100.0).round() as i64);
    }
    text.parse::<f64>()
        .ok()
        .map(|dollars| (dollars * 100.0).round() as i64)
}

/// Accept `YYYY-MM-DD` already, plus `March 5 2026` style dates.
fn normalize_date(text: &str) -> Option<String> {
    if text.len() == 10
        && text.as_bytes()[4] == b'-'
        && text.as_bytes()[7] == b'-'
        && text[..4].chars().all(|c| c.is_ascii_digit())
    {
        return Some(text.to_string());
    }
    // `Month D YYYY` → ISO.
    let parts: Vec<&str> = text.split_whitespace().collect();
    if parts.len() == 3 {
        let month = match parts[0] {
            "january" => "01",
            "february" => "02",
            "march" => "03",
            "april" => "04",
            "may" => "05",
            "june" => "06",
            "july" => "07",
            "august" => "08",
            "september" => "09",
            "october" => "10",
            "november" => "11",
            "december" => "12",
            _ => return None,
        };
        let day: u32 = parts[1].trim_end_matches(',').parse().ok()?;
        let year: u32 = parts[2].parse().ok()?;
        if (1..=31).contains(&day) && year >= 1900 {
            return Some(format!("{year}-{month}-{day:02}"));
        }
    }
    None
}

fn split_number_unit(text: &str) -> Option<(&str, &str)> {
    let boundary =
        text.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == '+' || c == ' '))?;
    let (number, unit) = text.split_at(boundary);
    let number = number.trim();
    if number.is_empty() || unit.trim().is_empty() {
        return None;
    }
    Some((number, unit))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_normalize_to_seconds() {
        assert_eq!(normalize("seconds", "3 days"), Some("259200".into()));
        assert_eq!(normalize("seconds", "90s"), Some("90".into()));
        assert_eq!(normalize("seconds", "2h"), Some("7200".into()));
        assert_eq!(normalize("seconds", "30 minutes"), Some("1800".into()));
        assert_eq!(normalize("seconds", "soon"), None);
    }

    #[test]
    fn money_normalizes_to_cents() {
        assert_eq!(normalize("usd_cents", "$12.50"), Some("1250".into()));
        assert_eq!(normalize("usd_cents", "7 usd"), Some("700".into()));
        assert_eq!(normalize("usd_cents", "1200 cents"), Some("1200".into()));
    }
}
