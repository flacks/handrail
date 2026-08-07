use anyhow::{Result, bail};
use clap::Parser;
use handrail::leap_replay::ReplayBundle;
use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;

#[derive(Debug, Parser)]
#[command(
    name = "handrail-leap-replay",
    about = "Replay a deterministic Leap recording through the legacy tracker"
)]
struct Args {
    /// Directory containing manifest.json and raw frame files.
    bundle: PathBuf,

    /// Write the JSON report to this path instead of standard output.
    #[arg(short, long)]
    output: Option<PathBuf>,

    /// Return a failure status when an expected tracking state does not match.
    #[arg(long)]
    fail_on_mismatch: bool,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let bundle = ReplayBundle::read(&args.bundle)?;
    let report = bundle.replay_legacy()?;
    let encoded = report.to_json_bytes()?;

    if let Some(output) = &args.output {
        fs::write(output, encoded)?;
    } else {
        io::stdout().lock().write_all(&encoded)?;
    }

    if args.fail_on_mismatch && report.summary.expectation_mismatches != 0 {
        bail!(
            "{} replay expectation(s) did not match",
            report.summary.expectation_mismatches
        );
    }

    Ok(())
}
