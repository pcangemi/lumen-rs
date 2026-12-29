//! The homes that Lumen knows: its catalogue and the plans imported on this Mac.
use crate::texts::said;
use anyhow::{Context, Result, anyhow, ensure};
use lumen_rs::{
    files,
    scene::{self, Change, Choices, PlanDrawing, Railing, Unfit},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
};

/// Take a lock, even after a failure elsewhere: what these locks protect is always whole.
pub fn hold<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A home that has been built, or what someone who knows nothing of Lumen can do about it.
/// The details go to the log.
pub fn built<T>(result: Result<T>) -> Result<T> {
    result.map_err(|e| {
        eprintln!("{e:#}");
        let mut advice: Vec<_> = e
            .downcast_ref::<Unfit>()
            .into_iter()
            .flat_map(|unfit| &unfit.troubles)
            .map(|trouble| crate::draft::advice(trouble.issue))
            .collect();
        advice.dedup();
        if advice.is_empty() {
            return anyhow!(said!(
                "Lumen n'arrive pas à construire ce plan tel qu'il est"
            ));
        }
        anyhow!("{}", advice.join(".\n"))
    })
}

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Catalogue,
    Imported,
}

/// What a card of the catalogue shows.
#[derive(Clone, Serialize, Deserialize)]
pub struct Card {
    pub id: String,
    pub title: String,
    pub kind: String,
    pub area: f32,
    pub rooms: u32,
    pub bedrooms: u32,
    pub about: String,
    /// Index of the living room, which makes the cover.
    #[serde(default)]
    pub main: usize,
    #[serde(default = "one")]
    pub levels: usize,
    #[serde(default = "catalogue")]
    pub origin: Origin,
}
fn one() -> usize {
    1
}
fn catalogue() -> Origin {
    Origin::Catalogue
}

#[derive(Serialize, Deserialize, Default)]
struct Settings {
    #[serde(default)]
    outside: Option<String>,
    #[serde(default)]
    railing: Option<Railing>,
    #[serde(default)]
    mood: Option<String>,
    /// Furniture changed by hand.
    #[serde(default)]
    changes: Vec<Change>,
}

pub struct Homes {
    catalogue: PathBuf,
    imported: PathBuf,
    settings: PathBuf,
    /// Drawings already made, with the edition of their plan.
    drawn: Mutex<HashMap<String, (String, Arc<PlanDrawing>)>>,
    turns: Turns,
}

/// One turn at a time.
#[derive(Default)]
struct Turns {
    state: Mutex<(bool, usize)>,
    free: Condvar,
}

struct Turn<'a>(&'a Turns);

impl Turns {
    fn wait(&self, patient: bool) -> Turn<'_> {
        let mut state = hold(&self.state);
        state.1 += usize::from(!patient);
        while state.0 || (patient && state.1 > 0) {
            state = self
                .free
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
        state.0 = true;
        state.1 -= usize::from(!patient);
        Turn(self)
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        hold(&self.0.state).0 = false;
        self.0.free.notify_all();
    }
}

