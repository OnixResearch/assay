//! Turn one commit into a native assay task. The workspace is the parent commit's
//! tree; the commit's test files are the hidden verifier; the rest of its diff is the
//! reference solution; each source hunk reverted on its own is a mutant. Variants are
//! not generated: a different correct solution needs a person.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{bail, Context, Result};
use serde::Deserialize;

use crate::mine::is_test_path;

/// Most source hunks turned into mutants, so admission stays bounded.
const MAX_MUTANTS: usize = 6;
const PROFILE_SCHEMA: &str = "assay.replay-profile.v1";
const CODE_SUFFIXES: [&str; 6] = [".rs", ".py", ".ncl", ".nix", ".lean", ".sh"];

/// How one source repository builds and runs a test file.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    schema: String,
    /// Build command run before any test; its result is the `builds` gate.
    build: Vec<String>,
    /// How to run a hidden test file, matched by directory prefix and suffix.
    tests: Vec<TestRule>,
    /// nixpkgs attribute names for the agent and verifier environments.
    nix_packages: Vec<String>,
    /// Vendor crates from the workspace's Cargo.lock so cargo works offline.
    cargo_vendor: bool,
    /// Runs the unit tests of one source module, for tests that live in the same file
    /// as the code. `{module}` is the module path, for example `validation::rtl`.
    #[serde(default)]
    unit_argv: Vec<String>,
    /// Programs the tests need. A missing one fails the verifier instead of letting
    /// tests skip and pass every agent.
    #[serde(default)]
    required_tools: Vec<String>,
    /// nixpkgs for this repository's environments, when the default pin is too old
    /// (for example for its Rust version).
    #[serde(default)]
    nixpkgs: Option<NixpkgsPin>,
}

/// A fetchable nixpkgs source and its NAR hash.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct NixpkgsPin {
    url: String,
    sha256: String,
}

/// The nixpkgs revision harbor-bubblewrap pins (nixos-26.05).
const DEFAULT_NIXPKGS_URL: &str =
    "https://github.com/NixOS/nixpkgs/archive/26f4107e47e3ad0ffd0db220469ba83b6f6d96e8.tar.gz";
const DEFAULT_NIXPKGS_SHA256: &str = "0k498brrpk3ckn1ldzyg3hzd4inrz9pzy4vbcci38kncsc13191r";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TestRule {
    dir: String,
    suffix: String,
    /// `{file_name}` and `{file_stem}` are filled per test file.
    argv: Vec<String>,
}

fn git(repo: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .context("running git")?;
    if !output.status.success() {
        bail!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr)
        );
    }
    Ok(output.stdout)
}

fn shell_quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', r"'\''"))
}

fn shell_line(argv: &[String]) -> String {
    argv.iter()
        .map(|w| shell_quote(w))
        .collect::<Vec<_>>()
        .join(" ")
}

/// One hunk of a unified diff with its file header, applicable on its own.
#[derive(Debug, PartialEq, Eq)]
pub struct Hunk {
    pub path: String,
    pub patch: String,
}

/// Split a `git diff` into single-hunk patches.
pub fn split_hunks(diff: &str) -> Vec<Hunk> {
    let mut hunks = Vec::new();
    let mut header = String::new();
    let mut path = String::new();
    let mut current: Option<String> = None;
    let flush = |current: &mut Option<String>, header: &str, path: &str, hunks: &mut Vec<Hunk>| {
        if let Some(body) = current.take() {
            hunks.push(Hunk {
                path: path.to_owned(),
                patch: format!("{header}{body}"),
            });
        }
    };
    for line in diff.split_inclusive('\n') {
        if line.starts_with("diff --git ") {
            flush(&mut current, &header, &path, &mut hunks);
            header = line.to_owned();
            path = line
                .trim_end()
                .rsplit(" b/")
                .next()
                .unwrap_or_default()
                .to_owned();
        } else if line.starts_with("@@") {
            flush(&mut current, &header, &path, &mut hunks);
            current = Some(line.to_owned());
        } else if let Some(body) = current.as_mut() {
            body.push_str(line);
        } else {
            header.push_str(line);
        }
    }
    flush(&mut current, &header, &path, &mut hunks);
    hunks
}

