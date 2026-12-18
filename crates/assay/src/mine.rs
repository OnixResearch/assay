//! Find commits that could become replay tasks: the agent starts from the parent,
//! gets the change's description, and the tests the commit added or changed are the
//! hidden verifier. Mining only lists candidates; a person picks and admits them.

use std::path::Path;
use std::process::Command;

use anyhow::{bail, Context, Result};
use serde::Serialize;

/// Bounds a reviewable replay task should fit inside.
const MIN_CHANGED_LINES: u64 = 20;
const MAX_CHANGED_LINES: u64 = 600;
const MAX_FILES: usize = 12;

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct Candidate {
    pub commit: String,
    pub date: String,
    pub subject: String,
    pub source_files: Vec<String>,
    pub test_files: Vec<String>,
    pub source_lines: u64,
    pub test_lines: u64,
    /// Cairn or OpenSpec change directories the commit touches; their proposal and
    /// tasks can serve as the instruction.
    pub changes: Vec<String>,
}

/// Why a commit is not a candidate.
#[derive(Debug, PartialEq, Eq)]
pub enum Skip {
    NoTests,
    NoSource,
    DependencyChange,
    TooSmall,
    TooLarge,
    TooManyFiles,
    BinaryFile,
}

pub fn is_test_path(path: &str) -> bool {
    path.contains("/tests/")
        || path.starts_with("tests/")
        || path.ends_with("_test.rs")
        || path.ends_with("/tests.rs")
        || path.contains("/test_")
        || path.ends_with("_test.py")
}

fn is_source_path(path: &str) -> bool {
    let code = [".rs", ".py", ".ncl", ".nix", ".lean", ".sh"];
    !is_test_path(path) && code.iter().any(|ext| path.ends_with(ext))
}

fn change_dir(path: &str) -> Option<String> {
    for root in [".cairn/changes/", "openspec/changes/"] {
        if let Some(rest) = path.strip_prefix(root) {
            let slug = rest.split('/').next()?;
            if slug != "archive" && !slug.is_empty() {
                return Some(format!("{root}{slug}"));
            }
        }
    }
    None
}

/// Classify one commit from its `git log --numstat` lines.
pub fn classify(
    commit: &str,
    date: &str,
    subject: &str,
    numstat: &[(Option<u64>, String)],
) -> std::result::Result<Candidate, Skip> {
    let mut candidate = Candidate {
        commit: commit.to_owned(),
        date: date.to_owned(),
        subject: subject.to_owned(),
        source_files: Vec::new(),
        test_files: Vec::new(),
        source_lines: 0,
        test_lines: 0,
        changes: Vec::new(),
    };
    for (lines, path) in numstat {
        if path.ends_with("Cargo.lock")
            || path.ends_with("Cargo.toml")
            || path.ends_with("flake.lock")
        {
            return Err(Skip::DependencyChange);
        }
        if let Some(change) = change_dir(path) {
            if !candidate.changes.contains(&change) {
                candidate.changes.push(change);
            }
            continue;
        }
        let Some(lines) = lines else {
            if is_test_path(path) || is_source_path(path) {
                return Err(Skip::BinaryFile);
            }
            continue;
        };
        if is_test_path(path) {
            candidate.test_files.push(path.clone());
            candidate.test_lines += lines;
        } else if is_source_path(path) {
            candidate.source_files.push(path.clone());
            candidate.source_lines += lines;
        }
    }
    let total = candidate.source_lines + candidate.test_lines;
    if candidate.test_files.is_empty() {
        Err(Skip::NoTests)
    } else if candidate.source_files.is_empty() {
        Err(Skip::NoSource)
    } else if candidate.source_files.len() + candidate.test_files.len() > MAX_FILES {
        Err(Skip::TooManyFiles)
    } else if total < MIN_CHANGED_LINES {
        Err(Skip::TooSmall)
    } else if total > MAX_CHANGED_LINES {
        Err(Skip::TooLarge)
    } else {
        Ok(candidate)
    }
}

const RECORD: &str = "\u{1e}";

/// Mine a repository's history since `since` (a git date).
pub fn mine(repo: &Path, since: &str) -> Result<Vec<Candidate>> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["log", "--no-merges", "--numstat", "--since", since])
        .arg(format!("--format={RECORD}%H%x09%cs%x09%s"))
        .output()
        .context("running git log")?;
    if !output.status.success() {
        bail!(
            "git log failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut candidates = Vec::new();
    for record in text.split(RECORD).filter(|r| !r.trim().is_empty()) {
        let mut lines = record.lines();
        let Some(header) = lines.next() else { continue };
        let mut fields = header.splitn(3, '\t');
        let (Some(commit), Some(date), Some(subject)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let numstat: Vec<(Option<u64>, String)> = lines
            .filter_map(|line| {
                let mut parts = line.splitn(3, '\t');
                let added = parts.next()?;
                let removed = parts.next()?;
                let path = parts.next()?.to_owned();
                let count = added.parse::<u64>().ok().zip(removed.parse::<u64>().ok());
                Some((count.map(|(a, r)| a + r), path))
            })
            .collect();
        if let Ok(candidate) = classify(commit, date, subject, &numstat) {
            candidates.push(candidate);
        }
    }
    Ok(candidates)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stat(lines: u64, path: &str) -> (Option<u64>, String) {
        (Some(lines), path.to_owned())
    }

    #[test]
    fn source_and_test_change_is_a_candidate() {
        let c = classify(
            "abc",
            "2026-11-01",
            "Bound retries",
            &[
                stat(40, "crates/core/src/retry.rs"),
                stat(30, "crates/core/tests/retry.rs"),
                stat(10, ".cairn/changes/bound-retries/tasks.md"),
            ],
        )
        .unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!((c.source_lines, c.test_lines), (40, 30));
        assert_eq!(c.changes, vec![".cairn/changes/bound-retries".to_owned()]);
    }

    #[test]
    fn unsuitable_commits_are_skipped() {
        let src = stat(40, "src/a.rs");
        let test = stat(30, "tests/a.rs");
        assert_eq!(classify("a", "d", "s", &[src.clone()]), Err(Skip::NoTests));
        assert_eq!(
            classify("a", "d", "s", &[test.clone()]),
            Err(Skip::NoSource)
        );
        assert_eq!(
            classify(
                "a",
                "d",
                "s",
                &[src.clone(), test.clone(), stat(5, "Cargo.lock")]
            ),
            Err(Skip::DependencyChange)
        );
        assert_eq!(
            classify("a", "d", "s", &[stat(2, "src/a.rs"), stat(2, "tests/a.rs")]),
            Err(Skip::TooSmall)
        );
        assert_eq!(
            classify(
                "a",
                "d",
                "s",
                &[stat(500, "src/a.rs"), stat(200, "tests/a.rs")]
            ),
            Err(Skip::TooLarge)
        );
        assert_eq!(
            classify("a", "d", "s", &[src, (None, "tests/fixture.rs".to_owned())]),
            Err(Skip::BinaryFile)
        );
    }

    #[test]
    fn test_paths_are_recognised() {
        assert!(is_test_path("crates/x/tests/a.rs"));
        assert!(is_test_path("src/tests.rs"));
        assert!(is_test_path("python/tests/test_a.py"));
        assert!(!is_test_path("src/testing_helpers.rs"));
    }
}
