//! Works out which country an IPTV channel belongs to, from the group
//! and channel names providers use: "SE | Sport", "|UK| News",
//! "[DE] Kino", "SWEDEN HD", "Sverige: SVT1", "NO: NRK1"…

use std::sync::LazyLock;

use regex::Regex;

/// Country (or region) codes and names. Two-letter ISO codes get a flag.
const COUNTRIES: &[(&str, &str, &[&str])] = &[
    (
        "SE",
        "Sweden",
        &["SWEDEN", "SVERIGE", "SWE", "SWEDISH", "SVENSKA"],
    ),
    ("NO", "Norway", &["NORWAY", "NORGE", "NOR", "NORWEGIAN"]),
    (
        "DK",
        "Denmark",
        &["DENMARK", "DANMARK", "DEN", "DAN", "DANISH"],
    ),
    ("FI", "Finland", &["FINLAND", "SUOMI", "FIN", "FINNISH"]),
    ("IS", "Iceland", &["ICELAND", "ISLAND"]),
    (
        "GB",
        "United Kingdom",
        &["UK", "UNITED KINGDOM", "ENGLAND", "BRITAIN", "GBR"],
    ),
    ("IE", "Ireland", &["IRELAND", "IRL"]),
    ("US", "United States", &["USA", "UNITED STATES", "AMERICA"]),
    ("CA", "Canada", &["CANADA", "CAN"]),
    ("AU", "Australia", &["AUSTRALIA", "AUS"]),
    ("NZ", "New Zealand", &["NEW ZEALAND"]),
    (
        "DE",
        "Germany",
        &["GERMANY", "DEUTSCHLAND", "GER", "DEU", "GERMAN"],
    ),
    (
        "AT",
        "Austria",
        &["AUSTRIA", "ÖSTERREICH", "OSTERREICH", "AUT"],
    ),
    (
        "CH",
        "Switzerland",
        &["SWITZERLAND", "SCHWEIZ", "SUISSE", "SUI"],
    ),
    (
        "NL",
        "Netherlands",
        &["NETHERLANDS", "HOLLAND", "NEDERLAND", "NLD", "DUTCH"],
    ),
    ("BE", "Belgium", &["BELGIUM", "BELGIE", "BELGIQUE", "BEL"]),
    ("FR", "France", &["FRANCE", "FRA", "FRENCH"]),
    (
        "ES",
        "Spain",
        &["SPAIN", "ESPAÑA", "ESPANA", "ESP", "SPANISH"],
    ),
    ("PT", "Portugal", &["PORTUGAL", "POR", "PRT"]),
    ("IT", "Italy", &["ITALY", "ITALIA", "ITA", "ITALIAN"]),
    ("GR", "Greece", &["GREECE", "GRE", "GREEK"]),
    ("PL", "Poland", &["POLAND", "POLSKA", "POL", "POLISH"]),
    ("CZ", "Czechia", &["CZECH", "CZECHIA", "CZE"]),
    ("SK", "Slovakia", &["SLOVAKIA", "SVK"]),
    ("HU", "Hungary", &["HUNGARY", "MAGYAR", "HUN"]),
    ("RO", "Romania", &["ROMANIA", "ROU", "ROM"]),
    ("BG", "Bulgaria", &["BULGARIA", "BUL"]),
    ("HR", "Croatia", &["CROATIA", "HRVATSKA", "CRO"]),
    ("RS", "Serbia", &["SERBIA", "SRB"]),
    ("SI", "Slovenia", &["SLOVENIA", "SLO"]),
    ("BA", "Bosnia", &["BOSNIA", "BIH"]),
    ("AL", "Albania", &["ALBANIA", "SHQIP", "ALB"]),
    ("MK", "North Macedonia", &["MACEDONIA", "MKD"]),
    (
        "TR",
        "Turkey",
        &["TURKEY", "TURKIYE", "TÜRKIYE", "TUR", "TURKISH"],
    ),
    ("RU", "Russia", &["RUSSIA", "RUS", "RUSSIAN"]),
    ("UA", "Ukraine", &["UKRAINE", "UKR"]),
    ("EE", "Estonia", &["ESTONIA", "EST"]),
    ("LV", "Latvia", &["LATVIA", "LVA"]),
    ("LT", "Lithuania", &["LITHUANIA", "LTU"]),
    ("IN", "India", &["INDIA", "IND", "INDIAN", "HINDI"]),
    ("PK", "Pakistan", &["PAKISTAN", "PAK"]),
    ("BR", "Brazil", &["BRAZIL", "BRASIL", "BRA"]),
    ("MX", "Mexico", &["MEXICO", "MEX"]),
    ("AR", "Argentina", &["ARGENTINA", "ARG"]),
    ("CL", "Chile", &["CHILE", "CHL"]),
    ("CO", "Colombia", &["COLOMBIA", "COL"]),
    ("IR", "Iran", &["IRAN", "PERSIAN", "FARSI"]),
    ("IL", "Israel", &["ISRAEL", "ISR"]),
    ("SA", "Saudi Arabia", &["SAUDI"]),
    ("AE", "United Arab Emirates", &["UAE", "EMIRATES"]),
    ("EG", "Egypt", &["EGYPT", "EGY"]),
    ("MA", "Morocco", &["MOROCCO", "MAR"]),
    ("ZA", "South Africa", &["SOUTH AFRICA", "RSA"]),
    ("NG", "Nigeria", &["NIGERIA"]),
    ("CN", "China", &["CHINA", "CHN", "CHINESE"]),
    ("JP", "Japan", &["JAPAN", "JPN"]),
    ("KR", "South Korea", &["KOREA", "KOR"]),
    ("PH", "Philippines", &["PHILIPPINES", "PHI"]),
    ("TH", "Thailand", &["THAILAND", "THA"]),
    ("VN", "Vietnam", &["VIETNAM", "VNM"]),
    ("ID", "Indonesia", &["INDONESIA", "IDN"]),
    ("CY", "Cyprus", &["CYPRUS"]),
    ("LU", "Luxembourg", &["LUXEMBOURG", "LUX"]),
    ("MT", "Malta", &["MALTA"]),
    // Regions providers often group by.
    ("ARABIC", "Arabic", &["ARABIC", "ARAB", "ARABIA", "MENA"]),
    (
        "EXYU",
        "Ex-Yugoslavia",
        &["EX-YU", "EXYU", "EX YU", "BALKAN", "BALKANS"],
    ),
    ("LATAM", "Latin America", &["LATINO", "LATIN", "LATAM"]),
    ("AFRICA", "Africa", &["AFRICA", "AFRICAN"]),
    ("CARIB", "Caribbean", &["CARIBBEAN", "CARIBE"]),
    ("KURD", "Kurdish", &["KURDISH", "KURD", "KURDISTAN"]),
    ("INTL", "International", &["INTERNATIONAL", "WORLD", "INT"]),
];

