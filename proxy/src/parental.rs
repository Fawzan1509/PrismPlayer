/// Lightweight parental filter helper to exclude 18+ / adult catalog entries
/// when the user enables the Profile / Parental Filter setting.
pub fn is_adult_content(title: &str, description: Option<&str>, genres: &[String]) -> bool {
    const ADULT_GENRES: &[&str] = &["adult", "erotica", "erotic", "hentai", "pornography", "xxx"];
    for g in genres {
        let gl = g.to_ascii_lowercase();
        if ADULT_GENRES.iter().any(|k| gl.contains(k)) {
            return true;
        }
    }

    let haystack = format!("{} {}", title, description.unwrap_or("")).to_ascii_lowercase();
    const ADULT_MARKERS: &[&str] = &[
        "18+",
        "nc-17",
        "hentai",
        "erotica",
        "pornographic",
        "explicit sexual",
        "xxx",
    ];
    ADULT_MARKERS.iter().any(|m| haystack.contains(m))
}
