//! Currency names, and the codes offered while a default currency is typed.

/// Three-letter codes the exchange-rate sources can quote, with their names.
const NAMES: &[(&str, &str)] = &[
    ("ADA", "Cardano"),
    ("AED", "UAE Dirham"),
    ("AFN", "Afghan Afghani"),
    ("ALL", "Albanian Lek"),
    ("AMD", "Armenian Dram"),
    ("ANG", "Netherlands Antillean Guilder"),
    ("AOA", "Angolan Kwanza"),
    ("ARS", "Argentine Peso"),
    ("AUD", "Australian Dollar"),
    ("AWG", "Aruban Florin"),
    ("AZN", "Azerbaijani Manat"),
    ("BAM", "Bosnia-Herzegovina Convertible Mark"),
    ("BBD", "Barbadian Dollar"),
    ("BCH", "Bitcoin Cash"),
    ("BDT", "Bangladeshi Taka"),
    ("BGN", "Bulgarian Lev"),
    ("BHD", "Bahraini Dinar"),
    ("BIF", "Burundian Franc"),
    ("BMD", "Bermudian Dollar"),
    ("BNB", "BNB"),
    ("BND", "Brunei Dollar"),
    ("BOB", "Bolivian Boliviano"),
    ("BRL", "Brazilian Real"),
    ("BSD", "Bahamian Dollar"),
    ("BTC", "Bitcoin"),
    ("BTN", "Bhutanese Ngultrum"),
    ("BWP", "Botswana Pula"),
    ("BYN", "Belarusian Ruble"),
    ("BZD", "Belize Dollar"),
    ("CAD", "Canadian Dollar"),
    ("CDF", "Congolese Franc"),
    ("CHF", "Swiss Franc"),
    ("CLF", "Chilean Unit of Account"),
    ("CLP", "Chilean Peso"),
    ("CNH", "Chinese Yuan (Offshore)"),
    ("CNY", "Chinese Yuan"),
    ("COP", "Colombian Peso"),
    ("CRC", "Costa Rican Col\u{f3}n"),
    ("CUP", "Cuban Peso"),
    ("CVE", "Cape Verdean Escudo"),
    ("CZK", "Czech Koruna"),
    ("DJF", "Djiboutian Franc"),
    ("DKK", "Danish Krone"),
    ("DOP", "Dominican Peso"),
    ("DOT", "Polkadot"),
    ("DZD", "Algerian Dinar"),
    ("EGP", "Egyptian Pound"),
    ("ERN", "Eritrean Nakfa"),
    ("ETB", "Ethiopian Birr"),
    ("ETH", "Ether"),
    ("EUR", "Euro"),
    ("FJD", "Fijian Dollar"),
    ("FKP", "Falkland Islands Pound"),
    ("FOK", "Faroese Kr\u{f3}na"),
    ("GBP", "British Pound"),
    ("GEL", "Georgian Lari"),
    ("GGP", "Guernsey Pound"),
    ("GHS", "Ghanaian Cedi"),
    ("GIP", "Gibraltar Pound"),
    ("GMD", "Gambian Dalasi"),
    ("GNF", "Guinean Franc"),
    ("GTQ", "Guatemalan Quetzal"),
    ("GYD", "Guyanese Dollar"),
    ("HKD", "Hong Kong Dollar"),
    ("HNL", "Honduran Lempira"),
    ("HRK", "Croatian Kuna"),
    ("HTG", "Haitian Gourde"),
    ("HUF", "Hungarian Forint"),
    ("IDR", "Indonesian Rupiah"),
    ("ILS", "Israeli New Shekel"),
    ("IMP", "Manx Pound"),
    ("INR", "Indian Rupee"),
    ("IQD", "Iraqi Dinar"),
    ("IRR", "Iranian Rial"),
    ("ISK", "Icelandic Kr\u{f3}na"),
    ("JEP", "Jersey Pound"),
    ("JMD", "Jamaican Dollar"),
    ("JOD", "Jordanian Dinar"),
    ("JPY", "Japanese Yen"),
    ("KES", "Kenyan Shilling"),
    ("KGS", "Kyrgyzstani Som"),
    ("KHR", "Cambodian Riel"),
    ("KID", "Kiribati Dollar"),
    ("KMF", "Comorian Franc"),
    ("KRW", "South Korean Won"),
    ("KWD", "Kuwaiti Dinar"),
    ("KYD", "Cayman Islands Dollar"),
    ("KZT", "Kazakhstani Tenge"),
    ("LAK", "Lao Kip"),
    ("LBP", "Lebanese Pound"),
    ("LKR", "Sri Lankan Rupee"),
    ("LRD", "Liberian Dollar"),
    ("LSL", "Lesotho Loti"),
    ("LTC", "Litecoin"),
    ("LYD", "Libyan Dinar"),
    ("MAD", "Moroccan Dirham"),
    ("MDL", "Moldovan Leu"),
    ("MGA", "Malagasy Ariary"),
    ("MKD", "Macedonian Denar"),
    ("MMK", "Myanmar Kyat"),
    ("MNT", "Mongolian T\u{f6}gr\u{f6}g"),
    ("MOP", "Macanese Pataca"),
    ("MRU", "Mauritanian Ouguiya"),
    ("MUR", "Mauritian Rupee"),
    ("MVR", "Maldivian Rufiyaa"),
    ("MWK", "Malawian Kwacha"),
    ("MXN", "Mexican Peso"),
    ("MYR", "Malaysian Ringgit"),
    ("MZN", "Mozambican Metical"),
    ("NAD", "Namibian Dollar"),
    ("NGN", "Nigerian Naira"),
    ("NIO", "Nicaraguan C\u{f3}rdoba"),
    ("NOK", "Norwegian Krone"),
    ("NPR", "Nepalese Rupee"),
    ("NZD", "New Zealand Dollar"),
    ("OMR", "Omani Rial"),
    ("PAB", "Panamanian Balboa"),
    ("PEN", "Peruvian Sol"),
    ("PGK", "Papua New Guinean Kina"),
    ("PHP", "Philippine Peso"),
    ("PKR", "Pakistani Rupee"),
    ("PLN", "Polish Z\u{142}oty"),
    ("PYG", "Paraguayan Guaran\u{ed}"),
    ("QAR", "Qatari Riyal"),
    ("RON", "Romanian Leu"),
    ("RSD", "Serbian Dinar"),
    ("RUB", "Russian Ruble"),
    ("RWF", "Rwandan Franc"),
    ("SAR", "Saudi Riyal"),
    ("SBD", "Solomon Islands Dollar"),
    ("SCR", "Seychellois Rupee"),
    ("SDG", "Sudanese Pound"),
    ("SEK", "Swedish Krona"),
    ("SGD", "Singapore Dollar"),
    ("SHP", "Saint Helena Pound"),
    ("SLE", "Sierra Leonean Leone"),
    ("SLL", "Sierra Leonean Leone (old)"),
    ("SOL", "Solana"),
    ("SOS", "Somali Shilling"),
    ("SRD", "Surinamese Dollar"),
    ("SSP", "South Sudanese Pound"),
    ("STN", "S\u{e3}o Tom\u{e9} and Pr\u{ed}ncipe Dobra"),
    ("SYP", "Syrian Pound"),
    ("SZL", "Swazi Lilangeni"),
    ("THB", "Thai Baht"),
    ("TJS", "Tajikistani Somoni"),
    ("TMT", "Turkmenistani Manat"),
    ("TND", "Tunisian Dinar"),
    ("TOP", "Tongan Pa\u{2019}anga"),
    ("TRX", "TRON"),
    ("TRY", "Turkish Lira"),
    ("TTD", "Trinidad and Tobago Dollar"),
    ("TVD", "Tuvaluan Dollar"),
    ("TWD", "New Taiwan Dollar"),
    ("TZS", "Tanzanian Shilling"),
    ("UAH", "Ukrainian Hryvnia"),
    ("UGX", "Ugandan Shilling"),
    ("USD", "US Dollar"),
    ("UYU", "Uruguayan Peso"),
    ("UZS", "Uzbekistani Som"),
    ("VES", "Venezuelan Bol\u{ed}var"),
    ("VND", "Vietnamese \u{110}\u{1ed3}ng"),
    ("VUV", "Vanuatu Vatu"),
    ("WST", "Samoan T\u{101}l\u{101}"),
    ("XAF", "Central African CFA Franc"),
    ("XCD", "East Caribbean Dollar"),
    ("XCG", "Caribbean Guilder"),
    ("XDR", "Special Drawing Rights"),
    ("XLM", "Stellar"),
    ("XOF", "West African CFA Franc"),
    ("XPF", "CFP Franc"),
    ("XRP", "XRP"),
    ("YER", "Yemeni Rial"),
    ("ZAR", "South African Rand"),
    ("ZMW", "Zambian Kwacha"),
    ("ZWG", "Zimbabwe Gold"),
    ("ZWL", "Zimbabwean Dollar"),
];

