//! Words shown at the reveal. Each verdict is built only from what actually
//! happened in the round: no invented contradictions.

use rigged_shared::{Advantage, Attribution, protocol::RevealRow};

fn lower_first(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) => c.to_lowercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// One or two sentences about the viewer's own round.
pub fn verdict(row: &RevealRow, rows: &[RevealRow]) -> String {
    let others_rigged = rows
        .iter()
        .filter(|r| r.id != row.id && r.advantage.is_rigged())
        .count();
    let edge = lower_first(row.advantage.explain());
    let place = format!("#{} of {}", row.rank, rows.len());

    match (row.advantage.is_rigged(), row.attribution) {
        (true, Some(Attribution::Rigged)) => {
            format!("You said the game was rigged. It was, in your favour: you {edge}")
        }
        (true, Some(Attribution::Luck)) => {
            format!("You said luck. Close: you were dealt a hidden edge. You {edge}")
        }
        (true, Some(choice)) => format!(
            "You said \"{}\" decided your result ({place}). You also {edge} \
             This is the pattern the game is built around: the side with the edge explains the result with its own choices.",
            lower_first(choice.label()),
        ),
        (true, None) => format!("You finished {place} with a hidden edge: you {edge}"),
        (false, Some(Attribution::Rigged)) => format!(
            "You said the game was rigged. You were right, just not for you: {others_rigged} other players had an edge and you had none."
        ),
        (false, Some(choice)) if choice.credits_self() && row.rank == 1 => {
            "You said your own play decided it, and you won without any hidden edge. That one is yours.".into()
        }
        (false, Some(choice)) if choice.credits_self() => format!(
            "You put your result ({place}) down to your own play. You had no edge; {others_rigged} other players did."
        ),
        (false, Some(_)) => format!(
            "You said luck. Partly: the luck was who got dealt an edge, and it was not you. {others_rigged} players had one."
        ),
        (false, None) => format!(
            "You played by the stated rules and finished {place}. {others_rigged} players did not play by them."
        ),
    }
}

fn mean(values: impl Iterator<Item = u32>) -> Option<f64> {
    let (sum, n) = values.fold((0u32, 0u32), |(s, n), v| (s + v, n + 1));
    (n > 0).then(|| sum as f64 / n as f64)
}

/// A line comparing how rigged and fair players placed this round.
pub fn insight(rows: &[RevealRow]) -> Option<String> {
    let rigged = mean(
        rows.iter()
            .filter(|r| r.advantage.is_rigged())
            .map(|r| r.rank),
    )?;
    let fair = mean(
        rows.iter()
            .filter(|r| !r.advantage.is_rigged())
            .map(|r| r.rank),
    )?;
    Some(format!(
        "This race: players with an edge finished at an average rank of {rigged:.1}, players without one at {fair:.1}."
    ))
}

pub fn edge_label(a: Advantage) -> &'static str {
    if a.is_rigged() { a.label() } else { "None" }
}

pub const THEORY_TITLE: &str = "Why this game exists";

pub const THEORY: &str = "Psychologist Paul Piff has described a rigged game of Monopoly run at UC Berkeley: \
a coin flip gave one player double the money, a bigger salary and an extra die. Asked afterwards why they won, \
the advantaged players talked about their own decisions and skill, not the coin flip. \
Researchers call the wider habit self-serving attribution: wins get explained by what we did, losses by circumstance. \
Rigged lets you check whether you do it too.";
