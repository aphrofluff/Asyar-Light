//! Number and output formatting shared across the calculator pipeline.

/// Insert thousands separators into a plain unsigned integer string.
pub(crate) fn group_thousands(digits: &str) -> String {
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    let len = digits.len();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (len - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Format a float for display: thousands separators, up to 6 decimal
/// places, no trailing zeros (`48.3` not `48.300000`).
pub fn format_number(n: f64) -> String {
    let formatted = format!("{n:.6}");
    let (int_part, frac_part) = formatted.split_once('.').unwrap_or((&formatted, ""));
    let (sign, int_digits) = match int_part.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", int_part),
    };
    let frac = frac_part.trim_end_matches('0');
    let grouped = group_thousands(int_digits);
    if frac.is_empty() {
        format!("{sign}{grouped}")
    } else {
        format!("{sign}{grouped}.{frac}")
    }
}

/// Format a monetary amount: thousands separators, exactly 2 decimals.
pub fn format_money(n: f64) -> String {
    let formatted = format!("{n:.2}");
    let (int_part, frac_part) = formatted.split_once('.').unwrap_or((&formatted, "00"));
    let (sign, int_digits) = match int_part.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", int_part),
    };
    format!("{sign}{}.{frac_part}", group_thousands(int_digits))
}

/// Format a currency conversion such as `approx. 54.8847420417 USD` as
/// `54.88 USD` (rounded to cents, trailing zeros dropped like every other
/// answer, so `90 EUR` stays `90 EUR`). Amounts under one cent keep four significant digits so small
/// crypto conversions stay readable. Returns `None` for any other shape
/// (compound units like `GBP/hour`), which the caller formats as usual.
pub fn format_currency_output(raw: &str) -> Option<String> {
    let plain = raw.strip_prefix("approx. ").unwrap_or(raw).trim();
    let (number, code) = plain.split_once(' ')?;
    if code.len() > 6 || !code.chars().all(|c| c.is_ascii_uppercase()) {
        return None;
    }
    let n: f64 = number.replace(',', "").parse().ok()?;
    if !n.is_finite() {
        return None;
    }
    let amount = if n == 0.0 || n.abs() >= 0.01 {
        format_number((n * 100.0).round() / 100.0)
    } else {
        let decimals = (4 - n.abs().log10().floor() as i32 - 1).clamp(0, 12) as usize;
        format!("{n:.decimals$}")
    };
    Some(format!("{amount} {code}"))
}

/// Insert thousands separators into every standalone decimal integer part
/// of a fend output string, leaving hex/binary/octal literals and
/// fractional digits untouched. Also swaps fend's `approx.` prefix for `≈`.
pub fn beautify_fend_output(s: &str) -> String {
    let s = match s.strip_prefix("approx. ") {
        Some(rest) => format!("≈ {rest}"),
        None => s.to_string(),
    };
    // fend prints compound units as "GBP / hour"; compact to "GBP/hour".
    let s = s.replace(" / ", "/");

    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len() + 8);
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_ascii_digit() {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            let run: String = chars[start..i].iter().collect();
            // Skip grouping for fractional parts and based literals
            // (anything glued to a letter, digit-prefix marker or dot).
            let prev = if start > 0 {
                Some(chars[start - 1])
            } else {
                None
            };
            let skip = matches!(prev, Some(p) if p == '.' || p == '_' || p.is_ascii_alphanumeric());
            if !skip && run.len() >= 4 {
                out.push_str(&group_thousands(&run));
            } else {
                out.push_str(&run);
            }
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_number_basic() {
        assert_eq!(format_number(4.0), "4");
        assert_eq!(format_number(0.5), "0.5");
        assert_eq!(format_number(1234567.0), "1,234,567");
        assert_eq!(format_number(1234.5678), "1,234.5678");
    }

    #[test]
    fn format_number_rounds_long_decimals() {
        assert_eq!(format_number(0.123456789), "0.123457");
        assert_eq!(format_number(-1234.5), "-1,234.5");
    }

    #[test]
    fn currency_output_rounds_to_cents() {
        assert_eq!(
            format_currency_output("approx. 54.8847420417 USD").as_deref(),
            Some("54.88 USD")
        );
        assert_eq!(
            format_currency_output("1310000 IQD").as_deref(),
            Some("1,310,000 IQD")
        );
        assert_eq!(
            format_currency_output("58.5 EUR").as_deref(),
            Some("58.5 EUR")
        );
        assert_eq!(
            format_currency_output("approx. 0.0000171234 BTC").as_deref(),
            Some("0.00001712 BTC")
        );
        assert_eq!(format_currency_output("12 GBP/hour"), None);
        assert_eq!(format_currency_output("5 kg"), None);
    }

    #[test]
    fn format_money_two_decimals() {
        assert_eq!(format_money(48.3), "48.30");
        assert_eq!(format_money(1310000.0), "1,310,000.00");
        assert_eq!(format_money(6.3), "6.30");
    }

    #[test]
    fn beautify_adds_separators_to_plain_numbers() {
        assert_eq!(beautify_fend_output("1609.344 km"), "1,609.344 km");
        assert_eq!(beautify_fend_output("131000 IQD"), "131,000 IQD");
        assert_eq!(beautify_fend_output("255"), "255");
        assert_eq!(beautify_fend_output("1000000"), "1,000,000");
    }

    #[test]
    fn beautify_leaves_based_literals_alone() {
        assert_eq!(beautify_fend_output("0x11111"), "0x11111");
        assert_eq!(beautify_fend_output("0b11111111"), "0b11111111");
        assert_eq!(beautify_fend_output("0o37777"), "0o37777");
    }

    #[test]
    fn beautify_does_not_touch_fraction_digits() {
        assert_eq!(beautify_fend_output("3.14159265"), "3.14159265");
        assert_eq!(beautify_fend_output("12345.67890"), "12,345.67890");
    }

    #[test]
    fn beautify_replaces_approx_prefix() {
        assert_eq!(
            beautify_fend_output("approx. 3.1415926536"),
            "≈ 3.1415926536"
        );
    }
}