pub const OTHER: &str = "OTHER";

/// Short codes some providers use that are not ISO codes.
fn alias(code: &str) -> Option<&'static str> {
    Some(match code {
        "UK" | "EN" | "ENG" => "GB",
        "SW" => "SE",
        "NOR" => "NO",
        "DAN" | "DEN" => "DK",
        "GER" => "DE",
        "SP" => "ES",
        "NLD" => "NL",
        "AR" | "ARA" => "ARABIC",
        "YU" => "EXYU",
        "LA" => "LATAM",
        _ => return None,
    })
}

fn known(code: &str) -> Option<&'static str> {
    if let Some(a) = alias(code) {
        return Some(a);
    }
    COUNTRIES
        .iter()
        .find(|(c, _, _)| *c == code)
        .map(|(c, _, _)| *c)
        .or_else(|| {
            // Three-letter forms listed as names (SWE, FRA, ITA…).
            COUNTRIES
                .iter()
                .find(|(_, _, names)| names.contains(&code))
                .map(|(c, _, _)| *c)
        })
}

/// "SE | Sport", "|SE| Sport", "[SE] Sport", "SE: Sport", "SE - Sport", "SE● Sport".
static PREFIX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[\s\[\(|\-#*]*([A-Za-z]{2,6})(?:[\s]*[\]\)|:\-–—•●/_.]|\s+)").unwrap()
});

/// The channel's name without its country in front: "SE: TV4 HD" is "TV4 HD".
/// Only with a mark between them, so "TV 4" and "NO Limits" stay whole.
pub fn without_prefix(name: &str) -> &str {
    static MARKED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\s*[\[(|]?\s*([A-Za-z]{2,3})\s*(?:[\])|:•●–—]+|\s-\s)\s*").unwrap());
    let Some(m) = MARKED.captures(name) else { return name };
    let rest = &name[m[0].len()..];
    if known(&m[1].to_uppercase()).is_some() && rest.chars().any(char::is_alphanumeric) { rest } else { name }
}

/// Country code for a group or channel name, if one can be told.
fn detect_one(text: &str) -> Option<&'static str> {
    let up = text.trim().to_uppercase();
    if up.is_empty() {
        return None;
    }
    if let Some(m) = PREFIX.captures(&up) {
        if let Some(c) = known(&m[1]) {
            return Some(c);
        }
    }
    // A country name as a whole word anywhere: "SWEDEN HD", "Sport Sverige".
    let words: Vec<&str> = up
        .split(|c: char| !c.is_alphanumeric() && c != '-')
        .filter(|w| !w.is_empty())
        .collect();
    let joined = format!(" {} ", words.join(" "));
    for (code, _, names) in COUNTRIES {
        for n in *names {
            // Short three-letter forms only count as a prefix (above).
            if n.len() <= 3 {
                continue;
            }
            if joined.contains(&format!(" {n} ")) {
                return Some(code);
            }
        }
    }
    None
}

