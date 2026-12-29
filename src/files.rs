//! Where the models, textures and panoramas are: in this repository, unless an application
//! that carries its own copy says otherwise.
use std::{
    path::{Path, PathBuf},
    sync::OnceLock,
};

struct Places {
    root: PathBuf,
    /// Folder for what is computed once and read back later.
    kept: Option<PathBuf>,
}

static PLACES: OnceLock<Places> = OnceLock::new();

fn places() -> &'static Places {
    PLACES.get_or_init(|| Places {
        root: env!("CARGO_MANIFEST_DIR").into(),
        kept: None,
    })
}

/// Read every file from `root`, laid out like this repository, and write only in `kept`.
/// Returns false when files have already been read from elsewhere.
pub fn install(root: PathBuf, kept: PathBuf) -> bool {
    let kept = Some(kept);
    PLACES.set(Places { root, kept }).is_ok()
}

/// Folder that holds `assets`, `scenes` and `.runtime`.
pub fn root() -> &'static Path {
    &places().root
}

/// Where finished arrangements are looked for, the first one being where new ones are written.
pub(crate) fn arrangements() -> impl Iterator<Item = PathBuf> {
    let own = places().kept.as_ref().map(|k| k.join("arrangements"));
    own.into_iter()
        .chain([root().join(".runtime/arrangements")])
}
