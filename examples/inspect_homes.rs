//! `inspect_homes PLAN…` builds homes in full, stands in each of their rooms, and lists holes,
//! faces seen from behind and surfaces that lie in one another. Fails when there is any.
use anyhow::{Result, ensure};
use lumen_rs::scene;
use std::path::Path;

fn main() -> Result<()> {
    let mut wrong = 0;
    for plan in std::env::args().skip(1) {
        match scene::inspect_plan(Path::new(&plan)) {
            Ok(faults) if faults.is_empty() => println!("{plan}: nothing wrong"),
            Ok(faults) => {
                wrong += 1;
                println!("{plan}: {} faults", faults.len());
                faults.iter().for_each(|fault| println!("  {fault}"));
            }
            Err(error) => {
                wrong += 1;
                println!("{plan}: cannot be built\n  {error:#}");
            }
        }
    }
    ensure!(wrong == 0, "{wrong} homes to correct");
    Ok(())
}
