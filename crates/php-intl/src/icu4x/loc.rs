// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! ICU locale IDs (`de_DE@calendar=buddhist`) as the ICU4X [`Locale`]s
//! the ICU4X components take (`de-DE-u-ca-buddhist`).

use icu_locale_core::Locale;

use crate::uloc;

/// The ICU keywords ICU4X reads, with their BCP 47 keys.
const KEYWORDS: [(&str, &str); 5] = [
    ("calendar", "ca"),
    ("numbers", "nu"),
    ("collation", "co"),
    ("currency", "cu"),
    ("hours", "hc"),
];

fn lossy(v: &[u8]) -> String {
    String::from_utf8_lossy(v).into_owned()
}

/// The BCP 47 value of the ICU keyword value `v` under BCP 47 key `key`.
fn bcp47_value(key: &str, v: &str) -> String {
    let v = v.to_ascii_lowercase();
    match (key, v.as_str()) {
        ("ca", "gregorian") => "gregory".to_owned(),
        ("ca", "ethiopic-amete-alem") => "ethioaa".to_owned(),
        ("co", "traditional") => "trad".to_owned(),
        ("co", "phonebook") => "phonebk".to_owned(),
        _ => v,
    }
}

/// The ICU4X locale of the ICU locale ID `id`: its language, script and
/// region, and the keywords ICU4X components read.  An ID ICU4X rejects
/// keeps what it accepts, down to `und`.
pub fn locale(id: &str) -> Locale {
    let b = id.as_bytes();
    let mut base = lossy(&uloc::language(b));
    if base.is_empty() || base == "root" {
        "und".clone_into(&mut base);
    }
    for part in [uloc::script(b), uloc::country(b)] {
        if !part.is_empty() {
            base.push('-');
            base.push_str(&lossy(&part));
        }
    }
    let ext: Vec<String> = KEYWORDS
        .iter()
        .filter_map(|(k, bcp)| {
            let v = uloc::keyword_value(b, k.as_bytes()).ok()?;
            (!v.is_empty()).then(|| format!("{bcp}-{}", bcp47_value(bcp, &lossy(&v))))
        })
        .collect();
    if !ext.is_empty() {
        if let Ok(l) = Locale::try_from_str(&format!("{base}-u-{}", ext.join("-"))) {
            return l;
        }
    }
    Locale::try_from_str(&base)
        .or_else(|_| Locale::try_from_str(&lossy(&uloc::language(b))))
        .unwrap_or(Locale::UNKNOWN)
}

#[cfg(test)]
mod tests {
    use super::locale;

    #[test]
    fn icu_ids_become_bcp47() {
        assert_eq!(locale("de_DE").to_string(), "de-DE");
        assert_eq!(locale("zh_Hant_TW").to_string(), "zh-Hant-TW");
        assert_eq!(locale("").to_string(), "und");
        assert_eq!(locale("root").to_string(), "und");
        assert_eq!(
            locale("th_TH@calendar=buddhist;numbers=thai").to_string(),
            "th-TH-u-ca-buddhist-nu-thai"
        );
        assert_eq!(
            locale("en_US@calendar=gregorian").to_string(),
            "en-US-u-ca-gregory"
        );
        assert_eq!(locale("es_419").to_string(), "es-419");
    }
}
