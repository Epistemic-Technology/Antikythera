//! A client plays whole matches through the tools, in process: sideboarding
//! a card at a time and by the tool, who chooses to play or draw, the
//! score, the record, and that the opponent's sideboarding stays hidden.

use std::path::PathBuf;
use std::sync::Arc;

use antikythera_match::{GameEntry, MatchRecord};
use antikythera_mcp::{Games, MtgServer};
use rmcp::ServiceExt;
use rmcp::model::{CallToolRequestParams, CallToolResult, ContentBlock};
use rmcp::service::{RoleClient, RunningService};
use serde_json::{Value, json};

struct Client(RunningService<RoleClient, ()>);

/// A tool's reply: its text, its structured content, and whether it failed.
struct Reply {
    text: String,
    json: Value,
    failed: bool,
}

impl Client {
    async fn connect(games: Arc<Games>) -> anyhow::Result<Client> {
        let (server_io, client_io) = tokio::io::duplex(1 << 16);
        tokio::spawn(async move {
            let service = MtgServer::new(games).serve(server_io).await?;
            service.waiting().await?;
            anyhow::Ok(())
        });
        Ok(Client(().serve(client_io).await?))
    }

    async fn call(&self, tool: &'static str, args: Value) -> Reply {
        let args = args.as_object().cloned().expect("object");
        let r: CallToolResult = self
            .0
            .call_tool(CallToolRequestParams::new(tool).with_arguments(args))
            .await
            .expect("the call goes through");
        let text = r
            .content
            .iter()
            .filter_map(|c| match c {
                ContentBlock::Text(t) => Some(t.text.as_str()),
                _ => None,
            })
            .collect();
        Reply {
            text,
            json: r.structured_content.unwrap_or_default(),
            failed: r.is_error == Some(true),
        }
    }

    /// `call`, for one that must work.
    async fn ok(&self, tool: &'static str, args: Value) -> Reply {
        let r = self.call(tool, args).await;
        assert!(!r.failed, "{tool}: {}", r.text);
        r
    }

    async fn act(&self, id: &str, option: &str) -> Reply {
        self.ok("act", json!({"game_id": id, "option": option}))
            .await
    }
}

/// A deck list file for the tests, as the tools name it.
fn deck(name: &str, list: &str) -> String {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::write(&path, list).expect("deck file");
    format!("file:{}", path.display())
}

/// Play the game under way, trying to win or doing nothing, until the match
/// asks something between games or is over.
async fn play_game(client: &Client, id: &str, mut r: Reply, to_win: bool) -> Reply {
    for _ in 0..5000 {
        if r.json["over"] == true || r.json["step"] == "BetweenGames" {
            return r;
        }
        let options: Vec<&str> = r.json["options"]
            .as_array()
            .expect("options")
            .iter()
            .filter_map(|o| o["text"].as_str())
            .collect();
        let wanted: &[&str] = if to_win {
            &["keep", "play ", "cast ", "add attacker", "attack with"]
        } else {
            &["keep", "pass", "done", "no "]
        };
        let pick = wanted
            .iter()
            .find_map(|w| options.iter().rposition(|o| o.starts_with(w)))
            .unwrap_or(0);
        r = client.act(id, &(pick + 1).to_string()).await;
    }
    panic!("the game did not end");
}

fn count(cards: &Value, name: &str) -> u64 {
    cards
        .as_array()
        .expect("a card list")
        .iter()
        .find(|c| c["name"] == name)
        .map_or(0, |c| c["count"].as_u64().expect("count"))
}