/// The channel's country: from its group first, then its own name.
pub fn detect(group: Option<&str>, name: &str) -> &'static str {
    group
        .and_then(detect_one)
        .or_else(|| detect_one(name))
        .unwrap_or(OTHER)
}

pub fn name(code: &str) -> String {
    if code == OTHER {
        return "Other".into();
    }
    COUNTRIES
        .iter()
        .find(|(c, _, _)| *c == code)
        .map(|(_, n, _)| n.to_string())
        .unwrap_or_else(|| code.to_string())
}

/// A flag emoji for two-letter codes, a globe for regions.
pub fn flag(code: &str) -> String {
    if code.len() == 2 && code.chars().all(|c| c.is_ascii_uppercase()) {
        code.chars()
            .map(|c| char::from_u32(0x1F1E6 + (c as u32 - 'A' as u32)).unwrap_or(' '))
            .collect()
    } else {
        "\u{1F310}".into()
    }
}

/// Channel packages that get their own tab, by name or group.
static PACKAGES: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
    vec![(
        "TV4 Play",
        Regex::new(r"(?i)(^|[^a-z0-9])TV4([^a-z0-9]|$)|TV4PLAY").unwrap(),
    )]
});

/// The package a channel belongs to (e.g. "TV4 Play"), if any.
pub fn package(group: Option<&str>, name: &str) -> Option<&'static str> {
    PACKAGES
        .iter()
        .find(|(_, re)| re.is_match(name) || group.is_some_and(|g| re.is_match(g)))
        .map(|(p, _)| *p)
}

/// Every known country and region, for the Admin's group editor.
pub fn all() -> Vec<(&'static str, &'static str)> {
    let mut v: Vec<_> = COUNTRIES.iter().map(|(c, n, _)| (*c, *n)).collect();
    v.sort_by_key(|(_, n)| *n);
    v.push((OTHER, "Other"));
    v
}

/// "Live 5", "Event 12", "PPV 3": numbered event slots.
static EVENT_SLOT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(LIVE|EVENT|EVENTS|PPV|MATCH|EXTRA)\s*0*\d{1,3}\b").unwrap()
});

const PPV_WORDS: &[&str] = &[
    "PPV",
    "PAY PER VIEW",
    "PAY-PER-VIEW",
    "PAYPERVIEW",
    "EVENT",
    "EVENTS",
    "LIVE EVENT",
    "LIVE EVENTS",
    "MATCHCENTER",
    "MATCH CENTER",
    "MATCH CENTRE",
    "MATCHDAY",
    "BOX OFFICE",
    "SPORTS EVENTS",
];

