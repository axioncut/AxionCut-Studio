mod admin_config;
mod ai_director;
mod demo;
mod model_downloader;
mod recent_projects;
mod web_server;

use aethercut_ir::ProjectDocument;
use aethercut_mcp::{AetherEngine, run_stdio_server};
use clap::{Parser, Subcommand};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Parser)]
#[command(name = "aethercut", version, about = "AetherCut AI-Agentic Video Editor Daemon")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Print hardware capabilities, GPU micro-benchmark, and available encoders
    Info,
    /// Print the AetherCut Project IR JSON Schema v1.0
    Schema,
    /// Start the MCP JSON-RPC 2.0 STDIO server for AI agents
    Mcp {
        /// Optional path to persistent SQLite VFR frame-index database
        #[arg(long)]
        index_db: Option<PathBuf>,
    },
    /// Start the Origin-protected local Web-Preview & Review-Inspector (Firefox-ready)
    Serve {
        /// Project JSON file to inspect
        #[arg(long)]
        project: Option<PathBuf>,
        /// Loopback port (default 7842)
        #[arg(long, default_value_t = 7842)]
        port: u16,
        /// Path to compiled web-inspector/dist directory
        #[arg(long, default_value = "web-inspector/dist")]
        web_dir: PathBuf,
    },
    /// Export a saved AetherCut project JSON directly to MP4
    Export {
        project: PathBuf,
        output: PathBuf,
    },
    /// Render a complete 10-second 1080p30 explainer showcase video using all AetherCut engines
    Demo {
        /// Output directory for MP4, contact sheet, chroma diag, SRT/VTT & project JSON
        #[arg(long, default_value = "demo_output")]
        out_dir: PathBuf,
        /// Directory containing test fixtures
        #[arg(long, default_value = "tests/fixtures")]
        fixtures_dir: PathBuf,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .init();
    let cli = Cli::parse();
    match cli.command {
        Commands::Info => {
            let engine = AetherEngine::new(None)?;
            let caps = engine.system_capabilities()?;
            println!("{}", serde_json::to_string_pretty(&caps)?);
        }
        Commands::Schema => {
            println!("{}", serde_json::to_string_pretty(&ProjectDocument::json_schema())?);
        }
        Commands::Mcp { index_db } => {
            let engine = Arc::new(AetherEngine::new(index_db.as_deref())?);
            run_stdio_server(engine)?;
        }
        Commands::Serve {
            project,
            port,
            web_dir,
        } => {
            let engine = Arc::new(AetherEngine::new(None)?);
            if let Some(p) = project {
                engine.project_open(p)?;
            }
            web_server::run_web_inspector(engine, port, web_dir).await?;
        }
        Commands::Export { project, output } => {
            let engine = AetherEngine::new(None)?;
            engine.project_open(project)?;
            let info = engine.export_video_sync(&output)?;
            println!("{}", serde_json::to_string_pretty(&info)?);
        }
        Commands::Demo {
            out_dir,
            fixtures_dir,
        } => {
            demo::render_demo_explainer(&out_dir, &fixtures_dir)?;
        }
    }
    Ok(())
}
