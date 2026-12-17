//! The SystemVerilog files that the command line names.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result};
use vuff_config::PathFilter;

/// Find the files under each target with the settings that apply to it. The
/// files of a directory are in path order. A file that two targets reach
/// appears once, because parallel writers must not share a file.
pub fn collect<S>(
    targets: &[PathBuf],
    mut settings_for: impl FnMut(&Path) -> Result<(S, PathFilter)>,
) -> Result<Vec<(PathBuf, Arc<S>)>> {
    let mut seen = HashSet::new();
    let mut inputs = Vec::new();
    for target in targets {
        let (settings, exclude) = settings_for(target)?;
        let settings = Arc::new(settings);
        for file in sv_files(target)? {
            let identity = file
                .canonicalize()
                .with_context(|| format!("read {}", file.display()))?;
            if !exclude.excludes(&file) && seen.insert(identity) {
                inputs.push((file, Arc::clone(&settings)));
            }
        }
    }
    Ok(inputs)
}

fn sv_files(target: &Path) -> Result<Vec<PathBuf>> {
    if target.is_file() {
        return Ok(vec![target.to_path_buf()]);
    }
    let walker = ignore::WalkBuilder::new(target)
        .follow_links(false)
        .sort_by_file_path(Path::cmp)
        .build();
    let mut files = Vec::new();
    for entry in walker {
        let entry = entry.context("walk")?;
        let is_sv = entry.path().extension().is_some_and(|extension| {
            ["sv", "svh", "v", "vh"]
                .iter()
                .any(|known| extension == *known)
        });
        if is_sv && entry.file_type().is_some_and(|kind| kind.is_file()) {
            files.push(entry.into_path());
        }
    }
    Ok(files)
}
