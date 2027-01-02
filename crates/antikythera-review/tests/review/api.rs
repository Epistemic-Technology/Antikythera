//! The API the page calls, through the router and without a socket.

use antikythera_review::Store;
use antikythera_review::server::router;
use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use serde_json::Value;
use tower::ServiceExt;

use crate::{TempDir, games, pool, three_games, touch_later};

async fn get(app: &Router, uri: &str) -> (StatusCode, String, String) {
    let request = Request::builder().uri(uri).body(Body::empty()).unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let kind = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string();
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, kind, String::from_utf8(body.to_vec()).unwrap())
}

async fn json(app: &Router, uri: &str) -> Value {
    let (status, kind, body) = get(app, uri).await;
    assert_eq!(status, StatusCode::OK, "{uri}: {body}");
    assert!(kind.starts_with("application/json"), "{uri}: {kind}");
    serde_json::from_str(&body).unwrap()
}

/// A server over a directory holding the three games.
fn served(name: &str) -> (TempDir, Router) {
    let dir = TempDir::new(name);
    for (i, rec) in games().iter().enumerate() {
        let path = dir.write(&format!("game-{i}"), rec);
        touch_later(&path, 10 * (i as u64 + 1));
    }
    let store = Store::open_in_memory(dir.path()).unwrap();
    let app = router(store, pool());
    (dir, app)
}

fn ids(list: &Value) -> Vec<&str> {
    list["games"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g["id"].as_str().unwrap())
        .collect()
}

