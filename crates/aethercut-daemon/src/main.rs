use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "aethercut", version, about = "AetherCut AI-Agentic Video Editor Daemon")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Print system capabilities and workspace status
    Info,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt::init();
    let cli = Cli::parse();
    match cli.command {
        Commands::Info => {
            println!(
                "AetherCut v{} | ticks/sec={} | audio_hz={}",
                env!("CARGO_PKG_VERSION"),
                aethercut_ir::TICKS_PER_SEC,
                aethercut_audio::INTERNAL_SAMPLE_RATE
            );
        }
    }
    Ok(())
}
