//! Furniture changed by hand. One home at a time is open, with its models in memory, so that
//! each move is checked in a moment. What holds is kept at once with the choices of the home.
use crate::homes::{Homes, built};
use crate::texts::{self, capital, said};
use anyhow::{Context, Result};
use glam::Vec2;
use lumen_rs::{
    files,
    scene::{Change, Choices, Obstacle, Refusal, Stand, Standing, Workshop},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::{Arc, mpsc},
};

/// Models that replace each other, and how to call each piece.
#[derive(Clone, Serialize, Deserialize)]
struct Book {
    /// French names, with their article, of the pieces that the arrangement search names.
    pieces: BTreeMap<String, String>,
    families: Vec<Family>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Family {
    id: String,
    /// Among the names of `pieces`.
    piece: String,
    name: String,
    models: Vec<Model>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Model {
    id: String,
    name: String,
    #[serde(default)]
    picture: Option<String>,
    /// Width, depth and height, filled when the book is opened.
    #[serde(default)]
    size: [f32; 3],
}

impl Book {
    fn tracked(workshop: &Workshop) -> Result<Self> {
        let path = files::root().join("assets/models/families.json");
        let text = std::fs::read(&path).with_context(|| format!("Reading {}", path.display()))?;
        let mut book: Self = serde_json::from_slice(&text)?;
        let families = book.families.iter_mut();
        let names = families.flat_map(|f| {
            let models = f.models.iter_mut().map(|m| &mut m.name);
            models.chain([&mut f.name])
        });
        for name in names.chain(book.pieces.values_mut()) {
            *name = texts::name(name);
        }
        let pictures = files::root().join(".runtime/studio/models");
        for model in book.families.iter_mut().flat_map(|f| &mut f.models) {
            let picture = pictures.join(format!("{}.jpg", model.id));
            let size = workshop.size(&model.id);
            model.size = size.with_context(|| said!("Modèle inconnu : {}", model.id))?;
            model.picture = picture.is_file().then(|| picture.display().to_string());
        }
        Ok(book)
    }

    fn family(&self, model: &str) -> Option<&Family> {
        let has = |family: &&Family| family.models.iter().any(|m| m.id == model);
        self.families.iter().find(has)
    }

    /// `le canapé`, from the identifier of a piece or else from its model.
    fn name(&self, id: &str, model: Option<&str>) -> String {
        let digit = |c: char| c.is_ascii_digit() || c == ' ';
        let piece = id.rsplit(": ").next().unwrap_or(id).trim_end_matches(digit);
        let named = self.pieces.get(piece).or_else(|| {
            let family = self.family(model?)?;
            self.pieces.get(&family.piece)
        });
        named.cloned().unwrap_or_else(|| said!("ce meuble"))
    }

    fn explain(&self, refusal: &Refusal) -> String {
        let piece = capital(&self.name(&refusal.item, None));
        match &refusal.because {
            Obstacle::Wall => said!("{} n’a pas la place contre ce mur.", piece),
            Obstacle::Way => said!("{} gênerait un passage ou l’ouverture d’une porte.", piece),
            Obstacle::Outside => said!("{} sortirait de la pièce.", piece),
            Obstacle::Ceiling => said!("{} est trop haut pour cet endroit.", piece),
            Obstacle::Unsteady => said!("{} n’a pas d’appui à cet endroit.", piece),
            Obstacle::Piece(other) => {
                let other = self.name(other, None);
                said!("{} toucherait {}.", piece, other)
            }
        }
    }
}

/// `Canapé`, from `le canapé`, or `Sofa`, from `the sofa`.
fn title(name: &str) -> String {
    let articles = [
        "le ", "la ", "les ", "un ", "une ", "l’", "the ", "a ", "an ",
    ];
    let bare = articles
        .iter()
        .find_map(|article| name.strip_prefix(article));
    capital(bare.unwrap_or(name))
}

struct Bench {
    id: String,
    /// The plan and the mood for which it was opened.
    key: String,
    workshop: Workshop,
    book: Book,
    past: Vec<Vec<Change>>,
    future: Vec<Vec<Change>>,
}

type Ask = Box<dyn FnOnce(&mut Option<Bench>) + Send>;

pub struct Atelier {
    homes: Arc<Homes>,
    asks: mpsc::Sender<Ask>,
}

/// What someone does to a piece.
#[derive(Deserialize)]
pub struct Gesture {
    pub id: String,
    pub level: usize,
    /// The piece; none to add one.
    pub item: Option<String>,
    /// Where it goes; nothing to take it away.
    pub now: Option<Place>,
}

#[derive(Deserialize)]
pub struct Place {
    model: String,
    center: Vec2,
    yaw: f32,
}

impl Atelier {
    pub fn new(homes: Arc<Homes>) -> Result<Self> {
        let (asks, work) = mpsc::channel::<Ask>();
        std::thread::Builder::new()
            .name("atelier".into())
            .stack_size(8 << 20)
            .spawn(move || {
                let mut bench = None;
                for ask in work {
                    ask(&mut bench);
                }
            })?;
        Ok(Self { homes, asks })
    }

    /// Do something with a home, opened first when it is not.
    fn with(
        &self,
        id: &str,
        act: impl FnOnce(&mut Bench) -> Result<Option<String>> + Send + 'static,
    ) -> Result<Value> {
        let path = self.homes.plan(id)?;
        let choices = self.homes.choices(id);
        let bare = Choices {
            mood: choices.mood.clone(),
            ..Choices::default()
        };
        let key = self.homes.edition_with(id, &bare)?;
        let (id, homes) = (id.to_owned(), self.homes.clone());
        let (sender, answer) = mpsc::channel();
        let ask: Ask = Box::new(move |bench| {
            let work = || -> Result<Value> {
                if !matches!(bench, Some(open) if open.id == id && open.key == key) {
                    // The models of the last home leave the memory first.
                    *bench = None;
                    let choices = Choices {
                        changes: choices.changes,
                        ..bare
                    };
                    let workshop = built(Workshop::open(&path, &choices))?;
                    *bench = Some(Bench {
                        book: Book::tracked(&workshop)?,
                        workshop,
                        id: id.clone(),
                        key,
                        past: Vec::new(),
                        future: Vec::new(),
                    });
                }
                let open = bench.as_mut().context(said!("Aucun logement ouvert"))?;
                let before = open.workshop.changes().to_vec();
                let refused = act(open)?;
                if open.workshop.changes() != before {
                    homes.furnish(&id, open.workshop.changes().to_vec())?;
                }
                Ok(open.state(refused))
            };
            drop(sender.send(work()));
        });
        self.asks
            .send(ask)
            .ok()
            .context(said!("L’atelier est fermé"))?;
        answer.recv().context(said!("L’atelier n’a pas répondu"))?
    }

    pub fn open(&self, id: &str) -> Result<Value> {
        self.with(id, |_| Ok(None))
    }

    /// Forget the open home and its models.
    pub fn close(&self) {
        let _ = self.asks.send(Box::new(|bench| *bench = None));
    }

    pub fn change(&self, gesture: Gesture) -> Result<Value> {
        let Gesture {
            id,
            level,
            item,
            now,
        } = gesture;
        self.with(&id, move |bench| {
            let before = bench.workshop.changes().to_vec();
            let item = match (item, &now) {
                (Some(item), _) => item,
                (None, Some(place)) => bench.new_name(&place.model),
                (None, None) => return Ok(None),
            };
            let now = now.map(|place| Stand::new(place.model, place.center, place.yaw));
            let model = now.as_ref().map(|now| now.model.clone());
            let twins = model.map_or_else(Vec::new, |model| bench.twins(level, &item, &model));
            let changes = std::iter::once((item, now)).chain(twins);
            for (item, now) in changes {
                if let Err(refusal) = bench.workshop.change(level, &item, now)? {
                    if bench.workshop.changes() != before {
                        bench.workshop.redo(before)?;
                    }
                    return Ok(Some(bench.book.explain(&refusal)));
                }
            }
            bench.past.push(before);
            bench.future.clear();
            Ok(None)
        })
    }

    pub fn step(&self, id: &str, back: bool) -> Result<Value> {
        self.with(id, move |bench| {
            let now = bench.workshop.changes().to_vec();
            let from = if back {
                &mut bench.past
            } else {
                &mut bench.future
            };
            let Some(changes) = from.pop() else {
                return Ok(None);
            };
            bench.workshop.redo(changes)?;
            let to = if back {
                &mut bench.future
            } else {
                &mut bench.past
            };
            to.push(now);
            Ok(None)
        })
    }

    /// Give the home back the arrangement of Lumen.
    pub fn reset(&self, id: &str) -> Result<Value> {
        self.with(id, |bench| {
            let now = bench.workshop.changes().to_vec();
            if !now.is_empty() {
                bench.workshop.redo(Vec::new())?;
                bench.past.push(now);
                bench.future.clear();
            }
            Ok(None)
        })
    }
}

impl Bench {
    /// The other chairs of a set, when one is replaced: they stay the same.
    fn twins(&self, level: usize, item: &str, model: &str) -> Vec<(String, Option<Stand>)> {
        let standing = self.workshop.standing();
        let piece = standing.iter().find(|s| s.level == level && s.id == item);
        let Some(piece) = piece.filter(|piece| piece.model != model) else {
            return Vec::new();
        };
        let twin = |s: &&Standing| {
            (s.level, s.room, &s.model) == (level, piece.room, &piece.model) && s.id != item
        };
        let twins = standing.iter().filter(twin);
        let stand = |s: &Standing| Stand::new(model.into(), s.center, s.yaw);
        twins.map(|s| (s.id.clone(), Some(stand(s)))).collect()
    }

    /// A name of its own for a new piece, that the others read like those of the arrangement.
    fn new_name(&self, model: &str) -> String {
        let piece = self
            .book
            .family(model)
            .map_or("Piece", |f| f.piece.as_str());
        let standing = self.workshop.standing();
        let known = |name: &String| {
            standing.iter().any(|s| s.id == *name)
                || self.workshop.changes().iter().any(|c| c.item == *name)
        };
        (1..)
            .map(|n| format!("Ajout: {piece} {n}"))
            .find(|name| !known(name))
            .unwrap_or_default()
    }

    fn state(&self, refused: Option<String>) -> Value {
        let items = self.workshop.standing().into_iter().map(|standing| {
            let family = self.book.family(&standing.model).map(|f| f.id.clone());
            let name = self.book.name(&standing.id, Some(&standing.model));
            let mut value = json!(standing);
            value["family"] = json!(family);
            value["title"] = json!(title(&name));
            value
        });
        json!({
            "items": items.collect::<Vec<_>>(),
            "families": self.book.families,
            "refused": refused,
            "changed": !self.workshop.changes().is_empty(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book() -> Book {
        let text = include_str!("../../../assets/models/families.json");
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn a_refusal_is_a_french_sentence() {
        let refusal = |because| Refusal {
            item: "Séjour / cuisine: Dining table 12".into(),
            because,
        };
        let touches = refusal(Obstacle::Piece("Séjour / cuisine: Sofa 10".into()));
        assert_eq!(
            book().explain(&touches),
            "La table à manger toucherait le canapé."
        );
        assert_eq!(
            book().explain(&refusal(Obstacle::Outside)),
            "La table à manger sortirait de la pièce."
        );
    }

    #[test]
    fn pieces_have_a_title_without_article() {
        let book = book();
        let title = |id, model| title(&book.name(id, model));
        assert_eq!(title("Chambre 1: Wardrobe 4", None), "Armoire");
        assert_eq!(title("Ajout: Plant 1", None), "Plante");
        // Drawn on the plan by hand, so known by its model only.
        assert_eq!(title("canape", Some("sofa-velvet-green")), "Canapé");
        assert_eq!(title("chose", Some("inconnu")), "Ce meuble");
    }

    #[test]
    fn every_family_names_its_piece() {
        let book = book();
        for family in &book.families {
            assert!(book.pieces.contains_key(&family.piece), "{}", family.id);
            assert!(!family.models.is_empty(), "{}", family.id);
        }
    }
}
