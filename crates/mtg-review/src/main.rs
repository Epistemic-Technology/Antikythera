//! `mtg-review`: import game records into a store and serve the playback
//! UI (design §9.4).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Json};
use axum::routing::get;
use clap::{Parser, Subcommand};
use mtg_core::card::CardPool;
use mtg_core::ids::PlayerId;
use mtg_review::{ReplayCache, Store};

#[derive(Parser)]
#[command(name = "mtg-review", about = "Game record store and playback server")]
struct Cli {
    /// The store directory (records and index.sqlite).
    #[arg(long, default_value = "data/games")]
    store: PathBuf,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Index the record files (`*.json`) in a directory.
    Import { dir: PathBuf },
    /// Serve the playback page and open it in a browser.
    ///
    /// With no target, lists the games in the store. A target is a record
    /// file (opened directly; its directory's other records are listed
    /// beside it), a directory of records, or the id of a game in the
    /// store.
    Show {
        target: Option<String>,
        #[arg(long, default_value = "127.0.0.1")]
        host: String,
        /// Another free port is used if this one is taken.
        #[arg(long, default_value_t = 8780)]
        port: u16,
        /// Print the address without opening a browser.
        #[arg(long)]
        no_open: bool,
    },
    /// Serve the JSON API and the playback page at a fixed address.
    Serve {
        #[arg(long, default_value = "127.0.0.1:8780")]
        addr: String,
    },
}

struct App {
    store: Store,
    pool: Arc<CardPool>,
    cache: ReplayCache,
}

const INDEX_HTML: &str = include_str!("../static/index.html");

async fn index() -> Html<&'static str> {
    Html(INDEX_HTML)
}

/// Index what has been written to the store since the last look, so games
/// played while the server runs appear in it.
fn refresh(app: &App) {
    match app.store.refresh() {
        Ok(changed) => {
            for id in changed {
                app.cache.forget(&id);
            }
        }
        Err(e) => tracing::warn!("reading the store: {e:#}"),
    }
}

async fn list(
    State(app): State<Arc<App>>,
    Query(q): Query<HashMap<String, String>>,
) -> impl IntoResponse {
    let filter = q.get("q").cloned().unwrap_or_default();
    let limit = q
        .get("limit")
        .and_then(|s| s.parse().ok())
        .unwrap_or(500usize);
    refresh(&app);
    match app.store.list(&filter, limit) {
        Ok(games) => Json(serde_json::json!({
            "games": games,
            "store": app.store.dir().display().to_string(),
        }))
        .into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn game(State(app): State<Arc<App>>, Path(id): Path<String>) -> impl IntoResponse {
    match app.store.get(&id) {
        Ok(Some((meta, rec))) => {
            Json(serde_json::json!({ "meta": meta, "record": rec })).into_response()
        }
        Ok(None) => (StatusCode::NOT_FOUND, "no such game").into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn replay(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> impl IntoResponse {
    let redact = q
        .get("redact")
        .and_then(|s| s.parse::<u8>().ok())
        .filter(|p| *p < 2)
        .map(PlayerId);
    refresh(&app);
    let (meta, rec) = match app.store.get(&id) {
        Ok(Some(found)) => found,
        Ok(None) => return (StatusCode::NOT_FOUND, "no such game").into_response(),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")).into_response(),
    };
    let pool = app.pool.clone();
    let built = tokio::task::spawn_blocking(move || {
        app.cache
            .get_or_build(&id, redact, || mtg_review::replay(&pool, &rec, redact))
    })
    .await;
    match built {
        Ok(Ok(replay)) => {
            Json(serde_json::json!({ "meta": meta, "replay": *replay })).into_response()
        }
        Ok(Err(e)) => (StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

/// The store a `show` target names, and the game to open in it.
fn resolve(
    default_store: &std::path::Path,
    target: Option<&str>,
) -> Result<(Store, Option<String>)> {
    let Some(target) = target else {
        return Ok((Store::open(default_store)?, None));
    };
    let path = std::path::Path::new(target);
    if path.is_dir() {
        return Ok((Store::open_in_memory(path)?, None));
    }
    if path.is_file() {
        let dir = match path.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => std::path::Path::new("."),
        };
        let id = path
            .file_stem()
            .and_then(|s| s.to_str())
            .context("the record file has no name")?;
        return Ok((Store::open_in_memory(dir)?, Some(id.to_string())));
    }
    let store = Store::open(default_store)?;
    store.import(default_store)?;
    if store.get(target)?.is_none() {
        bail!(
            "{target} is not a record file, a directory, or a game in {}",
            default_store.display()
        );
    }
    Ok((store, Some(target.to_string())))
}

/// Open `url` in the user's browser, if this machine has one to open.
fn open_browser(url: &str) {
    let program = if cfg!(target_os = "macos") {
        "open"
    } else if std::env::var_os("DISPLAY").is_some() || std::env::var_os("WAYLAND_DISPLAY").is_some()
    {
        "xdg-open"
    } else {
        // No display (an ssh session, say): the printed address is the way in.
        return;
    };
    let _ = std::process::Command::new(program)
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

async fn serve(store: Store, listener: tokio::net::TcpListener) -> Result<()> {
    let app = Arc::new(App {
        store,
        pool: Arc::new(mtg_dsl::builtin_pool()),
        cache: ReplayCache::default(),
    });
    let router = Router::new()
        .route("/", get(index))
        .route("/favicon.ico", get(|| async { StatusCode::NO_CONTENT }))
        .route("/api/games", get(list))
        .route("/api/games/{id}", get(game))
        .route("/api/games/{id}/replay", get(replay))
        .with_state(app);
    axum::serve(listener, router)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    let cli = Cli::parse();
    match cli.command {
        Command::Import { dir } => {
            let n = Store::open(&cli.store)?.import(&dir)?;
            println!("indexed {n} records into {}", cli.store.display());
        }
        Command::Show {
            target,
            host,
            port,
            no_open,
        } => {
            let (store, game) = resolve(&cli.store, target.as_deref())?;
            let n = store.import(store.dir())?;
            let listener = match tokio::net::TcpListener::bind((host.as_str(), port)).await {
                Ok(l) => l,
                Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
                    tokio::net::TcpListener::bind((host.as_str(), 0)).await?
                }
                Err(e) => return Err(e).with_context(|| format!("binding {host}:{port}")),
            };
            let mut url = format!("http://{}/", listener.local_addr()?);
            if let Some(id) = game {
                url.push_str("#g=");
                url.push_str(&id);
            }
            println!("{n} games in {}", store.dir().display());
            println!("Serving the viewer at {url}");
            println!("Press Ctrl+C to quit.");
            if !no_open {
                open_browser(&url);
            }
            serve(store, listener).await?;
        }
        Command::Serve { addr } => {
            let store = Store::open(&cli.store)?;
            // Records dropped into the store directory are indexed on start.
            let n = store.import(store.dir())?;
            tracing::info!("{n} records in {}", cli.store.display());
            let listener = tokio::net::TcpListener::bind(&addr).await?;
            tracing::info!("review UI at http://{addr}/");
            serve(store, listener).await?;
        }
    }
    Ok(())
}