const GOBLINS: &str = "24 Mountain\n36 Raging Goblin\n\nSideboard\n4 Shock\n";

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn a_client_plays_a_match_with_sideboarding() -> anyhow::Result<()> {
    let pool = Arc::new(antikythera_dsl::builtin_pool());
    let records = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("match-records");
    let _ = std::fs::remove_dir_all(&records);
    let games = Games::new(pool.clone()).with_record_dir(Some(records.clone()));
    let client = Client::connect(Arc::new(games)).await?;

    let info = client.0.peer_info().expect("server info");
    let about = info
        .server_info
        .as_ref()
        .and_then(|i| i.description.clone())
        .unwrap_or_default();
    assert!(about.contains("unofficial Fan Content"), "{about}");

    let goblins = deck("goblins.txt", GOBLINS);
    let bears = deck("bears.txt", "56 Forest\n4 Grizzly Bears\n");
    let new =
        |best_of: u32| json!({"deck_a": goblins, "deck_b": bears, "seed": 3, "best_of": best_of});
    let r = client.call("new_game", new(2)).await;
    assert!(r.failed && r.text.contains("odd"), "{}", r.text);

    let mut r = client.ok("new_game", new(3)).await;
    let id = r.json["game_id"].as_str().expect("id").to_string();
    let named = json!({"game_id": id});
    if r.json["kind"] == "PlayOrDraw" {
        r = client.act(&id, "play").await;
    }
    assert_eq!(r.json["match"]["game"], 1);
    // Nothing to sideboard for during a game.
    let early = client.call("sideboard", named.clone()).await;
    assert!(early.failed, "{}", early.text);

    // Game one, won. The loser chooses for the next, after sideboarding.
    r = play_game(&client, &id, r, true).await;
    assert_eq!(r.json["match"]["wins"], json!([1, 0]), "{}", r.text);
    assert!(r.text.contains("=== Game 1 over: P1 won"), "{}", r.text);
    assert_eq!(
        (&r.json["kind"], &r.json["player"]),
        (&json!("Sideboard"), &json!(0))
    );

    // The structured content alone is enough to go on.
    assert_eq!(count(&r.json["match"]["sideboard"], "Shock"), 4);
    let events = r.json["events"].as_array().expect("events");
    assert!(
        events
            .iter()
            .any(|e| e.as_str().is_some_and(|e| e.contains("Game 1 over"))),
        "{events:?}"
    );

    // One card for another, a move at a time.
    client.act(&id, "take out Raging Goblin").await;
    let short = client
        .call("act", json!({"game_id": id, "option": "done"}))
        .await;
    assert!(
        short.failed,
        "59 cards are not a deck, so done is not offered"
    );
    client.act(&id, "bring in Shock").await;
    r = client.act(&id, "done").await;
    assert_eq!(r.json["match"]["game"], 2, "{}", r.text);
    assert!(
        r.text.contains("=== Game 2 of the match: P2 chose to"),
        "the loser of game 1 chose: {}",
        r.text
    );
    let state = client.ok("get_state", named.clone()).await.json;
    assert!(state["players"].is_array(), "the board is there too");
    let m = &state["match"];
    assert_eq!(m["board_game"], 2);
    assert_eq!(
        (count(&m["main"], "Shock"), count(&m["sideboard"], "Shock")),
        (1, 3)
    );
    assert_eq!(count(&m["main"], "Raging Goblin"), 35);
    assert_eq!(count(&m["registered_main"], "Raging Goblin"), 36);

    // Game two, lost. This time a whole plan at once, and bad ones first.
    r = play_game(&client, &id, r, false).await;
    assert_eq!(r.json["match"]["wins"], json!([1, 1]), "{}", r.text);
    for bad in [
        json!({"game_id": id, "take_out": ["2 Raging Goblin"]}),
        json!({"game_id": id, "take_out": ["Shatter"], "bring_in": ["Shock"]}),
        json!({"game_id": id, "take_out": ["4 Raging Goblin"], "bring_in": ["4 Shock"]}),
    ] {
        let r = client.call("sideboard", bad).await;
        assert!(r.failed, "{}", r.text);
    }
    let m = client.ok("get_state", named.clone()).await.json["match"].take();
    assert_eq!(m["board_game"], 2, "between games: the last game's board");
    assert_eq!(count(&m["main"], "Shock"), 1, "a bad plan changes nothing");
    let plan =
        json!({"game_id": id, "take_out": ["2 raging goblin"], "bring_in": ["Shock", "Shock"]});
    r = client.ok("sideboard", plan).await;
    assert_eq!(
        r.json["kind"], "PlayOrDraw",
        "the loser chooses: {}",
        r.text
    );
    assert_eq!(r.json["player"], 0);
    let early = client.call("get_record", named.clone()).await;
    assert!(
        early.failed,
        "the record would show the opponent's sideboarding"
    );

    // Game three, won, and with it the match.
    r = client.act(&id, "draw").await;
    r = play_game(&client, &id, r, true).await;
    assert_eq!(
        (&r.json["over"], &r.json["result"]),
        (&json!(true), &json!("you win")),
        "{}",
        r.text
    );
    assert_eq!(r.json["match"]["wins"], json!([2, 1]));
    let late = client
        .call("act", json!({"game_id": id, "option": "1"}))
        .await;
    assert!(late.failed && late.text.contains("the match is over"));

    // One log for the match, whose cursor runs on from game to game.
    let log = client.ok("get_log", named.clone()).await;
    for line in ["=== Game 1 of the match", "=== Game 3 over: P1 won"] {
        assert!(log.text.contains(line), "no {line:?} in the log");
    }
    let again = json!({"game_id": id, "since": log.json["cursor"]});
    let rest = client.ok("get_log", again).await.json;
    assert_eq!(rest["events"], json!([]));

    // The record: who chose, the swaps in the decks played, and a replay.
    let text = client.ok("get_record", named).await.text;
    let rec: MatchRecord = serde_json::from_str(&text)?;
    assert_eq!(rec.games.len(), 3);
    assert_eq!((rec.games[1].chooser, rec.games[2].chooser), (1, 0));
    assert_eq!(rec.games[2].record.starting_player.map(|p| p.0), Some(1));
    let shocks = |g: &GameEntry| g.record.decks[0].iter().filter(|c| *c == "Shock").count();
    assert_eq!(rec.games.iter().map(shocks).collect::<Vec<_>>(), [0, 1, 3]);
    let check = rec.replay_verified(&pool, false)?;
    assert!(check.reproduced(), "{}", check.report());
    let saved: Vec<_> = std::fs::read_dir(&records)?.collect::<Result<_, _>>()?;
    assert_eq!(saved.len(), 1, "one record for the match");
    assert_eq!(std::fs::read_to_string(saved[0].path())?, text);
    client.0.cancel().await?;
    Ok(())
}

