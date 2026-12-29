//! Plans being imported: for each level of the home, the file as it was given, its page as an
//! image, and the drawing that the person corrects. Everything stays in Lumen's own folder.
use crate::texts::said;
use crate::{
    climbs,
    draft::{self, Check, Part},
    homes::{Card, Homes, Origin, is_name, name_of},
    page::{self, Raster},
    reader::{self, Drawing, Sketch},
    words,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

/// More levels than any home that an agency sells.
const MOST_LEVELS: usize = 8;

#[derive(Clone, Serialize, Deserialize)]
pub struct Import {
    pub id: String,
    /// Name of the first file, as given.
    pub file: String,
    /// Empty until the person chooses one.
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub house: bool,
    /// Grows with each new image.
    pub edition: u64,
    /// The lowest first.
    pub levels: Vec<Level>,
}

/// A level of the home and the page that shows it.
#[derive(Clone, Serialize, Deserialize)]
pub struct Level {
    /// Tells its files from those of the other levels, whatever their order.
    pub key: u32,
    pub name: String,
    pub file: String,
    pub page: u32,
    pub pages: u32,
    /// Clockwise turn that makes the walls straight, in degrees.
    #[serde(default)]
    pub turn: f32,
    pub width: usize,
    pub height: usize,
    /// Changes with the image.
    pub edition: u64,
    #[serde(default = "usual_ceiling")]
    pub ceiling: f32,
    /// Metres by which the person moved it over the level below.
    #[serde(default)]
    pub shift: [f32; 2],
    pub sketch: Sketch,
}

/// Plans imported before homes had levels.
fn on_levels(mut import: Value) -> Value {
    if import.get("levels").is_none()
        && let Some(old) = import.as_object().cloned()
    {
        let mut level = json!({"key": 0, "name": usual_name(0)});
        let kept = [
            "file", "page", "pages", "turn", "width", "height", "edition", "ceiling", "sketch",
        ];
        for key in kept {
            if let Some(value) = old.get(key) {
                level[key] = value.clone();
            }
        }
        import["levels"] = json!([level]);
    }
    import
}

fn usual_name(rank: usize) -> String {
    match rank {
        0 => "Rez-de-chaussée".into(),
        1 => "Étage".into(),
        n => format!("{n}e étage"),
    }
}

fn usual_ceiling() -> f32 {
    2.5
}

fn now() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |d| d.as_millis() as u64)
}

/// What the app sends after each correction.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Correction {
    pub title: String,
    pub house: bool,
    /// Every level, in the order that the person gave them.
    pub levels: Vec<CorrectedLevel>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CorrectedLevel {
    pub key: u32,
    pub name: String,
    pub ceiling: f32,
    pub shift: [f32; 2],
    pub sketch: Sketch,
}

fn parts<'a>(import: &'a Import, names: &'a [String]) -> Vec<Part<'a>> {
    let levels = import.levels.iter().enumerate();
    levels
        .map(|(place, level)| Part {
            name: names.get(place).map_or("", String::as_str),
            ceiling: level.ceiling,
            shift: level.shift,
            sketch: &level.sketch,
        })
        .collect()
}

/// The name of the level above another one.
fn name_above(below: Option<&Level>) -> String {
    let Some(below) = below else {
        return usual_name(0);
    };
    match words::storey(&below.name).map(|s| s.rank) {
        Some(rank @ 1..60) => format!("{}e étage", rank + 1),
        Some(-1) => usual_name(0),
        _ => usual_name(1),
    }
}

/// A name that no level has yet.
fn free(import: &Import, name: String) -> String {
    let taken = |name: &str| import.levels.iter().any(|l| l.name == name);
    let numbered = (2..).map(|n| format!("{name} {n}"));
    let mut names = std::iter::once(name.clone()).chain(numbered);
    names.find(|name| !taken(name)).unwrap_or_default()
}

pub struct Imports {
    folder: PathBuf,
    homes: Arc<Homes>,
}

impl Imports {
    pub fn new(data: &Path, homes: Arc<Homes>) -> Self {
        Self {
            folder: data.join("imports"),
            homes,
        }
    }

    fn place(&self, id: &str) -> Result<PathBuf> {
        ensure!(is_name(id), said!("Nom de plan invalide"));
        Ok(self.folder.join(id))
    }

    pub fn get(&self, id: &str) -> Result<Import> {
        let path = self.place(id)?.join("import.json");
        let text = std::fs::read(path)
            .ok()
            .context(said!("Ce plan n'existe pas"))?;
        let import = serde_json::from_slice(&text).map(on_levels);
        let import: Import = import
            .and_then(serde_json::from_value)
            .context(said!("Ce plan est illisible"))?;
        ensure!(!import.levels.is_empty(), said!("Ce plan est illisible"));
        Ok(import)
    }

