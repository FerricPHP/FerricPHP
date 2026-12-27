//! Finds dates in a text, reads their groups by name and rewrites them.

use pcre2_oxide::Regex;

fn main() -> Result<(), pcre2_oxide::Error> {
    let date = Regex::new(r"(?<year>\d{4})-(?<month>\d\d)-(?<day>\d\d)")?;
    let text = b"Released on 2026-11-24, patched on 2026-12-01.";

    for found in date.captures_iter(text) {
        let found = found?;
        let year = found.name("year").unwrap().as_bytes();
        println!("year {}", String::from_utf8_lossy(year));
    }

    let rewritten = date.replace_all(text, b"${day}.${month}.${year}")?;
    println!("{}", String::from_utf8_lossy(&rewritten));
    Ok(())
}
