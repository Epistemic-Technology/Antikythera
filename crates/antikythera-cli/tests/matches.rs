//! Matches through the command line: `aky sim --best-of`, `aky play
//! --best-of`, and `aky replay` of what they write.

use std::io::Write as _;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

fn dir(name: &str) -> PathBuf {
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn aky(args: &[&str], input: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_aky"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // The program may stop reading before the input ends.
    let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
    child.wait_with_output().unwrap()
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

#[test]
fn sim_plays_and_records_matches() {
    let d = dir("sim_matches");
    let path = d.to_str().unwrap();
    let o = aky(
        &[
            "sim",
            "--best-of",
            "3",
            "--games",
            "3",
            "--seed",
            "5",
            "--record-dir",
            path,
        ],
        "",
    );
    assert!(o.status.success(), "{}", text(&o));
    assert!(text(&o).contains("3 matches, best of 3"), "{}", text(&o));
    for seed in 5..8 {
        let file = d.join(format!("match-{seed}.json"));
        let o = aky(&["replay", "--check", file.to_str().unwrap()], "");
        assert!(o.status.success(), "{}", text(&o));
        assert!(text(&o).contains("replay matches the match record"));
    }
    let o = aky(&["sim", "--best-of", "2"], "");
    assert!(!o.status.success());
    assert!(text(&o).contains("odd"), "{}", text(&o));
}

/// The human always takes the first option: every question, between games
/// too, is answered, and the match is recorded; so is one quit part-way.
#[test]
fn play_plays_and_records_a_match() {
    let d = dir("play_match");
    let deck = d.join("deck.txt");
    std::fs::write(
        &deck,
        "56 Mountain\n4 Lightning Bolt\n\nSideboard\n4 Shatter\n",
    )
    .unwrap();
    let deck = format!("file:{}", deck.display());
    for (name, input) in [
        ("whole", "1\n".repeat(20_000)),
        ("quit", "1\n1\nq\n".into()),
    ] {
        let file = d.join(format!("{name}.json"));
        let o = aky(
            &[
                "play",
                "--best-of",
                "3",
                "--deck",
                &deck,
                "--opponent",
                "mono-red",
                "--record",
                file.to_str().unwrap(),
            ],
            &input,
        );
        let out = text(&o);
        assert!(o.status.success(), "{out}");
        assert_eq!(out.contains("Match over"), name == "whole");
        if name == "whole" {
            assert!(out.contains("Sideboard for game 2: 60 cards"));
            assert!(out.contains("bring in Shatter"));
        }
        let o = aky(&["replay", "--check", file.to_str().unwrap()], "");
        assert!(o.status.success(), "{}", text(&o));
    }
}
