//! The text of a plan: room names, written areas and scale.
use serde::{Deserialize, Serialize};

/// A word and its box, in pixels of the page.
#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Word {
    pub text: String,
    pub low: [f32; 2],
    pub high: [f32; 2],
}

/// A room named on the drawing.
#[derive(Clone, Debug)]
pub struct Label {
    pub name: String,
    pub at: [f32; 2],
    /// Area written right below or beside the name.
    pub area: Option<f32>,
}

/// Areas listed beside the drawing.
#[derive(Clone, Serialize, Deserialize, Default, Debug)]
pub struct Table(pub Vec<Listed>);

#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Listed {
    pub name: String,
    pub area: f32,
}

impl Table {
    /// Area of a space, from its own line or from the lines of its parts.
    pub fn area(&self, name: &str) -> Option<f32> {
        let sorted = |name: &str| {
            let mut parts: Vec<String> = name.split(" / ").map(String::from).collect();
            parts.sort();
            parts
        };
        let parts = sorted(name);
        if let Some(line) = self.0.iter().find(|line| sorted(&line.name) == parts) {
            return Some(line.area);
        }
        // Each part once, whether listed alone or with others.
        let mut left = parts.clone();
        let mut total = 0.0;
        for Listed { name, area } in &self.0 {
            let listed = sorted(name);
            if listed.iter().all(|part| left.contains(part)) {
                left.retain(|part| !listed.contains(part));
                total += area;
            }
        }
        left.is_empty().then_some(total)
    }
}

fn plain(text: &str) -> String {
    let mut out = String::new();
    for c in text.to_lowercase().chars() {
        let c = match c {
            'à' | 'â' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'î' | 'ï' => 'i',
            'ô' | 'ö' => 'o',
            'ù' | 'û' | 'ü' => 'u',
            // The Cyrillic one, that the recognition of text sees in `WC`.
            'ç' | 'с' => 'c',
            c if c.is_ascii_alphanumeric() => c,
            _ => ' ',
        };
        if c != ' ' || !out.ends_with(' ') {
            out.push(c);
        }
    }
    out.trim().into()
}

/// Rank of the levels under the roof.
pub const ATTIC: i32 = 80;

/// A level of a home, as the title of a drawing names it.
#[derive(Clone, Debug, PartialEq)]
pub struct Storey {
    /// Zero on the ground.
    pub rank: i32,
    pub name: String,
}

/// `PLAN DU REZ-DE-CHAUSSEE`, `R+1`, `2ème étage`, `Combles`.
pub fn storey(text: &str) -> Option<Storey> {
    let signs = text.to_lowercase().replace('+', " plus ");
    let text = plain(&signs);
    if text.chars().count() > 36 || text.contains("surface") || text.contains("vide") {
        return None;
    }
    let words: Vec<&str> = text.split(' ').collect();
    let has = |word: &str| words.contains(&word);
    let named = |rank: i32, name: &str| {
        Some(Storey {
            rank,
            name: name.into(),
        })
    };
    let floor = |n: i32| match n {
        0 => named(0, "Rez-de-chaussée"),
        1 => named(1, "1er étage"),
        n => named(n, &format!("{n}e étage")),
    };
    if text.contains("sous sol") {
        return named(-1, "Sous-sol");
    }
    if has("rdc") || text.contains("rez de") || text == "r d c" {
        return named(0, "Rez-de-chaussée");
    }
    if let Some(i) = words.windows(2).position(|w| w == ["r", "plus"]) {
        return floor(
            words
                .get(i + 2)?
                .parse()
                .ok()
                .filter(|n| (1..=40).contains(n))?,
        );
    }
    // As the British count: the first floor is above the ground one.
    if has("floor") {
        let above = [("first", 1), ("second", 2), ("third", 3)];
        let above = above.iter().find(|(word, _)| has(word));
        return match above {
            Some((_, number)) => floor(*number),
            None if has("ground") => floor(0),
            None if has("upper") => named(1, "Étage"),
            None => None,
        };
    }
    if has("basement") {
        return named(-1, "Sous-sol");
    }
    if has("attic") {
        return named(90, "Grenier");
    }
    if has("etage") {
        let ordinals = [
            (1, "premier"),
            (2, "deuxieme"),
            (2, "second"),
            (3, "troisieme"),
        ];
        let spelled = ordinals.iter().find(|(_, word)| has(word)).map(|(n, _)| *n);
        let counted = words.iter().find_map(|word| {
            let digits = word.trim_end_matches(|c: char| c.is_ascii_alphabetic());
            let end = &word[digits.len()..];
            let number = digits
                .parse::<i32>()
                .ok()
                .filter(|n| (0..=60).contains(n))?;
            ["", "e", "er", "eme", "nd", "nde"]
                .contains(&end)
                .then_some(number)
        });
        return match spelled.or(counted) {
            Some(number) => floor(number),
            None => named(1, "Étage"),
        };
    }
    if has("combles") || has("comble") {
        return named(ATTIC, "Combles");
    }
    if has("grenier") {
        return named(90, "Grenier");
    }
    if has("mezzanine") {
        return named(1, "Mezzanine");
    }
    if has("niveau") {
        if has("bas") || has("inferieur") {
            return named(0, "Niveau bas");
        }
        if has("haut") || has("superieur") {
            return named(1, "Niveau haut");
        }
        let number = words.iter().find_map(|word| word.parse::<i32>().ok());
        return named(
            number.filter(|n| (0..=60).contains(n))?,
            &format!("Niveau {}", number?),
        );
    }
    None
}