/// Offered first, in this order, when they match what was typed.
const COMMON: &[&str] = &[
    "USD", "EUR", "GBP", "JPY", "CNY", "CAD", "AUD", "CHF", "INR", "MXN", "BRL", "KRW", "SEK",
    "NOK", "DKK", "PLN", "NZD", "SGD", "HKD", "ZAR", "TRY",
];

/// Every code known by name, for when no rates have been downloaded.
pub fn known_codes() -> impl Iterator<Item = &'static str> {
    NAMES.iter().map(|(code, _)| *code)
}

/// The name of a currency, if it is one Asyar Light knows by name.
pub fn name(code: &str) -> Option<&'static str> {
    NAMES
        .binary_search_by(|(c, _)| (*c).cmp(code))
        .ok()
        .map(|i| NAMES[i].1)
}

/// Whether a currency's name has a word starting with `typed`, or starts
/// with it as a whole: `pound` and `british p` both find "British Pound".
fn name_matches(name: &str, typed: &str) -> bool {
    let name = words(name);
    let typed = words(typed);
    !typed.is_empty()
        && (name.starts_with(&typed)
            || name
                .match_indices(' ')
                .any(|(at, _)| name[at + 1..].starts_with(&typed)))
}

/// A name or entry as lower-case words joined by single spaces, so
/// "Bosnia-Herzegovina" and "bosnia herzegovina" read the same.
fn words(text: &str) -> String {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Up to `limit` currencies for what is typed, among the codes `available`.
/// Codes starting with it come first, then currencies whose name has a word
/// starting with it; within each, the common ones lead and the rest follow
/// alphabetically. Nothing typed offers the common currencies. Each comes
/// with its name, or the code again when it has none.
pub fn options<'a>(
    typed: &str,
    available: impl IntoIterator<Item = &'a str>,
    limit: usize,
) -> Vec<(String, String)> {
    let typed = typed.trim().to_lowercase();
    let code_like = typed.len() <= 3 && typed.chars().all(|c| c.is_ascii_alphabetic());
    let upper = typed.to_ascii_uppercase();
    let rank = |code: &str| {
        COMMON
            .iter()
            .position(|c| *c == code)
            .unwrap_or(COMMON.len())
    };
    let mut found: Vec<(u8, usize, &str)> = available
        .into_iter()
        .filter(|code| code.len() == 3)
        .filter_map(|code| {
            if typed.is_empty() {
                (rank(code) < COMMON.len()).then_some((0, rank(code), code))
            } else if code_like && code.starts_with(&upper) {
                Some((0, rank(code), code))
            } else if name(code).is_some_and(|n| name_matches(n, &typed)) {
                Some((1, rank(code), code))
            } else {
                None
            }
        })
        .collect();
    found.sort();
    found.dedup_by(|a, b| a.2 == b.2);
    found
        .into_iter()
        .take(limit)
        .map(|(_, _, code)| (code.to_string(), name(code).unwrap_or(code).to_string()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_found_as_written_or_spaced() {
        let found = |typed| options(typed, ["BAM", "EUR"], 5);
        for typed in [
            "Bosnia-Herzegovina",
            "bosnia herz",
            "herzegovina",
            "Bosnia-Herzegovina Convertible Mark",
        ] {
            assert_eq!(found(typed).first().map(|o| o.0.as_str()), Some("BAM"));
        }
        assert!(found("-").is_empty());
        assert!(found("marks").is_empty());
    }

    #[test]
    fn names_are_sorted_for_lookup() {
        assert!(NAMES.windows(2).all(|w| w[0].0 < w[1].0));
        assert_eq!(name("EUR"), Some("Euro"));
        assert_eq!(name("USD"), Some("US Dollar"));
        assert_eq!(name("XYZ"), None);
    }

    #[test]
    fn common_currencies_come_first() {
        let available = ["EGP", "ERN", "EUR", "ETB"];
        let got = options("e", available, 5);
        let codes: Vec<&str> = got.iter().map(|(c, _)| c.as_str()).collect();
        assert_eq!(codes, ["EUR", "EGP", "ERN", "ETB"]);
        assert_eq!(got[0].1, "Euro");
    }

    #[test]
    fn only_three_letter_codes_that_match_are_offered() {
        let available = ["USD", "USDC", "USDT", "UAH", "GBP"];
        let got = options("us", available, 5);
        assert_eq!(got[0], ("USD".to_string(), "US Dollar".to_string()));
        assert!(got.iter().all(|(code, _)| code.len() == 3));
        assert!(options("q", available, 5).is_empty());
    }

    #[test]
    fn names_are_searched_after_codes() {
        let available: Vec<&str> = NAMES.iter().map(|(c, _)| *c).collect();
        let codes = |typed: &str| -> Vec<String> {
            options(typed, available.iter().copied(), 5)
                .into_iter()
                .map(|(code, _)| code)
                .collect()
        };
        assert_eq!(codes("pound")[0], "GBP");
        assert_eq!(codes("Euro"), ["EUR"]);
        assert_eq!(codes("br")[0], "BRL");
        assert!(codes("br").contains(&"GBP".to_string()));
        assert_eq!(codes("british p"), ["GBP"]);
    }

    #[test]
    fn nothing_typed_offers_the_common_currencies() {
        let available: Vec<&str> = NAMES.iter().map(|(c, _)| *c).collect();
        let got = options("", available, 5);
        let codes: Vec<&str> = got.iter().map(|(c, _)| c.as_str()).collect();
        assert_eq!(codes, ["USD", "EUR", "GBP", "JPY", "CNY"]);
    }

    #[test]
    fn the_list_is_capped() {
        let available: Vec<&str> = NAMES.iter().map(|(c, _)| *c).collect();
        assert_eq!(options("s", available, 5).len(), 5);
    }

    #[test]
    fn an_unnamed_code_is_shown_as_itself() {
        assert_eq!(
            options("qq", ["QQQ"], 5),
            [("QQQ".to_string(), "QQQ".to_string())]
        );
    }
}