/// Names become file names, so they hold nothing but letters, digits and dashes.
pub fn is_name(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 80
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// A file name out of any title.
pub fn name_of(title: &str) -> String {
    let mut name = String::new();
    for c in title.to_lowercase().chars() {
        let plain = match c {
            'à' | 'â' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'î' | 'ï' => 'i',
            'ô' | 'ö' => 'o',
            'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            '²' => '2',
            c if c.is_ascii_alphanumeric() => c,
            _ => '-',
        };
        if plain != '-' || !(name.is_empty() || name.ends_with('-')) {
            name.push(plain);
        }
    }
    name.truncate(60);
    let name = name.trim_end_matches('-').to_string();
    if name.is_empty() {
        "logement".into()
    } else {
        name
    }
}

impl Homes {
    pub fn new(data: &Path) -> Self {
        Self {
            catalogue: files::root().join("scenes/catalogue"),
            imported: data.join("homes"),
            settings: data.join("settings"),
            drawn: Mutex::default(),
            turns: Turns::default(),
        }
    }

    pub fn cards(&self) -> Result<Vec<Card>> {
        let index = self.catalogue.join("index.json");
        let text = std::fs::read(&index)
            .with_context(|| format!("Reading the catalogue {}", index.display()))?;
        let mut cards: Vec<Card> = serde_json::from_slice(&text)?;
        let mut own = Vec::new();
        for entry in std::fs::read_dir(&self.imported).into_iter().flatten() {
            let path = entry?.path();
            if path.to_string_lossy().ends_with(".card.json") {
                // A damaged card hides one home, not all of them.
                let card = std::fs::read(&path)
                    .ok()
                    .and_then(|text| serde_json::from_slice::<Card>(&text).ok());
                own.extend(card);
            }
        }
        own.sort_by(|a, b| a.title.cmp(&b.title));
        cards.extend(own);
        Ok(cards)
    }

    pub fn plan(&self, id: &str) -> Result<PathBuf> {
        ensure!(is_name(id), said!("Nom de logement invalide"));
        [&self.imported, &self.catalogue]
            .map(|folder| folder.join(format!("{id}.plan.json")))
            .into_iter()
            .find(|path| path.is_file())
            .context(said!("Ce logement n'existe pas"))
    }

    /// The furnished plan. `patient` requests, for the cards of a list, let the others pass:
    /// each search already uses every core, so homes are furnished one at a time.
    pub fn drawing(&self, id: &str, patient: bool) -> Result<Arc<PlanDrawing>> {
        let (path, edition) = (self.plan(id)?, self.edition(id)?);
        let known = || {
            let drawn = hold(&self.drawn);
            let (last, drawing) = drawn.get(id)?;
            (*last == edition).then(|| drawing.clone())
        };
        if let Some(drawing) = known() {
            return Ok(drawing);
        }
        let _turn = self.turns.wait(patient);
        if let Some(drawing) = known() {
            return Ok(drawing);
        }
        let drawing = Arc::new(built(scene::draw_plan(&path, &self.choices(id).changes))?);
        let entry = (edition.clone(), drawing.clone());
        hold(&self.drawn).insert(id.into(), entry);
        Ok(drawing)
    }

    /// Add or replace an imported home. The plan is furnished first, so that a home which
    /// cannot be furnished never appears in the list.
    pub fn publish(&self, card: &Card, plan: &str) -> Result<()> {
        ensure!(is_name(&card.id), said!("Nom de logement invalide"));
        ensure!(
            !self.in_catalogue(&card.id),
            said!("Un logement du catalogue porte déjà ce nom")
        );
        std::fs::create_dir_all(&self.imported)?;
        let trial = self.imported.join(format!("{}.plan.trial", card.id));
        std::fs::write(&trial, plan)?;
        let drawing = {
            let _turn = self.turns.wait(false);
            // The drawing asks less of a plan than the photographs do.
            built(scene::draw_plan(&trial, &[]).and_then(|drawing| {
                scene::check_plan(&trial)?;
                Ok(drawing)
            }))
        };
        let drawing = match drawing {
            Ok(drawing) => drawing,
            Err(e) => {
                let _ = std::fs::remove_file(&trial);
                return Err(e.context(said!("Lumen n'a pas pu meubler ce plan")));
            }
        };
        std::fs::rename(&trial, self.imported.join(format!("{}.plan.json", card.id)))?;
        let text = serde_json::to_vec_pretty(card)?;
        std::fs::write(self.imported.join(format!("{}.card.json", card.id)), text)?;
        let entry = (self.edition(&card.id)?, Arc::new(drawing));
        hold(&self.drawn).insert(card.id.clone(), entry);
        Ok(())
    }

    pub fn in_catalogue(&self, id: &str) -> bool {
        self.catalogue.join(format!("{id}.plan.json")).is_file()
    }

    /// Forget an imported home. The catalogue stays as it is.
    pub fn remove(&self, id: &str) -> Result<()> {
        ensure!(is_name(id), said!("Nom de logement invalide"));
        for (folder, kind) in [
            (&self.imported, "plan.json"),
            (&self.imported, "card.json"),
            (&self.settings, "json"),
        ] {
            match std::fs::remove_file(folder.join(format!("{id}.{kind}"))) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
        }
        hold(&self.drawn).remove(id);
        Ok(())
    }

    /// What was chosen for a home; the rest is as its plan says.
    pub fn choices(&self, id: &str) -> Choices {
        let text = std::fs::read(self.settings.join(format!("{id}.json")));
        let settings = text
            .ok()
            .and_then(|text| serde_json::from_slice(&text).ok());
        let Settings {
            outside,
            railing,
            mood,
            changes,
        } = settings.unwrap_or_default();
        Choices {
            outside,
            railing,
            mood,
            changes,
        }
    }

    fn choose(&self, id: &str, choices: Choices) -> Result<()> {
        self.plan(id)?;
        let Choices {
            outside,
            railing,
            mood,
            changes,
        } = choices;
        std::fs::create_dir_all(&self.settings)?;
        let path = self.settings.join(format!("{id}.json"));
        let settings = Settings {
            outside,
            railing,
            mood,
            changes,
        };
        Ok(std::fs::write(path, serde_json::to_vec(&settings)?)?)
    }

    /// Change the colours of the whole home.
    pub fn paint(&self, id: &str, mood: &str) -> Result<()> {
        ensure!(
            scene::moods()?.iter().any(|known| known.id == mood),
            said!("Cette ambiance n’existe pas.")
        );
        let mut choices = self.choices(id);
        choices.mood = Some(mood.into());
        self.choose(id, choices)
    }

    /// Change the railings of the stairs.
    pub fn rail(&self, id: &str, railing: Railing) -> Result<()> {
        let mut choices = self.choices(id);
        choices.railing = Some(railing);
        self.choose(id, choices)
    }

    /// Keep what was moved, replaced, added or taken away by hand.
    pub fn furnish(&self, id: &str, changes: Vec<Change>) -> Result<()> {
        let mut choices = self.choices(id);
        choices.changes = changes;
        self.choose(id, choices)
    }

    pub fn look_out(&self, id: &str, outside: &str) -> Result<()> {
        ensure!(
            scene::outsides()?.iter().any(|o| o.id == outside),
            said!("Cette vue n'existe pas")
        );
        let mut choices = self.choices(id);
        choices.outside = Some(outside.into());
        self.choose(id, choices)
    }

    /// Changes whenever the plan or a choice does, so that older photographs are not
    /// shown with the new ones.
    pub fn edition(&self, id: &str) -> Result<String> {
        self.edition_with(id, &self.choices(id))
    }

    pub fn edition_with(&self, id: &str, choices: &Choices) -> Result<String> {
        let mut hasher = DefaultHasher::new();
        std::fs::read(self.plan(id)?)?.hash(&mut hasher);
        let Choices {
            outside,
            railing,
            mood,
            changes,
        } = choices;
        outside.hash(&mut hasher);
        if let Some(railing) = railing {
            railing.hash(&mut hasher);
        }
        if let Some(mood) = mood {
            mood.hash(&mut hasher);
        }
        if !changes.is_empty() {
            serde_json::to_vec(changes)?.hash(&mut hasher);
        }
        Ok(format!("{:016x}", hasher.finish()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plan_that_cannot_be_built_says_what_to_correct() {
        let short = scene::Trouble {
            issue: scene::Issue::StairWithoutLanding,
            at: glam::Vec2::ZERO,
            text: "a stair starts 0.14 m before a wall".into(),
        };
        let unfit = |troubles: Vec<_>| Unfit {
            troubles,
            others: vec!["a chair crosses a wall".into()],
        };
        let said = |unfit: Unfit| {
            let error = anyhow::Error::new(unfit).context("Level \"Étage\"");
            built::<()>(Err(error)).unwrap_err().to_string()
        };
        let twice = said(unfit(vec![short.clone(), short]));
        assert_eq!(
            twice,
            crate::draft::advice(scene::Issue::StairWithoutLanding)
        );
        assert!(said(unfit(Vec::new())).starts_with("Lumen n'arrive pas"));
    }

    #[test]
    fn titles_become_safe_file_names() {
        assert_eq!(
            name_of("T3 à Saint-Étienne, 65 m²"),
            "t3-a-saint-etienne-65-m2"
        );
        assert_eq!(name_of("../../etc"), "etc");
        assert_eq!(name_of("…"), "logement");
        for title in ["Été", "a/b", "  x  ", "É"] {
            assert!(is_name(&name_of(title)), "{title}");
        }
        assert!(!is_name("../plan") && !is_name(""));
    }
}