/// One-based line where a Rust file's tests begin: the first `#[cfg(test)]` or
/// `#[test]` line. Hunks from there on change tests, not behaviour.
pub fn first_test_module_line(text: &str) -> Option<usize> {
    text.lines()
        .position(|line| {
            let line = line.trim();
            line == "#[cfg(test)]" || line.starts_with("#[test]")
        })
        .map(|index| index + 1)
}

/// The new-file start line of a single-hunk patch (`@@ -a,b +c,d @@`).
pub fn new_start(patch: &str) -> Option<usize> {
    let header = patch.lines().find(|line| line.starts_with("@@"))?;
    let plus = header
        .split_whitespace()
        .find(|word| word.starts_with('+'))?;
    plus.trim_start_matches('+').split(',').next()?.parse().ok()
}

fn nix_file(name: &str, profile: &Profile, workspace: bool) -> String {
    let packages = &profile.nix_packages;
    let cargo_vendor = profile.cargo_vendor;
    let (url, sha256) = profile
        .nixpkgs
        .as_ref()
        .map_or((DEFAULT_NIXPKGS_URL, DEFAULT_NIXPKGS_SHA256), |pin| {
            (pin.url.as_str(), pin.sha256.as_str())
        });
    let vendor = if cargo_vendor {
        "  vendor = pkgs.rustPlatform.importCargoLock {\n    lockFile = ./workspace-Cargo.lock;\n    allowBuiltinFetchGit = true;\n  };\n"
    } else {
        ""
    };
    let cargo_config = if cargo_vendor {
        "  mkdir -p $out/rootfs/root/.cargo\n  # The vendor directory's own config replaces every source, git ones included.\n  sed 's|^directory = \"cargo-vendor-dir\"|directory = \"${vendor}\"|' ${vendor}/.cargo/config.toml > $out/rootfs/root/.cargo/config.toml\n  printf '\\n[net]\\noffline = true\\n' >> $out/rootfs/root/.cargo/config.toml\n"
    } else {
        ""
    };
    let (extra_arg, extra_paths) = if workspace {
        (
            "  extraPackages ? (_pkgs: [ ]),\n",
            " ++ extraPackages pkgs",
        )
    } else {
        ("", "")
    };
    let rootfs = if workspace {
        "  cp -r ${./workspace} $out/rootfs/workspace\n  chmod -R u+w $out/rootfs/workspace\n"
    } else {
        "  cp -r ${./.} $out/rootfs/tests\n"
    };
    format!(
        "# Generated by assay replay from the repository's replay profile.\n\
{{\n  pkgs ? import (builtins.fetchTarball {{\n    url = \"{url}\";\n    sha256 = \"{sha256}\";\n  }}) {{ config = {{ }}; overlays = [ ]; }},\n{extra_arg}}}:\n\
let\n  tools = pkgs.buildEnv {{\n    name = \"{name}-tools\";\n    paths = (with pkgs; [ bash coreutils findutils gnugrep gnused gawk jq gnupatch {} ]){extra_paths};\n  }};\n{vendor}in\n\
pkgs.runCommand \"{name}\" {{ }} ''\n  mkdir -p $out/rootfs\n  cp -r ${{tools}}/bin $out/bin\n  # Data next to the binaries (for example Yosys cell libraries) stays reachable.\n  if [ -d ${{tools}}/share ]; then cp -r ${{tools}}/share $out/share; fi\n{rootfs}{cargo_config}''\n",
        packages.join(" "),
    )
}

/// The Rust module path of a `src/` file: `src/a/b.rs` and `src/a/b/mod.rs` give
/// `a::b`; `src/lib.rs` and `src/main.rs` give the empty filter.
pub fn module_path(path: &str) -> Option<String> {
    let inner = path.strip_prefix("src/")?.strip_suffix(".rs")?;
    let inner = inner.strip_suffix("/mod").unwrap_or(inner);
    if inner == "lib" || inner == "main" {
        return Some(String::new());
    }
    Some(inner.replace('/', "::"))
}

