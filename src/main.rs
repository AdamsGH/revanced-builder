mod adb;
mod apkmirror;
mod cli;
mod config;
mod docker;
mod github;
mod tui;

use anyhow::Result;
use clap::Parser;

#[derive(Parser)]
#[command(
    name = "revanced",
    about = "ReVanced builder — Docker-backed patcher with TUI",
    long_about = None,
)]
struct Cli {
    #[command(subcommand)]
    command: Option<cli::Command>,
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Cli::parse();
    cli::run(args.command.unwrap_or(cli::Command::Tui)).await
}
