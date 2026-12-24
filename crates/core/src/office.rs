//! LibreOffice, as the windowed Polka runs it (set at its start): converting
//! documents needs it, the rest of the core doesn't.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub struct Office {
    /// A document in another format into this folder: the file it made.
    pub convert: fn(&Path, &str, &Path) -> Result<PathBuf, String>,
    /// Where documents being converted wait.
    pub scratch: fn() -> Result<PathBuf, String>,
    /// There is a LibreOffice to run.
    pub have: fn() -> bool,
}

static OFFICE: OnceLock<Office> = OnceLock::new();

pub fn set(o: Office) {
    let _ = OFFICE.set(o);
}

pub fn office_convert(path: &Path, to: &str, dir: &Path) -> Result<PathBuf, String> {
    match OFFICE.get() {
        Some(o) => (o.convert)(path, to, dir),
        None => Err(crate::i18n::tr("needs LibreOffice").to_string()),
    }
}

pub fn office_scratch() -> Result<PathBuf, String> {
    match OFFICE.get() {
        Some(o) => (o.scratch)(),
        None => Ok(std::env::temp_dir().join(format!("polka-convert-{}", std::process::id()))),
    }
}

pub fn have_libreoffice() -> bool {
    OFFICE.get().is_some_and(|o| (o.have)())
}