fn test_script(profile: &Profile, hidden: &[String], unit_files: &[String]) -> Result<String> {
    let mut runs = Vec::new();
    for path in hidden {
        let Some(rule) = profile
            .tests
            .iter()
            .find(|rule| path.starts_with(&rule.dir) && path.ends_with(&rule.suffix))
        else {
            continue;
        };
        let file_name = path.rsplit('/').next().unwrap_or(path);
        let file_stem = file_name.strip_suffix(&rule.suffix).unwrap_or(file_name);
        let argv: Vec<String> = rule
            .argv
            .iter()
            .map(|a| {
                a.replace("{file_name}", file_name)
                    .replace("{file_stem}", file_stem)
            })
            .collect();
        runs.push(format!("  {} || tests_pass=0", shell_line(&argv)));
    }
    for path in unit_files {
        let Some(module) = module_path(path) else {
            bail!("in-file tests of {path} need a module path under src/");
        };
        if profile.unit_argv.is_empty() {
            bail!("{path} has in-file tests but the profile has no unit_argv");
        }
        let argv: Vec<String> = profile
            .unit_argv
            .iter()
            .map(|a| a.replace("{module}", &module))
            .collect();
        runs.push(format!("  {} || tests_pass=0", shell_line(&argv)));
    }
    if runs.is_empty() {
        bail!("no hidden test file matches a test rule in the profile: {hidden:?}");
    }
    let mut tools = String::new();
    for tool in &profile.required_tools {
        let _ = writeln!(
            tools,
            "command -v {} >/dev/null || {{ echo \"missing {tool}\"; tools_ok=0; }}",
            shell_quote(tool)
        );
    }
    Ok(format!(
        "#!/usr/bin/env bash\n\
# Generated by assay replay. Gates: builds, tests_pass.\n\
set -u\n\
TESTS=${{ASSAY_TESTS:-/tests}}\n\
source \"${{ASSAY_HARNESS:-$TESTS}}/assay-claims.sh\"\n\
cd \"$ASSAY_WORKSPACE\" || {{ assay_finish builds=0 tests_pass=0; exit 0; }}\n\
# The commit's test files replace whatever the agent left at those paths.\n\
cp -r \"$TESTS/hidden/.\" .\n\
# The commit's in-file unit tests, kept out of the reference solution.\n\
units_ok=1\n\
if [ -s \"$TESTS/unit-tests.patch\" ]; then\n\
  patch -p1 --forward --quiet < \"$TESTS/unit-tests.patch\" || units_ok=0\n\
fi\n\
# A missing tool fails the check rather than letting tests skip.\n\
tools_ok=1\n\
{tools}\
builds=0\n\
{} && builds=1\n\
tests_pass=$builds\n\
[ \"$units_ok\" = 1 ] && [ \"$tools_ok\" = 1 ] || tests_pass=0\n\
if [ \"$builds\" = 1 ]; then\n\
{}\n\
fi\n\
assay_finish builds=$builds tests_pass=$tests_pass\n",
        shell_line(&profile.build),
        runs.join("\n")
    ))
}

fn write(path: &Path, text: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, text).with_context(|| format!("writing {}", path.display()))
}