/// PPV and event channels: by group or name ("SE | PPV", "Viaplay Events",
/// "C More Live 5", "Event 12").
pub fn is_ppv(group: Option<&str>, name: &str) -> bool {
    let words = |t: &str| {
        let up = t.to_uppercase();
        let ws: Vec<&str> = up
            .split(|c: char| !c.is_alphanumeric() && c != '-')
            .filter(|w| !w.is_empty())
            .collect();
        format!(" {} ", ws.join(" "))
    };
    let g = group.map(words).unwrap_or_default();
    let n = words(name);
    PPV_WORDS
        .iter()
        .any(|w| g.contains(&format!(" {w} ")) || n.contains(&format!(" {w} ")))
        || EVENT_SLOT.is_match(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packages() {
        assert_eq!(
            package(Some("SE | Sport"), "TV4 Sport Live 3"),
            Some("TV4 Play")
        );
        assert_eq!(package(Some("SE | TV4 PLAY"), "Hockey 2"), Some("TV4 Play"));
        assert_eq!(package(Some("SE"), "SE: TV4 Hockey HD"), Some("TV4 Play"));
        assert_eq!(package(Some("SE"), "TV4"), Some("TV4 Play"));
        assert_eq!(package(Some("SE"), "STV4X"), None);
        assert_eq!(package(Some("SE"), "SVT1"), None);
    }

    #[test]
    fn spots_ppv() {
        assert!(is_ppv(Some("SE | PPV"), "Match 1"));
        assert!(is_ppv(Some("SE | VIAPLAY EVENTS"), "Viaplay 12"));
        assert!(is_ppv(Some("SE | Sport"), "C More Live 5"));
        assert!(is_ppv(Some("Sweden"), "SE: Event 03"));
        assert!(is_ppv(Some("UK | Box Office"), "Sky Box Office 1"));
        assert!(!is_ppv(Some("SE | Allmänt"), "SVT1 HD"));
        assert!(!is_ppv(Some("SE | Sport"), "TV4 Sport Live"));
        assert!(!is_ppv(Some("SE | Nyheter"), "SVT24"));
        assert!(!is_ppv(Some("SE | Sport"), "Eurosport 1"));
    }

    #[test]
    fn finds_countries() {
        assert_eq!(detect(Some("SE | Sport"), "x"), "SE");
        assert_eq!(detect(Some("|SE| SVT"), "x"), "SE");
        assert_eq!(detect(Some("[UK] Entertainment"), "x"), "GB");
        assert_eq!(detect(Some("UK: News"), "x"), "GB");
        assert_eq!(detect(Some("DE - Kino"), "x"), "DE");
        assert_eq!(detect(Some("SWEDEN HD"), "x"), "SE");
        assert_eq!(detect(Some("Sport Sverige"), "x"), "SE");
        assert_eq!(detect(Some("NORGE"), "x"), "NO");
        assert_eq!(detect(Some("EX-YU Sport"), "x"), "EXYU");
        assert_eq!(detect(Some("ARABIC | MBC"), "x"), "ARABIC");
        assert_eq!(detect(Some("USA ENTERTAINMENT"), "x"), "US");
        assert_eq!(detect(Some("Sports"), "SE: TV4 Sport"), "SE");
        assert_eq!(detect(Some("Movies"), "HBO HD"), OTHER);
        assert_eq!(detect(None, "TV4"), OTHER);
        // HD, TV and similar are not countries.
        assert_eq!(detect(Some("HD | Movies"), "Film"), OTHER);
        assert_eq!(detect(Some("TV: Kids"), "x"), OTHER);
    }

    #[test]
    fn names_without_their_country() {
        for (name, short) in [
            ("SE: TV4 HD", "TV4 HD"),
            ("|SE| SVT1", "SVT1"),
            ("[UK] BBC One", "BBC One"),
            ("SE | Kanal 5", "Kanal 5"),
            ("SE - Sjuan", "Sjuan"),
            // Not a country, or no mark after it: the name itself.
            ("TV: Kids", "TV: Kids"),
            ("TV4", "TV4"),
            ("NO Limits", "NO Limits"),
            ("TV-4", "TV-4"),
            ("SE:", "SE:"),
        ] {
            assert_eq!(without_prefix(name), short);
        }
    }

    #[test]
    fn names_and_flags() {
        assert_eq!(name("SE"), "Sweden");
        assert_eq!(name(OTHER), "Other");
        assert_eq!(flag("SE"), "\u{1F1F8}\u{1F1EA}");
        assert_eq!(flag("EXYU"), "\u{1F310}");
    }
}