    fn save(&self, import: &Import) -> Result<()> {
        let folder = self.place(&import.id)?;
        let fresh = folder.join("import.new");
        std::fs::write(&fresh, serde_json::to_vec(import)?)?;
        Ok(std::fs::rename(fresh, folder.join("import.json"))?)
    }

    /// Every import, the latest first.
    pub fn list(&self) -> Vec<Import> {
        let entries = std::fs::read_dir(&self.folder).into_iter().flatten();
        let mut found: Vec<Import> = entries
            .filter_map(|entry| self.get(entry.ok()?.file_name().to_str()?).ok())
            .collect();
        found.sort_by_key(|import| std::cmp::Reverse(import.edition));
        found
    }

    /// Keep a new file, and read the page of it that the app has drawn.
    pub fn add(&self, original: &Path, raster: Raster) -> Result<Import> {
        let file = original
            .file_name()
            .map_or("Plan".into(), |name| name.to_string_lossy().into_owned());
        let stem = Path::new(&file)
            .file_stem()
            .map_or(String::new(), |stem| stem.to_string_lossy().into_owned());
        let name = name_of(&stem);
        let free = |id: &str| !self.folder.join(id).exists() && self.homes.plan(id).is_err();
        let id = std::iter::once(name.clone())
            .chain((2..).map(|n| format!("{name}-{n}")))
            .find(|id| free(id))
            .context(said!("Trop de plans portent ce nom"))?;
        let folder = self.place(&id)?;
        std::fs::create_dir_all(&folder)?;
        let import = Import {
            id,
            file: file.clone(),
            title: String::new(),
            house: false,
            edition: 0,
            levels: Vec::new(),
        };
        let read = self.read(import, original, &file, raster, 0.0);
        if read.is_err() {
            // This folder was made a moment ago for this file alone.
            let _ = std::fs::remove_dir_all(&folder);
        }
        read
    }

    /// Add the levels that a page shows. What it shows of the levels already there is left out.
    fn read(
        &self,
        mut import: Import,
        original: &Path,
        file: &str,
        raster: Raster,
        turn: f32,
    ) -> Result<Import> {
        let folder = self.place(&import.id)?;
        let (number, pages) = (raster.page, raster.pages);
        let fresh = folder.join("page.new");
        let page = page::open(raster, turn, &fresh)?;
        let mut drawings = reader::read(&page);
        let same = |l: &&Level| l.file == file && l.page == number && (l.turn - turn).abs() < 0.01;
        let known: Vec<[f32; 4]> = import
            .levels
            .iter()
            .filter(same)
            .map(|l| reader::around(&l.sketch.walls))
            .collect();
        let is_new = |drawing: &Drawing| {
            let [l, t, r, d] = reader::around(&drawing.sketch.walls);
            let mut known = known.iter();
            known.all(|[kl, kt, kr, kd]| l >= *kr || *kl >= r || t >= *kd || *kt >= d)
        };
        if drawings.iter().any(is_new) {
            drawings.retain(is_new);
        } else {
            drawings.truncate(1);
        }
        let room = MOST_LEVELS.saturating_sub(import.levels.len());
        ensure!(
            room > 0,
            said!("Ce logement a déjà {} niveaux", MOST_LEVELS)
        );
        drawings.truncate(room);
        import.edition = now();
        let before = import.levels.len();
        let entered = import.levels.iter().any(|l| l.sketch.has_entrance());
        for Drawing { mut sketch, storey } in drawings {
            if entered {
                sketch.close_entrance();
            }
            let key = import.levels.iter().map(|l| l.key + 1).max().unwrap_or(0);
            let (first, second) = self.files(&import.id, key)?;
            std::fs::copy(original, first).context(said!("Ce fichier ne peut pas être copié"))?;
            std::fs::copy(&fresh, second)?;
            let name = storey.map_or_else(|| name_above(import.levels.last()), |s| s.name);
            import.levels.push(Level {
                key,
                name: free(&import, name),
                file: file.into(),
                page: number,
                pages,
                turn,
                width: page.width,
                height: page.height,
                edition: import.edition,
                ceiling: usual_ceiling(),
                shift: [0.0; 2],
                sketch,
            });
        }
        std::fs::remove_file(fresh)?;
        let first = before.saturating_sub(1);
        self.lift(&mut import, first);
        self.save(&import)?;
        Ok(import)
    }