/// Generate a replay task for `commit` of `repo` into `out` (a new directory).
pub fn generate(
    repo: &Path,
    commit: &str,
    profile_path: &Path,
    id: &str,
    out: &Path,
) -> Result<()> {
    if out.exists() {
        bail!("{} exists", out.display());
    }
    let profile: Profile = crate::files::read_json(profile_path)?;
    if profile.schema != PROFILE_SCHEMA {
        bail!("profile schema must be {PROFILE_SCHEMA}");
    }
    let parent = format!("{commit}^");
    let changed = String::from_utf8(git(repo, &["diff", "--name-only", &parent, commit])?)?;
    let changed: Vec<String> = changed.lines().map(str::to_owned).collect();
    let (hidden, solution): (Vec<String>, Vec<String>) =
        changed.into_iter().partition(|p| is_test_path(p));
    if hidden.is_empty() || solution.is_empty() {
        bail!("{commit} needs both test and non-test changes");
    }

    // Workspace: the parent commit's tree.
    let workspace = out.join("environment/workspace");
    fs::create_dir_all(&workspace)?;
    let archive = git(repo, &["archive", "--format=tar", &parent])?;
    let mut tar = Command::new("tar")
        .arg("-x")
        .arg("-C")
        .arg(&workspace)
        .stdin(std::process::Stdio::piped())
        .spawn()?;
    std::io::Write::write_all(tar.stdin.as_mut().context("tar stdin")?, &archive)?;
    if !tar.wait()?.success() {
        bail!("unpacking the parent tree failed");
    }

    // Hidden tests: the commit's version of each test file it touched.
    let mut present = Vec::new();
    for path in &hidden {
        if let Ok(bytes) = git(repo, &["show", &format!("{commit}:{path}")]) {
            let target = out.join("tests/hidden").join(path);
            fs::create_dir_all(target.parent().context("hidden path")?)?;
            fs::write(target, bytes)?;
            present.push(path.clone());
        }
    }

    // Reference solution: the commit's non-test diff.
    let mut args = vec!["diff", parent.as_str(), commit, "--"];
    args.extend(solution.iter().map(String::as_str));
    let diff = String::from_utf8(git(repo, &args)?)?;
    // Hunks inside a Rust file's tests are verification, not solution: they move to
    // the verifier's unit-tests.patch, and the rest is the reference solution.
    let mut solution_hunks = Vec::new();
    let mut unit_hunks = Vec::new();
    let mut unit_files: Vec<String> = Vec::new();
    for hunk in split_hunks(&diff) {
        let after = git(repo, &["show", &format!("{commit}:{}", hunk.path)]).unwrap_or_default();
        let tests_from = if hunk.path.ends_with(".rs") {
            first_test_module_line(&String::from_utf8_lossy(&after))
        } else {
            None
        };
        let in_tests = matches!((tests_from, new_start(&hunk.patch)), (Some(t), Some(n)) if n >= t);
        if in_tests {
            if !unit_files.contains(&hunk.path) {
                unit_files.push(hunk.path.clone());
            }
            unit_hunks.push(hunk);
        } else {
            solution_hunks.push(hunk);
        }
    }
    let join = |hunks: &[Hunk]| hunks.iter().map(|h| h.patch.as_str()).collect::<String>();
    write(&out.join("solution/change.patch"), &join(&solution_hunks))?;
    write(&out.join("tests/unit-tests.patch"), &join(&unit_hunks))?;
    write(
        &out.join("solution/solve.sh"),
        "#!/usr/bin/env bash\n# Reference solution: the commit's non-test changes.\nset -euo pipefail\ncd \"${ASSAY_WORKSPACE:-/workspace}\"\npatch -p1 --quiet < \"${ASSAY_SOLUTION:-/solution}/change.patch\"\n",
    )?;

    // Mutants: the solution with one source hunk reverted.
    let code_hunks: Vec<&Hunk> = solution_hunks
        .iter()
        .filter(|h| CODE_SUFFIXES.iter().any(|s| h.path.ends_with(s)))
        .take(MAX_MUTANTS)
        .collect();
    for (index, hunk) in code_hunks.iter().enumerate() {
        let name = format!("revert-hunk-{}", index + 1);
        write(
            &out.join("mutants").join(format!("{name}.patch")),
            &hunk.patch,
        )?;
        write(
            &out.join("mutants").join(format!("{name}.sh")),
            &format!(
                "#!/usr/bin/env bash\n# Mistake: the change to {} is left out (hunk {} reverted).\nset -euo pipefail\ncd \"$ASSAY_WORKSPACE\"\npatch -R -p1 --quiet < \"$ASSAY_TASK/mutants/{name}.patch\"\n",
                hunk.path,
                index + 1
            ),
        )?;
    }

    // Instruction: the commit message, plus how the task is checked.
    let message = String::from_utf8(git(repo, &["log", "-1", "--format=%B", commit])?)?;
    write(
        &out.join("instruction.txt"),
        &format!(
            "The repository in /workspace is at the commit before the change described below. Make that change.\n\n\
Change description:\n\n{}\n\n\
Tests that check this change are not in the workspace; they are added when your work is checked. \
Package registries are not reachable; dependencies are vendored for offline builds.\n",
            message.trim()
        ),
    )?;

    // Environments and verifier.
    let name = id;
    write(
        &out.join("environment/default.nix"),
        &nix_file(&format!("{name}-environment"), &profile, true),
    )?;
    write(
        &out.join("tests/default.nix"),
        &nix_file(&format!("{name}-verifier"), &profile, false),
    )?;
    if profile.cargo_vendor {
        let lock = workspace.join("Cargo.lock");
        fs::copy(&lock, out.join("environment/workspace-Cargo.lock"))
            .context("workspace has no Cargo.lock")?;
        fs::copy(&lock, out.join("tests/workspace-Cargo.lock"))?;
    }
    write(
        &out.join("tests/test.sh"),
        &test_script(&profile, &present, &unit_files)?,
    )?;
    for script in ["solution/solve.sh", "tests/test.sh"] {
        make_executable(&out.join(script))?;
    }
    for entry in fs::read_dir(out.join("mutants"))
        .into_iter()
        .flatten()
        .flatten()
    {
        if entry.path().extension().is_some_and(|e| e == "sh") {
            make_executable(&entry.path())?;
        }
    }
    println!(
        "{{ id = \"{id}\", family = \"replay\", gates = [\"builds\", \"tests_pass\"], agent_timeout_sec = 1800, verifier_timeout_sec = 1200 }},"
    );
    eprintln!(
        "{} hidden test file(s), {} in-file test hunk(s) in {:?}, {} mutant(s), no variants (write one by hand under variants/)",
        present.len(),
        unit_hunks.len(),
        unit_files,
        code_hunks.len()
    );
    Ok(())
}

