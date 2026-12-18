use std::fs;
use std::path::Path;
use std::process::Command;

use anyhow::{anyhow, bail, Context, Result};
use assay_core::catalog::Catalog;
use assay_core::plan::Plan;
use serde::de::DeserializeOwned;

/// Load a catalog from Nickel (exported with the `nickel` binary) or from exported JSON.
pub fn load_catalog(path: &Path) -> Result<Catalog> {
    let bytes = if path.extension().is_some_and(|e| e == "ncl") {
        let output = Command::new("nickel")
            .args(["export", "--format", "json"])
            .arg(path)
            .output()
            .context("running `nickel export`; is nickel on PATH?")?;
        if !output.status.success() {
            bail!(
                "nickel export failed for {}:\n{}",
                path.display(),
                String::from_utf8_lossy(&output.stderr)
            );
        }
        output.stdout
    } else {
        fs::read(path).with_context(|| format!("reading {}", path.display()))?
    };
    let catalog: Catalog = serde_json::from_slice(&bytes).context("decoding catalog")?;
    catalog
        .validate()
        .map_err(|e| anyhow!("invalid catalog: {e:?}"))?;
    Ok(catalog)
}

pub fn plan(catalog: &Catalog, recipe: &str) -> Result<Plan> {
    assay_core::plan::plan(catalog, recipe).map_err(|e| anyhow!("planning {recipe}: {e:?}"))
}

pub fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let bytes = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    serde_json::from_slice(&bytes).with_context(|| format!("decoding {}", path.display()))
}

/// Write a file that must not already exist.
pub fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    if path.exists() {
        bail!("refusing to overwrite {}", path.display());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, bytes).with_context(|| format!("writing {}", path.display()))
}

/// Recursively copy a directory tree. Symlinks are refused rather than followed.
pub fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from).with_context(|| format!("reading {}", from.display()))? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let target = to.join(entry.file_name());
        if kind.is_symlink() {
            bail!("symlink in task source: {}", entry.path().display());
        } else if kind.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}