#[tokio::test]
async fn the_page_is_served() {
    let (_dir, app) = served("page");
    let (status, kind, body) = get(&app, "/").await;
    assert_eq!(status, StatusCode::OK);
    assert!(kind.starts_with("text/html"), "{kind}");
    assert!(body.contains("/api/games"));
    assert_eq!(get(&app, "/favicon.ico").await.0, StatusCode::NO_CONTENT);
    assert_eq!(get(&app, "/api/nothing").await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_list_is_filtered_and_limited() {
    let (dir, app) = served("list");
    let all = json(&app, "/api/games").await;
    assert_eq!(ids(&all), ["game-2", "game-1", "game-0"]);
    assert_eq!(all["store"], dir.path().display().to_string());
    let first = &all["games"][0];
    for field in [
        "id", "deck_a", "deck_b", "agent_a", "agent_b", "source", "result", "turns", "actions",
        "seed", "imported", "tags",
    ] {
        assert!(!first[field].is_null(), "the list has no {field}");
    }
    assert_eq!(
        ids(&json(&app, "/api/games?q=mono-black").await),
        ["game-1"]
    );
    assert_eq!(ids(&json(&app, "/api/games?q=").await).len(), 3);
    assert_eq!(ids(&json(&app, "/api/games?q=zzz").await).len(), 0);
    assert_eq!(ids(&json(&app, "/api/games?limit=1").await), ["game-2"]);
    // A limit that is not a number is the default one.
    assert_eq!(ids(&json(&app, "/api/games?limit=many").await).len(), 3);
    // `%` and `_` are what the user typed, not wildcards.
    assert_eq!(ids(&json(&app, "/api/games?q=mono%25red").await).len(), 0);
}

#[tokio::test]
async fn a_game_is_its_row_and_its_record() {
    let (_dir, app) = served("game");
    let found = json(&app, "/api/games/game-0").await;
    assert_eq!(found["meta"]["id"], "game-0");
    assert_eq!(found["meta"]["deck_a"], "mono-red");
    assert_eq!(found["record"], serde_json::to_value(&games()[0]).unwrap());
    let (status, _, body) = get(&app, "/api/games/game-9").await;
    assert_eq!(
        (status, body.as_str()),
        (StatusCode::NOT_FOUND, "no such game")
    );
}

#[tokio::test]
async fn a_replay_is_served_with_both_hands() {
    let (_dir, app) = served("replay");
    let rec = &games()[0];
    let full = json(&app, "/api/games/game-0/replay").await;
    assert_eq!(full["meta"]["id"], "game-0");
    assert_eq!(full["replay"]["kind"], "game");
    let steps = full["replay"]["steps"].as_array().unwrap();
    assert_eq!(steps.len(), rec.actions.len() + 1);
    assert_eq!(steps[0]["decision"]["chosen"], rec.actions[0]);
    assert!(steps[0]["board"]["players"][0]["hand"].is_array());
    assert!(steps[0]["board"]["players"][1]["hand"].is_array());
    assert!(!full["replay"]["cards"].as_object().unwrap().is_empty());

    // The page has no seat's view to ask for; a query changes nothing.
    assert_eq!(json(&app, "/api/games/game-0/replay?redact=0").await, full);
    // The second request is the cached replay, and the same.
    assert_eq!(json(&app, "/api/games/game-0/replay").await, full);

    let (status, _, _) = get(&app, "/api/games/game-9/replay").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_record_that_does_not_replay_says_why() {
    let (dir, app) = served("broken");
    let mut rec = games()[0].clone();
    rec.actions[2] = 9999;
    dir.write("bad-action", &rec);
    let mut rec = games()[0].clone();
    rec.decks[1][0] = "No Such Card".to_string();
    dir.write("bad-card", &rec);
    std::fs::write(dir.path().join("half.json"), "{\"seed\": 3").unwrap();

    // The two that parse are listed; their replays fail with the reason.
    let list = json(&app, "/api/games").await;
    assert_eq!(ids(&list).len(), 5);
    let (status, _, body) = get(&app, "/api/games/bad-action/replay").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(body.contains("action 2 rejected"), "{body}");
    let (status, _, body) = get(&app, "/api/games/bad-card/replay").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(body.contains("not in the corpus"), "{body}");
    assert_eq!(
        get(&app, "/api/games/half/replay").await.0,
        StatusCode::NOT_FOUND
    );
    // The others are still served.
    json(&app, "/api/games/game-1/replay").await;
}

#[tokio::test]
async fn the_server_follows_the_store_while_it_runs() {
    let (dir, app) = served("live");
    assert_eq!(ids(&json(&app, "/api/games").await).len(), 3);
    let steps = |v: &Value| v["replay"]["steps"].as_array().unwrap().len();

    // A game finishes while the page is open: the replay is there without
    // the list being asked for first.
    let path = dir.write("new", &games()[1]);
    touch_later(&path, 60);
    let first = json(&app, "/api/games/new/replay").await;
    assert_eq!(steps(&first), games()[1].actions.len() + 1);
    assert_eq!(ids(&json(&app, "/api/games").await)[0], "new");

    // The file is written again: the cached replay is not served for it.
    dir.write("new", &games()[2]);
    touch_later(&path, 120);
    let second = json(&app, "/api/games/new/replay").await;
    assert_eq!(steps(&second), games()[2].actions.len() + 1);
    assert_eq!(second["meta"]["deck_a"], "mono-blue");

    // The file is removed.
    std::fs::remove_file(&path).unwrap();
    assert_eq!(
        get(&app, "/api/games/new/replay").await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(ids(&json(&app, "/api/games").await).len(), 3);
}

#[tokio::test]
async fn a_match_is_served_with_its_games() {
    let (dir, app) = served("match");
    let rec = three_games();
    touch_later(&dir.write("m1", rec), 100);
    let list = json(&app, "/api/games").await;
    assert_eq!(ids(&list).len(), 4);
    let row = &list["games"][0];
    assert_eq!((&row["id"], &row["kind"]), (&"m1".into(), &"match".into()));
    assert_eq!(row["games"], 3);
    assert_eq!(ids(&json(&app, "/api/games?kind=match").await), ["m1"]);
    assert_eq!(ids(&json(&app, "/api/games?kind=game").await).len(), 3);
    assert_eq!(list["engine"], antikythera_core::ENGINE_VERSION);

    // The match alone: nothing is replayed for it.
    let about = json(&app, "/api/games/m1/replay").await;
    assert_eq!(about["meta"]["kind"], "match");
    assert_eq!(about["match"]["games"].as_array().unwrap().len(), 3);
    assert!(about.get("replay").is_none());

    // Each game, with the match around it.
    for n in 1..=3 {
        let game = json(&app, &format!("/api/games/m1/replay?game={n}")).await;
        let steps = game["replay"]["steps"].as_array().unwrap().len();
        assert_eq!(steps, rec.games[n - 1].record.actions.len() + 1);
        assert_eq!(game["match"], about["match"]);
        assert_eq!(game["replay"]["check"]["ok"], true);
    }
    for n in ["0", "4", "two"] {
        let (status, _, _) = get(&app, &format!("/api/games/m1/replay?game={n}")).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "game {n}");
    }
}

#[tokio::test]
async fn another_versions_game_is_not_passed_off_as_the_recorded_one() {
    let (dir, app) = served("versions");
    let mut rec = games()[0].clone();
    rec.engine_version = "0.0.1".to_string();
    dir.write("old", &rec);
    let (status, kind, body) = get(&app, "/api/games/old/replay").await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(kind.starts_with("application/json"), "{kind}");
    let refused: Value = serde_json::from_str(&body).unwrap();
    assert!(refused.get("replay").is_none());
    assert_eq!(refused["check"]["recorded_by"], "0.0.1");
    assert_eq!(refused["steps"], rec.actions.len() + 1);
    assert!(
        refused["error"]
            .as_str()
            .unwrap()
            .contains("recorded 0.0.1, current")
    );
    // Asked for anyway, it comes marked.
    let forced = json(&app, "/api/games/old/replay?best_effort=1").await;
    assert_eq!(forced["replay"]["check"]["ok"], false);

    // With a trace that agrees it is the recorded game.
    rec.add_trace(&pool());
    dir.write("old-traced", &rec);
    let shown = json(&app, "/api/games/old-traced/replay").await;
    assert_eq!(shown["replay"]["check"]["ok"], true);
    assert_eq!(
        shown["replay"]["check"]["mismatches"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    // In a match it is a game's own record that is refused.
    let mut m = three_games().clone();
    m.games[1].record.engine_version = "0.0.1".to_string();
    m.games[1].record.trace = None;
    dir.write("m-old", &m);
    json(&app, "/api/games/m-old/replay?game=1").await;
    let (status, _, body) = get(&app, "/api/games/m-old/replay?game=2").await;
    assert_eq!(status, StatusCode::CONFLICT);
    let refused: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(refused["match"]["games"].as_array().unwrap().len(), 3);
}

#[tokio::test]
async fn the_list_names_the_files_it_cannot_read() {
    let (dir, app) = served("unread");
    std::fs::write(dir.path().join("half.json"), "{\"seed\": 3").unwrap();
    let list = json(&app, "/api/games").await;
    assert_eq!(ids(&list).len(), 3);
    assert_eq!(list["unread"][0]["file"], "half.json");
    assert!(!list["unread"][0]["why"].as_str().unwrap().is_empty());
}