/// Titles of levels, with their place on the page.
pub fn storeys(words: &[Word]) -> Vec<(Storey, [f32; 2])> {
    let phrases = phrases(words);
    let found = phrases.iter();
    found
        .filter_map(|phrase| Some((storey(&phrase.text)?, phrase.middle())))
        .collect()
}

/// What may follow the name of a room without changing its use.
const WHOSE: [&str; 17] = [
    "suite",
    "parents",
    "parentale",
    "parental",
    "enfants",
    "enfant",
    "amis",
    "invites",
    "etage",
    "rdc",
    "bas",
    "haut",
    "tv",
    "principal",
    "principale",
    "independant",
    "independants",
];

/// The usual name of one room, or nothing when the text is something else.
fn one_room(text: &str) -> Option<String> {
    let text = plain(text);
    let name = text.trim_end_matches(|c: char| c.is_ascii_digit()).trim();
    let number = text[name.len()..].trim();
    // `Grenier aménagé`, `Combles aménageables`.
    let name = name.split(" amenage").next().unwrap_or(name);
    let usual = match name {
        "sejour" | "salon" | "sej" | "piece de vie" | "piece a vivre" | "piece principale"
        | "espace de vie" | "living" | "living room" | "living area" | "lounge" | "family room"
        | "great room" | "sitting room" => "Séjour",
        "studio" => "Studio",
        "salle a manger" | "sam" | "dining" | "dining room" | "dining area" => "Salle à manger",
        "cuisine" | "cuis" | "kitchenette" | "kitch" | "coin cuisine" | "cuisine ouverte"
        | "kitchen" | "open kitchen" => "Cuisine",
        "chambre" | "chb" | "chbre" | "chamb" | "chambre enfant" | "chambre enfants"
        | "chambre ami" | "chambre amis" | "chambre d amis" | "espace nuit" | "bedroom"
        | "guest bedroom" | "guest room" | "kids bedroom" | "kids room" => "Chambre",
        "ch" | "bed" | "br" if !number.is_empty() => "Chambre",
        "suite" | "suite parentale" | "chambre parentale" | "chambre parents"
        | "master bedroom" | "main bedroom" | "primary bedroom" | "master suite"
        | "primary suite" => "Suite parentale",
        "sdb" | "salle de bain" | "salle de bains" | "s d b" | "s de b" | "bains" | "bain"
        | "bathroom" | "bath" | "family bathroom" => "Salle de bain",
        "sde" | "salle d eau" | "s d e" | "s d eau" | "douche" | "salle de douche"
        | "shower room" | "shower" | "ensuite" | "en suite" => "Salle d'eau",
        "wc" | "w c" | "toilettes" | "toilette" | "sanitaires" | "sanitaire" | "toilet"
        | "powder room" | "powder" | "cloakroom" => "WC",
        "entree" | "hall" | "hall d entree" | "vestibule" | "sas" | "sas d entree" | "entry"
        | "entrance" | "entrance hall" | "foyer" => "Entrée",
        "dgt" | "degt" | "dgmt" | "degagement" | "couloir" | "circulation" | "distribution"
        | "distrib" | "hallway" | "corridor" => "Dégagement",
        "palier" | "landing" => "Palier",
        "mezzanine" | "mezz" => "Mezzanine",
        "grenier" | "attic" => "Grenier",
        "comble" | "combles" => "Combles",
        "escalier" | "esc" | "stairs" | "staircase" => crate::draft::STAIRWELL,
        "buanderie" | "buand" | "laundry" | "laundry room" | "utility" | "utility room" => {
            "Buanderie"
        }
        "cellier" | "cel" | "arriere cuisine" | "souillarde" | "pantry" => "Cellier",
        "dressing" | "dress" | "dressing room" | "walk in closet" | "walk in wardrobe" => {
            "Dressing"
        }
        "bureau" | "office" | "home office" | "study" => "Bureau",
        "pl" | "placard" | "closet" | "cupboard" => "Placard",
        "rgt" | "rangement" | "rangt" | "storage" => "Rangement",
        "loggia" | "balcon" | "terrasse" | "jardin" | "patio" | "balcony" | "terrace" | "deck"
        | "garden" => "Extérieur",
        "garage" => "Garage",
        // `Salle d'eau suite`, `Salon TV`, `WC étage`.
        _ => {
            let (known, last) = name.rsplit_once(' ')?;
            return WHOSE.contains(&last).then(|| one_room(known))?;
        }
    };
    Some(if number.is_empty() {
        usual.into()
    } else {
        format!("{usual} {number}")
    })
}