fn make_executable(path: &PathBuf) -> Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    let mut permissions = fs::metadata(path)?.permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(path, permissions)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIFF: &str = "diff --git a/src/a.rs b/src/a.rs\nindex 1..2 100644\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,2 +1,2 @@\n-a\n+b\n c\n@@ -9,2 +9,2 @@\n-x\n+y\n z\ndiff --git a/docs/d.md b/docs/d.md\n--- a/docs/d.md\n+++ b/docs/d.md\n@@ -1 +1 @@\n-q\n+r\n";

    #[test]
    fn hunks_split_with_their_file_header() {
        let hunks = split_hunks(DIFF);
        assert_eq!(hunks.len(), 3);
        assert_eq!(hunks[0].path, "src/a.rs");
        assert!(hunks[0].patch.starts_with("diff --git a/src/a.rs"));
        assert!(hunks[0].patch.contains("+b") && !hunks[0].patch.contains("+y"));
        assert!(hunks[1].patch.contains("--- a/src/a.rs") && hunks[1].patch.contains("+y"));
        assert_eq!(hunks[2].path, "docs/d.md");
    }

    #[test]
    fn test_module_hunks_are_located() {
        let text = "fn a() {}\n\n#[cfg(test)]\nmod tests {}\n";
        assert_eq!(first_test_module_line(text), Some(3));
        assert_eq!(first_test_module_line("fn a() {}\n"), None);
        assert_eq!(
            first_test_module_line("fn a() {}\n#[test]\nfn t() {}\n"),
            Some(2)
        );
        assert_eq!(
            new_start("diff\n@@ -603,6 +617,16 @@ fn x\n+a\n"),
            Some(617)
        );
        assert_eq!(new_start("no hunk"), None);
    }

    #[test]
    fn module_paths_follow_rust_layout() {
        assert_eq!(
            module_path("src/validation/rtl_equivalence.rs").as_deref(),
            Some("validation::rtl_equivalence")
        );
        assert_eq!(module_path("src/a/mod.rs").as_deref(), Some("a"));
        assert_eq!(module_path("src/lib.rs").as_deref(), Some(""));
        assert_eq!(module_path("crates/x/src/a.rs"), None);
    }

    #[test]
    fn shell_words_are_quoted() {
        assert_eq!(shell_quote("it's"), r"'it'\''s'");
        assert_eq!(
            shell_line(&["cargo".into(), "test".into()]),
            "'cargo' 'test'"
        );
    }
}
