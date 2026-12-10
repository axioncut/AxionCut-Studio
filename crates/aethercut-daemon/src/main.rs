mod admin_config;
mod ai_director;
mod app_paths;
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
#[command(
    name = "aethercut",
    version,
    about = "AetherCut Studio — AI-Agentic GPU Video Editor (Windows & macOS)"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Start AetherCut Studio and automatically open the UI in Firefox / default browser (default on double-click)
    Launch {
        /// Optional project JSON file to open immediately
        #[arg(long)]
        project: Option<PathBuf>,
        /// Preferred loopback port (default 7842; detects running instance or picks next free port)
        #[arg(long, default_value_t = 7842)]
        port: u16,
        /// Optional path to compiled web-inspector/dist directory
        #[arg(long)]
        web_dir: Option<PathBuf>,
        /// Start server without automatically opening a browser window
        #[arg(long, default_value_t = false)]
        no_browser: bool,
    },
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
    // Filter macOS LaunchServices `-psn_*` process-serial-number argument when launched from Finder/Dock
    let filtered_args = std::env::args_os().filter(|a| {
        a.to_str()
            .is_none_or(|s| !s.starts_with("-psn_"))
    });
    let cli = Cli::parse_from(filtered_args);
    let command = cli.command.unwrap_or(Commands::Launch {
        project: None,
        port: 7842,
        web_dir: None,
        no_browser: false,
    });

    match command {
        Commands::Launch {
            project,
            port,
            web_dir,
            no_browser,
        } => {
            // If a specific --project was passed, launch a dedicated instance rather than discarding it
            let allow_reuse = project.is_none();
            let (std_listener, bound_port) = match app_paths::acquire_launch_listener(port, allow_reuse)? {
                app_paths::LaunchListener::AlreadyRunning(existing_port) => {
                    let url = format!("http://127.0.0.1:{existing_port}/");
                    eprintln!("[AetherCut] Studio läuft bereits unter {url} — öffne Browser…");
                    if !no_browser {
                        app_paths::open_studio_in_browser(&url);
                    }
                    return Ok(());
                }
                app_paths::LaunchListener::Bound(l, p) => (l, p),
            };

            let resolved_web_dir = app_paths::resolve_web_dist_dir(web_dir.as_deref());
            let data_dir = app_paths::resolve_data_dir();
            let index_db = data_dir.join("vfr_index.sqlite");
            eprintln!(
                "[AetherCut] Studio startet auf http://127.0.0.1:{bound_port}/ (Fenster geöffnet lassen solange AetherCut läuft)"
            );
            eprintln!(
                "[AetherCut] Datenordner: {} | Web-UI: {}",
                data_dir.display(),
                resolved_web_dir.display()
            );
            let engine = Arc::new(AetherEngine::new_with_data_dir(
                Some(&index_db),
                Some(&data_dir),
            )?);
            if let Some(p) = project {
                engine.project_open(p)?;
            }
            let on_ready = if no_browser {
                None
            } else {
                Some(Box::new(move |p: u16| {
                    let target = format!("http://127.0.0.1:{p}/");
                    app_paths::open_studio_in_browser(&target);
                }) as Box<dyn FnOnce(u16) + Send>)
            };
            web_server::run_web_inspector_with_listener(
                engine,
                std_listener,
                resolved_web_dir,
                on_ready,
            )
            .await?;
        }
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
            let resolved_web_dir = app_paths::resolve_web_dist_dir(Some(&web_dir));
            let data_dir = app_paths::resolve_data_dir();
            let engine = Arc::new(AetherEngine::new_with_data_dir(None, Some(&data_dir))?);
            if let Some(p) = project {
                engine.project_open(p)?;
            }
            web_server::run_web_inspector(engine, port, resolved_web_dir).await?;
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
