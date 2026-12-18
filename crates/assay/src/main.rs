//! Imperative shell for assay: reads the catalog, writes Harbor task and job
//! files, runs local admission checks, and reads Harbor results back.

mod compile;
mod files;
mod ingest;
mod mine;
mod render;
mod replay;
mod selftest;
mod stub;

use std::path::PathBuf;

use anyhow::{bail, Result};
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "assay", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Validate the catalog and print the plan for one recipe.
    Plan {
        #[arg(long, default_value = "catalog/catalog.ncl")]
        catalog: PathBuf,
        #[arg(long)]
        recipe: String,
    },
    /// Write Harbor task directories and one Harbor job config per scaffold and route.
    Compile {
        #[arg(long, default_value = "catalog/catalog.ncl")]
        catalog: PathBuf,
        #[arg(long)]
        recipe: String,
        #[arg(long, default_value = "tasks")]
        tasks: PathBuf,
        #[arg(long, default_value = "harness")]
        harness: PathBuf,
        /// A new directory. Refused if it exists.
        #[arg(long)]
        out: PathBuf,
        /// Harbor environment plug-in import path.
        #[arg(long, default_value = compile::BUBBLEWRAP)]
        environment: String,
    },
    /// Run the reference solution and the do-nothing agent locally; require 1 and 0.
    Selftest {
        #[arg(long, default_value = "catalog/catalog.ncl")]
        catalog: PathBuf,
        #[arg(long, default_value = "tasks")]
        tasks: PathBuf,
        #[arg(long, default_value = "harness")]
        harness: PathBuf,
        /// Task ids. Empty means every task in the catalog.
        task: Vec<String>,
    },
    /// Read Harbor results for a compiled recipe and write the report.
    Ingest {
        /// The directory written by `assay compile`.
        #[arg(long)]
        build: PathBuf,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Print a report as a text table.
    Report { report: PathBuf },
    /// List commits that could become replay tasks, as JSON lines.
    Mine {
        #[arg(long)]
        repo: PathBuf,
        /// Only commits after this git date, for example 2026-07-01 (the newest
        /// model cutoff you are testing).
        #[arg(long)]
        since: String,
    },
    /// Turn one commit into a native assay task directory (see replay-profiles/).
    Replay {
        #[arg(long)]
        repo: PathBuf,
        #[arg(long)]
        commit: String,
        #[arg(long)]
        profile: PathBuf,
        /// Task id, for example replay-compiler-lab-0edb8d0.
        #[arg(long)]
        id: String,
        #[arg(long)]
        out: PathBuf,
    },
    /// Serve a fixed-policy reviewer model (accept, reject or escalate) for mutant runs.
    StubModel {
        #[arg(long)]
        policy: String,
        #[arg(long, default_value_t = 0)]
        port: u16,
    },
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Plan { catalog, recipe } => {
            let catalog = files::load_catalog(&catalog)?;
            let plan = files::plan(&catalog, &recipe)?;
            println!("{}", serde_json::to_string_pretty(&plan)?);
        }
        Command::Compile {
            catalog,
            recipe,
            tasks,
            harness,
            out,
            environment,
        } => {
            let catalog = files::load_catalog(&catalog)?;
            let plan = files::plan(&catalog, &recipe)?;
            compile::compile(&catalog, &plan, &tasks, &harness, &out, &environment)?;
            for job in &plan.jobs {
                println!(
                    "harbor run -c {}",
                    out.join("jobs")
                        .join(format!("{}.json", job.name))
                        .display()
                );
            }
        }
        Command::Selftest {
            catalog,
            tasks,
            harness,
            task,
        } => {
            let catalog = files::load_catalog(&catalog)?;
            let ids: Vec<String> = if task.is_empty() {
                catalog.tasks.iter().map(|t| t.id.clone()).collect()
            } else {
                task
            };
            let mut rejected = 0;
            let mut skipped = 0;
            for id in &ids {
                match selftest::run(&catalog, &tasks, &harness, id)? {
                    selftest::Verdict::Admitted => {}
                    selftest::Verdict::NotAdmitted => rejected += 1,
                    selftest::Verdict::Skipped => skipped += 1,
                }
            }
            println!(
                "{} admitted, {rejected} not admitted, {skipped} skipped",
                ids.len() - rejected - skipped
            );
            if rejected > 0 {
                bail!("{rejected} of {} tasks not admitted", ids.len());
            }
        }
        Command::Ingest { build, out } => {
            let report = ingest::ingest(&build)?;
            let out = out.unwrap_or_else(|| build.join("report.json"));
            files::write_new(&out, &serde_json::to_vec_pretty(&report)?)?;
            print!("{}", render::table(&report));
        }
        Command::Report { report } => {
            let report = files::read_json(&report)?;
            print!("{}", render::table(&report));
        }
        Command::Mine { repo, since } => {
            for candidate in mine::mine(&repo, &since)? {
                println!("{}", serde_json::to_string(&candidate)?);
            }
        }
        Command::Replay {
            repo,
            commit,
            profile,
            id,
            out,
        } => replay::generate(&repo, &commit, &profile, &id, &out)?,
        Command::StubModel { policy, port } => {
            let server = stub::StubServer::start(stub::Policy::parse(&policy)?, port)?;
            println!("{}", server.url);
            server.wait();
        }
    }
    Ok(())
}
