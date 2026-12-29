//! Takes the photographs that come with the catalogue: the living room of every home.
//!
//! `covers FOLDER [HOME…]` writes them in `FOLDER/photos`; copy these to
//! `.runtime/studio/photos` once they have been looked at.
use anyhow::{Context, Result, ensure};
use lumen_engine::{
    homes::Homes,
    photographer::{Photographer, Quality, Step},
};
use std::{path::Path, sync::Arc, time::Duration};

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let folder = args.next().context("Which folder?")?;
    let wanted: Vec<String> = args.collect();
    let homes = Arc::new(Homes::new(Path::new(&folder)));
    let photographer = Arc::new(Photographer::new(homes.clone(), Path::new(&folder)));
    let mut failures = 0;
    for card in homes.cards()? {
        if wanted.is_empty() || wanted.contains(&card.id) {
            photographer.order(&card.id, card.main, Quality::Draft, false)?;
        }
    }
    let worker = photographer.clone();
    std::thread::spawn(move || worker.work());
    let mut left = usize::MAX;
    loop {
        let jobs = photographer.jobs();
        for job in jobs.iter().filter(|j| j.step == Step::Failed) {
            println!("{}: {}", job.home, job.error.as_deref().unwrap_or("failed"));
            photographer.cancel(job.id);
            failures += 1;
        }
        if jobs.len() != left {
            left = jobs.len();
            println!("{left} left");
        }
        if jobs.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    ensure!(failures == 0, "{failures} photographs failed");
    Ok(())
}