    /// Look for what a level needs under another one, or under the roof: stairs and slopes.
    /// Nobody waits for them, so whatever goes wrong is left to the person.
    fn lift(&self, import: &mut Import, first: usize) {
        let top = import.levels.len() - 1;
        for place in first..top {
            if !import.levels[place].sketch.stairs.is_empty() {
                continue;
            }
            let found = self
                .files(&import.id, import.levels[place].key)
                .and_then(|(_, picture)| page::ink(&picture))
                .map(|ink| climbs::find(&ink, &import.levels[place].sketch))
                .and_then(|found| draft::climbing(&parts(import, &[]), place, &found));
            import.levels[place].sketch.stairs = found.unwrap_or_default();
        }
        let slopes = draft::attic(&parts(import, &[])).ok().flatten();
        let level = &mut import.levels[top];
        if top > 0 && level.sketch.roof.is_none() && !level.sketch.walls.is_empty() {
            let title = words::storey(&level.name).map(|s| s.rank);
            let usual = || {
                let attic = title.is_some_and(|rank| rank >= words::ATTIC);
                attic.then(|| draft::usual_roof(&level.sketch))
            };
            let found = slopes.or_else(usual);
            level.sketch.roof = found;
        }
    }

    /// Read another page for a level, or the same one turned. The corrections made to this
    /// level are lost.
    pub fn read_again(&self, id: &str, key: u32, raster: Raster, turn: f32) -> Result<Import> {
        ensure!(turn.is_finite(), said!("Cet angle est impossible"));
        let turn = turn.rem_euclid(360.0);
        let folder = self.place(id)?;
        let mut import = self.get(id)?;
        let place = import.levels.iter().position(|l| l.key == key);
        let place = place.context(said!("Ce niveau n'existe pas"))?;
        let (number, pages) = (raster.page, raster.pages);
        let fresh = folder.join("page.new");
        let page = page::open(raster, turn, &fresh)?;
        std::fs::rename(fresh, self.files(id, key)?.1)?;
        // The drawing of this level is the one that stands where it was.
        let before = reader::around(&import.levels[place].sketch.walls);
        let far = |drawing: &Drawing| {
            let now = reader::around(&drawing.sketch.walls);
            (0..4).map(|i| (now[i] - before[i]).abs()).sum::<f32>()
        };
        let drawings = reader::read(&page).into_iter();
        let drawing = drawings.min_by(|a, b| far(a).total_cmp(&far(b)));
        import.edition = now();
        let level = &mut import.levels[place];
        (level.page, level.pages, level.turn) = (number, pages, turn);
        (level.width, level.height) = (page.width, page.height);
        level.edition = import.edition;
        level.sketch = drawing.map(|d| d.sketch).unwrap_or_default();
        if import.levels[..place]
            .iter()
            .any(|l| l.sketch.has_entrance())
        {
            import.levels[place].sketch.close_entrance();
        }
        self.lift(&mut import, place);
        self.save(&import)?;
        Ok(import)
    }

    /// Add the levels shown by a page of a new file, or of that of a level.
    pub fn add_page(
        &self,
        id: &str,
        original: &Path,
        file: &str,
        raster: Raster,
    ) -> Result<Import> {
        self.read(self.get(id)?, original, file, raster, 0.0)
    }

    /// Add a level above another one, between the same outer walls.
    pub fn add_above(&self, id: &str, below: u32) -> Result<Import> {
        let mut import = self.get(id)?;
        ensure!(
            import.levels.len() < MOST_LEVELS,
            said!("Ce logement a déjà {} niveaux", MOST_LEVELS)
        );
        let place = import.levels.iter().position(|l| l.key == below);
        let place = place.context(said!("Ce niveau n'existe pas"))?;
        let key = import.levels.iter().map(|l| l.key + 1).max().unwrap_or(0);
        let (from, to) = (self.files(id, below)?, self.files(id, key)?);
        std::fs::copy(from.0, to.0)?;
        std::fs::copy(from.1, to.1)?;
        let source = &import.levels[place];
        let level = Level {
            key,
            name: free(&import, name_above(import.levels.get(place))),
            shift: [0.0; 2],
            sketch: draft::envelope(&source.sketch)?,
            ..source.clone()
        };
        import.levels.insert(place + 1, level);
        self.lift(&mut import, place);
        self.save(&import)?;
        Ok(import)
    }

    pub fn remove_level(&self, id: &str, key: u32) -> Result<Import> {
        let mut import = self.get(id)?;
        ensure!(
            import.levels.len() > 1,
            said!("Un logement garde au moins un niveau")
        );
        let before = import.levels.len();
        import.levels.retain(|l| l.key != key);
        ensure!(
            import.levels.len() < before,
            said!("Ce niveau n'existe pas")
        );
        self.save(&import)?;
        let (original, picture) = self.files(id, key)?;
        // The plan no longer mentions them: a file left behind does no harm.
        let _ = std::fs::remove_file(original);
        let _ = std::fs::remove_file(picture);
        Ok(import)
    }