/// `SEJOUR/CUISINE` is one space with two names.
pub fn room_name(text: &str) -> Option<String> {
    let whole = plain(text);
    if whole == "vide" || whole.starts_with("vide sur") || whole.starts_with("vide sejour") {
        return Some(crate::draft::VOID.into());
    }
    let text = text.to_lowercase().replace("walk-in", "walk in");
    let text = text
        .replace([',', '+', '-', '–', '&'], "/")
        .replace(" et ", "/")
        .replace(" and ", "/");
    let parts: Option<Vec<String>> = text
        .split('/')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(one_room)
        .collect();
    parts.filter(|p| !p.is_empty()).map(|p| p.join(" / "))
}

/// A number written with two decimals, and whether square metres follow it.
fn area_of(text: &str) -> Option<(f32, bool)> {
    let text = text.trim().replace(',', ".");
    let text = text.trim_start_matches(|c: char| !c.is_ascii_digit());
    let end = text
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(text.len());
    let (number, unit) = text.split_at(end);
    let (_, decimals) = number.split_once('.')?;
    let squared = plain(&unit.replace(['²', '\u{fffd}'], "2"));
    // The recognition of text takes the small two for a letter.
    let square = matches!(squared.as_str(), "m2" | "m" | "m 2" | "mz" | "m z");
    let value: f32 = number.parse().ok()?;
    ((1..=2).contains(&decimals.len())
        && (0.3..400.0).contains(&value)
        && (square || unit.trim().is_empty()))
    .then_some((value, square))
}

impl Word {
    fn height(&self) -> f32 {
        self.high[1] - self.low[1]
    }
    pub fn middle(&self) -> [f32; 2] {
        [0, 1].map(|i| (self.low[i] + self.high[i]) / 2.0)
    }
    /// Text that runs along the page rather than up it.
    pub fn level(&self) -> bool {
        self.text.chars().count() < 3 || self.high[0] - self.low[0] > self.height()
    }
}

/// Join the words of a line that are a space apart.
fn phrases(words: &[Word]) -> Vec<Word> {
    let mut sorted: Vec<&Word> = words.iter().filter(|w| w.level()).collect();
    sorted.sort_by(|a, b| a.low[0].total_cmp(&b.low[0]));
    let mut phrases: Vec<Word> = Vec::new();
    for word in sorted {
        let next = phrases.iter_mut().find(|p| {
            let (size, gap) = (word.height(), word.low[0] - p.high[0]);
            (p.middle()[1] - word.middle()[1]).abs() < 0.3 * size
                && (p.height() / size - 1.0).abs() < 0.5
                && gap > -0.5 * size
                && gap < 0.7 * size
        });
        match next {
            Some(p) => {
                p.text = format!("{} {}", p.text, word.text);
                p.high[0] = p.high[0].max(word.high[0]);
                p.low[1] = p.low[1].min(word.low[1]);
                p.high[1] = p.high[1].max(word.high[1]);
            }
            None => phrases.push(word.clone()),
        }
    }
    phrases
}

