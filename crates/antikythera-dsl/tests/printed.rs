//! The table of one card's own wordings (`src/printed.rs`): sorted, and
//! every row still changes the text its card's statements print.

use std::collections::HashMap;

use antikythera_dsl::ast::Card;
use antikythera_dsl::{printed, render};

#[test]
fn rows_are_in_order_for_the_search() {
    for w in printed::ROWS.windows(2) {
        assert!(w[0].card < w[1].card, "{} is out of order", w[1].card);
    }
}

#[test]
fn every_row_is_used() {
    let cards = antikythera_dsl::builtin_cards().expect("the cards load");
    let by_name: HashMap<&str, &Card> = cards
        .iter()
        .flat_map(|c| std::iter::once(c).chain(&c.faces))
        .map(|c| (c.name.as_str(), c))
        .collect();
    for row in printed::ROWS {
        let card = by_name
            .get(row.card)
            .unwrap_or_else(|| panic!("no card or face is named {}", row.card));
        let mut text = render::plain_text(card, &by_name);
        for (plain, printed) in row.wording {
            assert!(
                text.contains(plain),
                "{}: nothing prints {plain:?} in\n{text}",
                row.card
            );
            text = text.replacen(plain, printed, 1);
        }
        assert_eq!(text, render::oracle_text(card, &by_name), "{}", row.card);
    }
}
