//! The JSON API and the playback page, as a router a test can call
//! without a socket.

use std::collections::HashMap;
use std::sync::Arc;

use antikythera_core::ENGINE_VERSION;
use antikythera_core::card::CardPool;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Json, Response};
use axum::routing::get;

use crate::{GameMeta, Record, ReplayCache, Store, matches, play_back};

struct App {
    store: Store,
    pool: Arc<CardPool>,
    cache: ReplayCache,
}

const INDEX_HTML: &str = include_str!("../static/index.html");

async fn index() -> Html<&'static str> {
    Html(INDEX_HTML)
}

fn failed(e: &anyhow::Error) -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")).into_response()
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

/// The games and matches: `q` filters by text, `kind` is `game` or `match`
/// for one of them.
async fn list(
    State(app): State<Arc<App>>,
    Query(q): Query<HashMap<String, String>>,
) -> impl IntoResponse {
    let filter = q.get("q").cloned().unwrap_or_default();
    let limit = q
        .get("limit")
        .and_then(|s| s.parse().ok())
        .unwrap_or(500usize);
    let kind = q.get("kind").map_or("", String::as_str);
    refresh(&app);
    match app.store.list_kind(kind, &filter, limit) {
        Ok(games) => Json(serde_json::json!({
            "games": games,
            "store": app.store.dir().display().to_string(),
            "engine": ENGINE_VERSION,
            "unread": app.store.unread(),
        }))
        .into_response(),
        Err(e) => failed(&e),
    }
}

async fn game(State(app): State<Arc<App>>, Path(id): Path<String>) -> impl IntoResponse {
    refresh(&app);
    match app.store.get(&id) {
        Ok(Some((meta, rec))) => {
            Json(serde_json::json!({ "meta": meta, "record": rec })).into_response()
        }
        Ok(None) => (StatusCode::NOT_FOUND, "no such game").into_response(),
        Err(e) => failed(&e),
    }
}

/// A game played back: `{meta, replay}`. For a match, `?game=N` (from 1)
/// names the game and the answer has the `match` too; without it the
/// answer is `{meta, match}`.
///
/// A replay that is not the recorded game, or can't be told to be, is an
/// error with the reason and how many steps there are to see:
/// `?best_effort=1` gives them.
async fn replay(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    refresh(&app);
    let (meta, rec) = match app.store.get(&id) {
        Ok(Some(found)) => found,
        Ok(None) => return (StatusCode::NOT_FOUND, "no such game").into_response(),
        Err(e) => return failed(&e),
    };
    let best_effort = q.get("best_effort").is_some_and(|v| v == "1");
    let (rec, game, of) = match rec {
        Record::Game(rec) => (*rec, 0, None),
        Record::Match(m) => {
            let detail = matches::detail(&m);
            let Some(n) = q.get("game") else {
                return Json(serde_json::json!({ "meta": meta, "match": detail })).into_response();
            };
            let n: usize = n.parse().unwrap_or(0);
            let Some(g) = n.checked_sub(1).and_then(|i| m.games.into_iter().nth(i)) else {
                return (StatusCode::NOT_FOUND, "no such game in the match").into_response();
            };
            (g.record, n, Some(detail))
        }
    };
    let pool = app.pool.clone();
    // Replaying and writing out a long game are both work for a thread.
    let answer = tokio::task::spawn_blocking(move || {
        let played = app
            .cache
            .game_or_build(&id, game, || play_back(&pool, &rec));
        match played {
            Ok(replay) => played_back(&meta, &replay, of.as_ref(), best_effort),
            Err(e) => failed(&e),
        }
    })
    .await;
    answer.unwrap_or_else(|e| failed(&e.into()))
}

fn played_back(
    meta: &GameMeta,
    replay: &crate::Replay,
    of: Option<&matches::MatchDetail>,
    best_effort: bool,
) -> Response {
    let mut body = serde_json::json!({ "meta": meta });
    if let Some(m) = of {
        body["match"] = serde_json::json!(m);
    }
    if replay.check.ok || best_effort {
        #[derive(serde::Serialize)]
        struct Played<'a> {
            #[serde(flatten)]
            about: serde_json::Value,
            replay: &'a crate::Replay,
        }
        return Json(Played {
            about: body,
            replay,
        })
        .into_response();
    }
    body["error"] = replay.check.why().into();
    body["check"] = serde_json::json!(replay.check);
    body["steps"] = replay.steps.len().into();
    let status = if replay.check.mismatches.is_empty() {
        StatusCode::INTERNAL_SERVER_ERROR
    } else {
        StatusCode::CONFLICT
    };
    (status, Json(body)).into_response()
}

/// The playback page and the API over `store`, replaying against `pool`.
pub fn router(store: Store, pool: Arc<CardPool>) -> Router {
    let app = Arc::new(App {
        store,
        pool,
        cache: ReplayCache::default(),
    });
    Router::new()
        .route("/", get(index))
        .route("/favicon.ico", get(|| async { StatusCode::NO_CONTENT }))
        .route("/api/games", get(list))
        .route("/api/games/{id}", get(game))
        .route("/api/games/{id}/replay", get(replay))
        .with_state(app)
}