/// Room names with the area written under them, and the table of areas.
pub fn read(words: &[Word]) -> (Vec<Label>, Table) {
    let phrases = phrases(words);
    let mut labels = Vec::new();
    let mut table = Table::default();
    for phrase in &phrases {
        let Some(name) = room_name(&phrase.text) else {
            // `Chambre 1 12,20` in one piece.
            if let Some((name, value)) = phrase.text.rsplit_once(' ')
                && let (Some(name), Some((area, _))) = (room_name(name), area_of(value))
            {
                table.0.push(Listed { name, area });
            }
            continue;
        };
        let size = phrase.height();
        let [x, y] = phrase.middle();
        let area = phrases
            .iter()
            .filter(|p| {
                let below = p.middle()[1] - y;
                below > 0.3 * size
                    && below < 3.0 * size
                    && p.low[0] < phrase.high[0] + size
                    && p.high[0] > phrase.low[0] - size
            })
            .filter_map(|p| area_of(&p.text))
            .find(|(_, square)| *square)
            .map(|(area, _)| area);
        let beside = phrases
            .iter()
            .filter(|p| (p.middle()[1] - y).abs() < 0.4 * size && p.low[0] > phrase.high[0])
            .min_by(|a, b| a.low[0].total_cmp(&b.low[0]))
            .and_then(|p| area_of(&p.text));
        if let (None, Some((area, _))) = (area, beside) {
            // A line of the table, not a name on the drawing.
            table.0.push(Listed { name, area });
            continue;
        }
        labels.push(Label {
            name,
            at: [x, y],
            area,
        });
    }
    (labels, table)
}

/// Denominators of the scales at which homes are printed.
pub const PAPER_SCALES: [u32; 16] = [
    20, 25, 30, 33, 40, 50, 60, 70, 75, 80, 90, 100, 120, 125, 150, 200,
];

/// Denominator of a scale such as 1/50, when it is written.
pub fn paper_scale(words: &[Word]) -> Option<f32> {
    phrases(words).iter().find_map(|phrase| {
        let text: String = phrase.text.chars().filter(|c| !c.is_whitespace()).collect();
        text.char_indices().find_map(|(i, c)| {
            let alone = !text[..i].ends_with(|c: char| c.is_ascii_digit() || c == '/' || c == '.');
            let rest = text[i..]
                .strip_prefix("1/")
                .or(text[i..].strip_prefix("1:"))?;
            let end = rest
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(rest.len());
            let value: u32 = rest[..end].parse().ok()?;
            (c == '1' && alone && !rest[end..].starts_with('/') && PAPER_SCALES.contains(&value))
                .then_some(value as f32)
        })
    })
}

