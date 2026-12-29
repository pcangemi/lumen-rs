//! What people read: French, as the code writes it, or its English version.
//!
//! Plans, drawings and files keep their French names, which the arrangement understands. They are
//! translated only on their way to the screen.
use serde::Deserialize;
use std::{
    collections::HashMap,
    fmt::Display,
    sync::{
        LazyLock,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Table {
    /// Sentences, where `{}` stands for a value.
    sentences: HashMap<String, String>,
    /// Rooms, levels, furniture, moods, views and homes of the catalogue.
    names: HashMap<String, String>,
}

static ENGLISH: AtomicBool = AtomicBool::new(false);
static TABLE: LazyLock<Table> = LazyLock::new(|| {
    let table: Table = serde_json::from_str(include_str!("english.json")).unwrap_or(Table {
        sentences: HashMap::new(),
        names: HashMap::new(),
    });
    let names = table.names.into_iter();
    Table {
        names: names
            .map(|(french, english)| (straight(&french), english))
            .collect(),
        ..table
    }
});

/// Choose the language of everything said from now on: `en`, or else French.
pub fn speak(language: &str) {
    ENGLISH.store(language == "en", Relaxed);
}

fn is_english() -> bool {
    ENGLISH.load(Relaxed)
}

/// Both apostrophes are used.
fn straight(text: &str) -> String {
    text.replace('’', "'")
}

fn fill(text: &str, values: &[&dyn Display]) -> String {
    let mut parts = text.split("{}");
    let mut said = parts.next().unwrap_or_default().to_string();
    for (i, part) in parts.enumerate() {
        if let Some(value) = values.get(i) {
            said += &value.to_string();
        }
        said += part;
    }
    said
}

/// A sentence of the code with its values, in the language of the person. See [`said!`].
pub fn say(french: &str, values: &[&dyn Display]) -> String {
    let english = is_english().then(|| TABLE.sentences.get(french)).flatten();
    english.map_or_else(|| fill(french, values), |text| typeset(&fill(text, values)))
}

/// With the apostrophe of books, and areas that stay on one line.
fn typeset(text: &str) -> String {
    text.replace('\'', "\u{2019}").replace(" m²", "\u{a0}m²")
}

/// `said!("Il manque un mur autour de « {} »", name)`.
macro_rules! said {
    ($text:literal $(, $value:expr)* $(,)?) => {
        $crate::texts::say($text, &[$(&$value as &dyn std::fmt::Display),*])
    };
}
pub(crate) use said;

/// The name of a room, a piece of furniture, a home… as the person reads it. What people named
/// themselves stays as they wrote it.
pub fn name(french: &str) -> String {
    if is_english() {
        typeset(&english_name(french))
    } else {
        french.into()
    }
}

fn english_name(french: &str) -> String {
    let known = |name: &str| {
        let name = straight(name);
        TABLE.names.get(&name).cloned().or_else(|| {
            // `cuisine`, the second half of `Séjour / cuisine`.
            let found = TABLE.names.get(&capital(&name))?;
            Some(found.to_lowercase())
        })
    };
    if let Some(name) = known(french) {
        return name;
    }
    if french.contains(" / ") {
        let parts: Vec<String> = french.split(" / ").map(english_name).collect();
        return parts.join(" / ");
    }
    if let Some(file) = french.strip_prefix("Importé de ") {
        return format!("Imported from {file}");
    }
    if let Some(title) = home(french) {
        return title;
    }
    if let Some(floor) = french.strip_suffix("e étage")
        && let Ok(floor) = floor.parse::<u32>()
    {
        return format!("{} floor", ordinal(floor));
    }
    // `Chambre 2`.
    match french.rsplit_once(' ') {
        Some((name, number)) if number.bytes().all(|b| b.is_ascii_digit()) => {
            known(name).map_or(french.into(), |name| format!("{name} {number}"))
        }
        _ => french.into(),
    }
}

/// `T3 65 m²`, the title that a home gets when nobody named it.
fn home(french: &str) -> Option<String> {
    let mut words = french.split(' ');
    let (kind, area) = (words.next()?, words.next()?.parse::<u32>().ok()?);
    if words.next() != Some("m²") || words.next().is_some() {
        return None;
    }
    let kind = match kind {
        "Studio" | "Loft" | "Villa" | "Duplex" => kind.into(),
        "Maison" => "House".into(),
        _ => {
            let rooms: u32 = kind.strip_prefix('T')?.parse().ok()?;
            format!("{rooms}-room apartment")
        }
    };
    Some(format!("{kind}, {area} m²"))
}

fn ordinal(n: u32) -> String {
    let end = match (n % 10, n % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{n}{end}")
}

pub fn capital(name: &str) -> String {
    let mut letters = name.chars();
    let first = letters.next().map(|c| c.to_uppercase().to_string());
    first.unwrap_or_default() + letters.as_str()
}

/// The title of a home. One on several levels is no apartment.
pub fn title(french: &str, levels: usize) -> String {
    let title = name(french);
    if levels > 1 {
        title.replace("-room apartment", "-room home")
    } else {
        title
    }
}

/// Numbers as people read them: `4,2` or `4.2`.
pub fn decimal(value: f32) -> String {
    let text = format!("{value:.1}");
    if is_english() {
        text
    } else {
        text.replace('.', ",")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::path::Path;

    fn read(path: &str) -> String {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        std::fs::read_to_string(root.join(path)).unwrap()
    }

    /// The code of this crate, without its tests nor its comments.
    fn sources() -> Vec<(String, String)> {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let files = std::fs::read_dir(folder)
            .unwrap()
            .map(|f| f.unwrap().path());
        let files = files.filter(|p| p.extension().is_some_and(|e| e == "rs"));
        files
            .map(|path| {
                let text = std::fs::read_to_string(&path).unwrap();
                let code = text.split("#[cfg(test)]\nmod tests").next().unwrap();
                let lines = code.lines().filter(|l| !l.trim_start().starts_with("//"));
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                (name, lines.collect::<Vec<_>>().join("\n"))
            })
            .collect()
    }

    /// Literals of a source, with whether each one is the text of `said!`.
    fn literals(code: &str) -> Vec<(String, bool)> {
        let mut found = Vec::new();
        let mut rest = code;
        while let Some(start) = rest.find('"') {
            let before = rest[..start].trim_end();
            let mut end = start + 1;
            let bytes = rest.as_bytes();
            // The character '"' is no text.
            if before.ends_with('\'') || before.ends_with("b'") {
                rest = &rest[start + 1..];
                continue;
            }
            while bytes[end] != b'"' {
                end += if bytes[end] == b'\\' { 2 } else { 1 };
            }
            let text = &rest[start + 1..end];
            found.push((text.to_string(), before.ends_with("said!(")));
            rest = &rest[end + 1..];
        }
        found
    }

    fn is_french(text: &str) -> bool {
        text.chars().any(|c| "éèêàâçîïôùûœÉÀŒ’«".contains(c))
            || [
                " le ", " la ", " les ", " un ", " une ", " de ", "Ce ", "Cette ",
            ]
            .iter()
            .any(|word| text.contains(word))
    }

    #[test]
    fn every_sentence_of_the_code_has_an_english_version() {
        let mut missing = Vec::new();
        let mut used = Vec::new();
        for (file, code) in sources() {
            for (text, said) in literals(&code) {
                // `{n}e étage` is a name with a number.
                let name = text.replace("{n}", "2").replace("{}", "2");
                if said {
                    match TABLE.sentences.get(&text) {
                        None => missing.push(format!("{file}: {text}")),
                        Some(english) => {
                            let holes = |s: &str| s.matches("{}").count();
                            assert_eq!(holes(&text), holes(english), "{text}");
                        }
                    }
                    used.push(text);
                } else if is_french(&text)
                    && !["texts.rs", "words.rs"].contains(&file.as_str())
                    && !text.ends_with('’')
                    && english_name(&name) == name
                {
                    missing.push(format!("{file}, not translated: {text}"));
                }
            }
        }
        assert!(used.len() > 40, "{}", used.len());
        assert!(missing.is_empty(), "{}", missing.join("\n"));
        let kept = TABLE.sentences.keys().filter(|text| !used.contains(text));
        assert_eq!(
            kept.collect::<Vec<_>>(),
            Vec::<&String>::new(),
            "no longer said"
        );
    }

    /// Every name that the files of the app hold.
    #[test]
    fn every_name_has_an_english_version() {
        let json = |path: &str| serde_json::from_str::<Value>(&read(path)).unwrap();
        let mut names: Vec<String> = Vec::new();
        let mut add = |value: &Value| names.push(value.as_str().unwrap().into());
        let all = |value: &Value| value.as_array().cloned().unwrap_or_default();
        let book = json("assets/models/families.json");
        book["pieces"]
            .as_object()
            .unwrap()
            .values()
            .for_each(&mut add);
        for family in all(&book["families"]) {
            add(&family["name"]);
            all(&family["models"]).iter().for_each(|m| add(&m["name"]));
        }
        all(&json("assets/textures/moods.json")["moods"])
            .iter()
            .for_each(|mood| add(&mood["name"]));
        for sky in all(&json("assets/environments/sources.json")) {
            if let Some(view) = sky.get("view") {
                add(&view["name"]);
            }
        }
        for card in all(&json("scenes/catalogue/index.json")) {
            add(&card["title"]);
            add(&card["about"]);
            let plan = json(&format!(
                "scenes/catalogue/{}.plan.json",
                card["id"].as_str().unwrap()
            ));
            let levels = all(&plan["levels"]);
            levels.iter().for_each(|level| add(&level["name"]));
            for level in levels.iter().chain([&plan]) {
                all(&level["rooms"]).iter().for_each(|r| add(&r["name"]));
            }
        }
        // The names that one gives on the plan, and those that the reader finds.
        let bench = read("mac/Sources/Bench.swift");
        let list = bench.split("static let names = [").nth(1).unwrap();
        let list = list.split(']').next().unwrap();
        names.extend(literals(list).into_iter().map(|(text, _)| text));
        let words = &sources()
            .into_iter()
            .find(|(file, _)| file == "words.rs")
            .unwrap()
            .1;
        let found = literals(words).into_iter().map(|(text, _)| text);
        names.extend(
            found.filter(|t| t.starts_with(|c: char| c.is_uppercase()) && !t.contains('{')),
        );
        let same = ["Studio", "Dressing", "Mezzanine", "Loft", "Garage"];
        let plants = ["Ficus", "Monstera", "Dracaena", "Strelitzia"];
        let missing: Vec<_> = names
            .iter()
            .filter(|name| english_name(name) == **name)
            .filter(|name| !same.contains(&name.as_str()) && !plants.contains(&name.as_str()))
            .collect();
        assert!(names.len() > 200 && missing.is_empty(), "{missing:#?}");
        let left = names.iter().map(|name| (name, english_name(name)));
        let left: Vec<_> = left
            .filter(|(_, english)| is_french(english) && english != "Bouclé")
            .collect();
        assert!(left.is_empty(), "{left:#?}");
    }

    #[test]
    fn names_are_translated_with_their_numbers_and_parts() {
        for (french, english) in [
            ("Chambre 2", "Bedroom 2"),
            ("Séjour / cuisine", "Living room / kitchen"),
            ("Séjour / Cuisine", "Living room / Kitchen"),
            ("Salle d’eau", "Shower room"),
            ("Salle d'eau 2", "Shower room 2"),
            ("3e étage", "3rd floor"),
            ("T5 132 m²", "5-room apartment, 132 m²"),
            ("Maison 90 m²", "House, 90 m²"),
            ("Importé de plan.pdf", "Imported from plan.pdf"),
            ("Chez Zoé", "Chez Zoé"),
            ("", ""),
        ] {
            assert_eq!(english_name(french), english);
            // French is the language until another one is chosen.
            assert_eq!(name(french), french);
        }
        assert_eq!(
            said!("Un espace de {} n'a pas de nom", "4 m²"),
            "Un espace de 4 m² n'a pas de nom"
        );
    }
}
