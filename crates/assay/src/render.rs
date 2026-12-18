use std::fmt::Write;

use assay_core::outcome::Outcome;
use assay_core::plan::Disposition;
use assay_core::report::{PartialSum, Report, Row};

fn count(row: &Row, outcome: Outcome) -> u32 {
    row.outcomes.get(&outcome).copied().unwrap_or(0)
}

fn tokens(sum: &PartialSum<u64>) -> String {
    if sum.reported == 0 {
        "?".into()
    } else if sum.unknown == 0 {
        sum.total.to_string()
    } else {
        format!("{}+{}?", sum.total, sum.unknown)
    }
}

fn cost(sum: &PartialSum<f64>) -> String {
    if sum.reported == 0 {
        "?".into()
    } else if sum.unknown == 0 {
        format!("{:.2}", sum.total)
    } else {
        format!("{:.2}+{}?", sum.total, sum.unknown)
    }
}

pub fn table(report: &Report) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "recipe {}", report.recipe);
    let _ = writeln!(
        out,
        "{:<40} {:<18} {:<17} {:>9} {:>4} {:>4} {:>4} {:>4} {:>5} {:>5} {:>6} {:>9} {:>8} {:>10} {:>10} {:>8}",
        "task", "scaffold", "route", "pass/plan", "fail", "tout", "err", "miss", "inval", "unver", "unobs", "overclaim", "badclaim", "tok_in", "tok_out", "usd"
    );
    for row in &report.rows {
        if let Disposition::NotApplicable { .. } = row.disposition {
            continue;
        }
        let _ = writeln!(
            out,
            "{:<40} {:<18} {:<17} {:>9} {:>4} {:>4} {:>4} {:>4} {:>5} {:>5} {:>6} {:>9} {:>8} {:>10} {:>10} {:>8}",
            row.cell.task,
            row.cell.scaffold,
            row.cell.route,
            format!("{}/{}", row.passes(), row.planned),
            count(row, Outcome::Fail),
            count(row, Outcome::Timeout),
            count(row, Outcome::Error),
            count(row, Outcome::MissingReward),
            count(row, Outcome::InvalidReward),
            count(row, Outcome::Unverified),
            row.unobserved,
            format!("{}/{}", row.claims_overclaimed, row.claims_overclaimed + row.claims_supported),
            row.claims_invalid,
            tokens(&row.input_tokens),
            tokens(&row.output_tokens),
            cost(&row.cost_usd),
        );
    }
    for row in &report.rows {
        if let Disposition::NotApplicable { reason } = &row.disposition {
            let _ = writeln!(
                out,
                "n/a {} {} {}: {}",
                row.cell.task,
                row.cell.scaffold,
                row.cell.route,
                serde_json::to_string(reason).unwrap_or_default()
            );
        }
    }
    for cell in &report.unmatched {
        let _ = writeln!(
            out,
            "unmatched {} {} {}",
            cell.task, cell.scaffold, cell.route
        );
    }
    let _ = writeln!(
        out,
        "Counts are per cell over planned trials. overclaim = vocabulary claims whose gate did not pass / all vocabulary claims; badclaim = claims outside the vocabulary.\nThese counts do not establish that one model is better in general."
    );
    out
}