/// Lengths written along dimension lines, in metres, with their place. `453` is in
/// centimetres and `4,53` in metres.
pub fn dimensions(words: &[Word]) -> Vec<(f32, &Word)> {
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    words
        .iter()
        .filter_map(|word| {
            let text = word.text.trim_end_matches("m").replace(',', ".");
            let metres = match text.split_once('.') {
                Some((whole, part)) => {
                    (digits(whole) && digits(part) && part.len() == 2 && whole.len() < 3)
                        .then(|| text.parse::<f32>().ok())??
                }
                None => {
                    ((2..=4).contains(&text.len()) && digits(&text) && !text.starts_with('0'))
                        .then(|| text.parse::<f32>().ok())??
                        / 100.0
                }
            };
            (0.6..15.0).contains(&metres).then_some((metres, word))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plans_may_be_in_english() {
        for (text, name) in [
            ("LIVING ROOM / KITCHEN", "Séjour / Cuisine"),
            ("Bedroom 2", "Chambre 2"),
            ("Bed 1", "Chambre 1"),
            ("Primary bedroom", "Suite parentale"),
            ("Walk-in closet", "Dressing"),
            ("Laundry", "Buanderie"),
            ("Shower room", "Salle d'eau"),
            ("Entrance hall", "Entrée"),
        ] {
            assert_eq!(room_name(text).as_deref(), Some(name), "{text}");
        }
        let rank = |text| storey(text).map(|s| s.rank);
        assert_eq!(rank("Ground floor plan"), Some(0));
        assert_eq!(rank("FIRST FLOOR"), Some(1));
        assert_eq!(rank("Floor area 92 m2"), None);
    }

    #[test]
    fn titles_of_levels_are_told_from_other_words() {
        let rank = |text: &str| storey(text).map(|s| (s.rank, s.name));
        let named = |rank: i32, name: &str| Some((rank, name.to_string()));
        assert_eq!(rank("PLAN DU REZ-DE-CHAUSSÉE"), named(0, "Rez-de-chaussée"));
        assert_eq!(rank("Plan RDC"), named(0, "Rez-de-chaussée"));
        assert_eq!(rank("R+1"), named(1, "1er étage"));
        assert_eq!(rank("Etage"), named(1, "Étage"));
        assert_eq!(rank("2ème étage"), named(2, "2e étage"));
        assert_eq!(rank("Étage 3"), named(3, "3e étage"));
        assert_eq!(rank("COMBLES AMÉNAGÉS"), named(80, "Combles"));
        assert_eq!(rank("Sous-sol"), named(-1, "Sous-sol"));
        assert_eq!(rank("Niveau haut"), named(1, "Niveau haut"));
        assert_eq!(rank("Surface RDC"), None);
        assert_eq!(rank("Chambre 1"), None);
        for (text, name) in [
            ("STUDIO / CUISINE", "Studio / Cuisine"),
            ("Pièce principale", "Séjour"),
            ("Salle d'eau suite", "Salle d'eau"),
            ("SALON TV", "Séjour"),
            ("WC étage", "WC"),
            ("Chambre parents", "Suite parentale"),
        ] {
            assert_eq!(room_name(text).as_deref(), Some(name), "{text}");
        }
        assert_eq!(room_name("Surface habitable"), None);
        assert_eq!(
            room_name("Vide / Séjour").as_deref(),
            Some("Vide sur séjour")
        );
        assert_eq!(
            room_name("VIDE SUR SALON").as_deref(),
            Some("Vide sur séjour")
        );
        assert_eq!(room_name("Mezzanine").as_deref(), Some("Mezzanine"));
        assert_eq!(room_name("GRENIER AMÉNAGÉ").as_deref(), Some("Grenier"));
        assert_eq!(
            room_name("Combles aménageables").as_deref(),
            Some("Combles")
        );
    }

    #[test]
    fn room_names_of_sales_plans_are_understood() {
        for (text, name) in [
            ("SEJOUR/CUISINE", Some("Séjour / Cuisine")),
            ("CH. 2", Some("Chambre 2")),
            ("Ch.", None),
            ("DGT.", Some("Dégagement")),
            ("Salle d'eau", Some("Salle d'eau")),
            ("LIMITE DE CARRELAGE", None),
            ("SdB", Some("Salle de bain")),
            (
                "Entrée / Séjour / Cuisine",
                Some("Entrée / Séjour / Cuisine"),
            ),
        ] {
            assert_eq!(room_name(text).as_deref(), name, "{text}");
        }
    }

    #[test]
    fn areas_and_scales_are_told_from_dimensions_and_dates() {
        assert_eq!(area_of("S: 11.23 m²"), Some((11.23, true)));
        assert_eq!(area_of("12,20"), Some((12.2, false)));
        assert_eq!(area_of("24.07 mz"), Some((24.07, true)));
        assert_eq!(area_of("289"), None);
        assert_eq!(area_of("6,51 abc"), None);
        let word = |text: &str| Word {
            text: text.into(),
            low: [0.0; 2],
            high: [10.0, 5.0],
        };
        assert_eq!(paper_scale(&[word("Ech:1/50e")]), Some(50.0));
        assert_eq!(paper_scale(&[word("11/50/2024"), word("31/50")]), None);
    }

    #[test]
    fn open_spaces_add_up_their_areas() {
        let line = |(name, area): (&str, f32)| Listed {
            name: name.into(),
            area,
        };
        let table = Table(
            [("Séjour / Cuisine", 22.0), ("Entrée", 4.0)]
                .map(line)
                .into(),
        );
        assert_eq!(table.area("Cuisine / Entrée / Séjour"), Some(26.0));
        assert_eq!(table.area("Cuisine"), None);
    }
}