    /// The file of a level as it was given, and the image of its page.
    pub fn files(&self, id: &str, key: u32) -> Result<(PathBuf, PathBuf)> {
        let folder = self.place(id)?;
        Ok(match key {
            0 => (folder.join("original"), folder.join("page.png")),
            key => (
                folder.join(format!("original-{key}")),
                folder.join(format!("page-{key}.png")),
            ),
        })
    }

    pub fn correct(&self, id: &str, correction: Correction) -> Result<Import> {
        let mut import = self.get(id)?;
        let sorted = |keys: &mut Vec<u32>| keys.sort_unstable();
        let mut known: Vec<u32> = import.levels.iter().map(|l| l.key).collect();
        let mut given: Vec<u32> = correction.levels.iter().map(|l| l.key).collect();
        sorted(&mut known);
        sorted(&mut given);
        ensure!(known == given, said!("Les niveaux de ce plan ont changé"));
        import.title = correction.title.trim().chars().take(80).collect();
        import.house = correction.house;
        for (place, corrected) in correction.levels.into_iter().enumerate() {
            corrected.sketch.check()?;
            ensure!(
                (2.0..=6.0).contains(&corrected.ceiling),
                said!("La hauteur sous plafond doit être comprise entre 2 et 6 m")
            );
            ensure!(
                corrected
                    .shift
                    .iter()
                    .all(|v| v.is_finite() && v.abs() < 100.0),
                said!("Ce décalage est impossible")
            );
            let from = import.levels.iter().position(|l| l.key == corrected.key);
            import
                .levels
                .swap(place, from.context(said!("Ce niveau n'existe pas"))?);
            let level = &mut import.levels[place];
            level.name = corrected.name.trim().chars().take(40).collect();
            (level.ceiling, level.shift) = (corrected.ceiling, corrected.shift);
            level.sketch = corrected.sketch;
        }
        self.save(&import)?;
        Ok(import)
    }

    pub fn check(import: &Import) -> Result<Check> {
        let title = if import.title.is_empty() {
            "Plan importé"
        } else {
            &import.title
        };
        // Two levels with one name, or without any, could not be told apart.
        let mut names: Vec<String> = Vec::new();
        for (place, level) in import.levels.iter().enumerate() {
            let base = if level.name.is_empty() {
                usual_name(place)
            } else {
                level.name.clone()
            };
            let numbered = (2..).map(|n| format!("{base} {n}"));
            let mut names_left = std::iter::once(base.clone()).chain(numbered);
            names.extend(names_left.find(|name| !names.contains(name)));
        }
        draft::check(&parts(import, &names), title, import.house)
    }

    /// Furnish the home and add it to those of this computer.
    pub fn publish(&self, id: &str) -> Result<Card> {
        let import = self.get(id)?;
        let levels = import.levels.len();
        let check = Self::check(&import)?;
        if let Some(problem) = check.problems.iter().find(|p| p.blocking) {
            anyhow::bail!("{}", problem.text);
        }
        let title = if import.title.is_empty() {
            format!("{} {:.0} m²", check.kind, check.area)
        } else {
            import.title.clone()
        };
        let mut plan = check.plan;
        plan["name"] = title.as_str().into();
        let card = Card {
            id: import.id,
            title,
            kind: check.kind,
            area: (check.area * 10.0).round() / 10.0,
            rooms: check.main_rooms,
            bedrooms: check.bedrooms,
            about: format!("Importé de {}", import.file),
            main: check.main,
            levels,
            origin: Origin::Imported,
        };
        self.homes
            .publish(&card, &serde_json::to_string_pretty(&plan)?)?;
        Ok(card)
    }

    pub fn remove(&self, id: &str) -> Result<()> {
        let folder = self.place(id)?;
        ensure!(folder.is_dir(), said!("Ce plan n'existe pas"));
        self.homes.remove(id)?;
        Ok(std::fs::remove_dir_all(folder)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plans_imported_before_levels_are_still_read() {
        let old = json!({
            "id": "t3", "file": "T3.pdf", "page": 2, "pages": 4, "turn": 1.5, "width": 900,
            "height": 700, "edition": 12, "title": "Lot 3", "house": true, "ceiling": 2.7,
            "sketch": {"pixels_per_metre": 50.0, "walls": [], "rooms": []},
        });
        let import: Import = serde_json::from_value(on_levels(old)).unwrap();
        assert_eq!((import.levels.len(), import.edition), (1, 12));
        let level = &import.levels[0];
        assert_eq!((level.key, level.page, level.ceiling), (0, 2, 2.7));
        assert_eq!((level.turn, level.sketch.pixels_per_metre), (1.5, 50.0));
        // And what is written now is read back unchanged.
        let again = on_levels(serde_json::to_value(&import).unwrap());
        assert_eq!(again["levels"].as_array().unwrap().len(), 1);
        assert_eq!(import.title, "Lot 3");
    }
}