/// The random agent sideboards. The client, in the second seat, is asked
/// after it has, and learns nothing of it.
#[tokio::test]
async fn the_opponents_sideboarding_is_hidden() -> anyhow::Result<()> {
    let games = Games::new(Arc::new(antikythera_dsl::builtin_pool()));
    let client = Client::connect(Arc::new(games)).await?;
    let new = json!({
        "deck_a": deck("forests.txt", "60 Forest\n\nSideboard\n15 Shatter\n"),
        "deck_b": deck("goblins-2.txt", GOBLINS),
        "seat": 1, "seed": 1, "opponent": "random", "best_of": 3,
    });
    let mut r = client.ok("new_game", new).await;
    let id = r.json["game_id"].as_str().expect("id").to_string();
    if r.json["kind"] == "PlayOrDraw" {
        r = client.act(&id, "play").await;
    }
    r = play_game(&client, &id, r, true).await;
    assert_eq!(r.json["match"]["wins"], json!([0, 1]), "{}", r.text);
    for kind in ["Sideboard", "Mulligan"] {
        assert_eq!(
            (&r.json["kind"], &r.json["player"]),
            (&json!(kind), &json!(1))
        );
        let named = json!({"game_id": id});
        let mut seen = format!("{}{}", r.text, r.json);
        for tool in ["get_state", "get_decision", "get_log", "legal_summary"] {
            let r = client.ok(tool, named.clone()).await;
            seen += &r.text;
            seen += &r.json.to_string();
        }
        assert!(!seen.contains("Shatter"), "{seen}");
        assert!(client.call("get_record", named.clone()).await.failed);
        if kind == "Sideboard" {
            r = client.ok("sideboard", named).await;
        }
    }
    r = play_game(&client, &id, r, true).await;
    while r.json["over"] != true {
        r = client.act(&id, "1").await;
        r = play_game(&client, &id, r, true).await;
    }
    let text = client.ok("get_record", json!({"game_id": id})).await.text;
    let rec: MatchRecord = serde_json::from_str(&text)?;
    assert!(
        rec.choices
            .iter()
            .any(|c| c.game == 2 && c.player == 0 && c.choice == "bring in Shatter"),
        "the opponent did sideboard, so there was something to hide"
    );
    client.0.cancel().await?;
    Ok(())
}
