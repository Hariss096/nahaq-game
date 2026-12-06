use leptos::{prelude::*, task::spawn_local};
use rigged_shared::{Attribution, api::Ledger};

use crate::{api, copy, session::Session};

fn pct(part: i64, whole: i64) -> String {
    if whole == 0 {
        "n/a".into()
    } else {
        format!("{:.0}%", part as f64 / whole as f64 * 100.0)
    }
}

fn rank(avg: Option<f64>) -> String {
    avg.map(|a| format!("{a:.1}"))
        .unwrap_or_else(|| "n/a".into())
}

fn ledger_view(l: Ledger) -> impl IntoView {
    let count = |choice: Attribution, rigged: bool| {
        l.attributions
            .iter()
            .find(|a| a.choice == choice && a.rigged == rigged)
            .map(|a| a.count)
            .unwrap_or(0)
    };
    let answered = |rigged: bool| {
        Attribution::ALL
            .iter()
            .map(|&c| count(c, rigged))
            .sum::<i64>()
    };
    let self_credit = |rigged: bool| {
        Attribution::ALL
            .iter()
            .filter(|c| c.credits_self())
            .map(|&c| count(c, rigged))
            .sum::<i64>()
    };
    let (with_answers, without_answers) = (answered(true), answered(false));
    let summary = format!(
        "With a hidden edge you credited your own skill or strategy {} of {} times ({}). Without one: {} of {} ({}).",
        self_credit(true),
        with_answers,
        pct(self_credit(true), with_answers),
        self_credit(false),
        without_answers,
        pct(self_credit(false), without_answers),
    );

    let attribution_rows = Attribution::ALL
        .into_iter()
        .map(|c| {
            view! {
                <tr>
                    <td>{c.label()}</td>
                    <td class="num">{count(c, true)}</td>
                    <td class="num">{count(c, false)}</td>
                </tr>
            }
        })
        .collect_view();

    let recent = l
        .recent
        .into_iter()
        .map(|r| {
            let date = r.played_at.get(..10).unwrap_or_default().to_owned();
            let rigged = r.advantage.is_rigged();
            view! {
                <tr class:rigged=rigged>
                    <td>{date}</td>
                    <td><span class="edge" class:none=!rigged>{copy::edge_label(r.advantage)}</span></td>
                    <td class="num">{r.coins}</td>
                    <td class="num">"#" {r.rank} " / " {r.field_size}</td>
                    <td>{r.attribution.map(|a| a.label()).unwrap_or("No answer")}</td>
                </tr>
            }
        })
        .collect_view();

    view! {
        <div class="stats">
            <div class="stat"><span class="value">{l.rounds}</span><span class="label">"Races"</span></div>
            <div class="stat"><span class="value">{l.wins}</span><span class="label">"Wins"</span></div>
            <div class="stat"><span class="value">{l.rigged_rounds}</span><span class="label">"Races with an edge"</span></div>
            <div class="stat"><span class="value">{l.rigged_wins}</span><span class="label">"Wins with an edge"</span></div>
            <div class="stat"><span class="value">{rank(l.avg_rank_rigged)}</span><span class="label">"Avg rank with edge"</span></div>
            <div class="stat"><span class="value">{rank(l.avg_rank_fair)}</span><span class="label">"Avg rank without"</span></div>
        </div>
        <p class="verdict">{summary}</p>
        <h2>"What you said decided it"</h2>
        <div class="scroll">
            <table>
                <thead><tr><th>"Answer"</th><th>"With edge"</th><th>"Without"</th></tr></thead>
                <tbody>{attribution_rows}</tbody>
            </table>
        </div>
        <h2>"Recent races"</h2>
        <div class="scroll">
            <table>
                <thead><tr><th>"Date"</th><th>"Edge"</th><th>"Coins"</th><th>"Place"</th><th>"You said"</th></tr></thead>
                <tbody>{recent}</tbody>
            </table>
        </div>
    }
}

#[component]
pub fn LedgerPage() -> impl IntoView {
    let session = Session::get();
    let data = RwSignal::new(None::<Result<Ledger, String>>);
    Effect::new(move |_| {
        if session.registered() {
            spawn_local(async move {
                let result = api::ledger().await;
                let _ = data.try_set(Some(result));
            });
        }
    });

    let content = move || {
        if !session.loaded.get() {
            return view! { <p class="notice">"Opening the ledger"</p> }.into_any();
        }
        if !session.registered() {
            let played = session.me.get().map(|m| m.rounds_played).unwrap_or(0);
            return view! {
                <p>"The ledger is where your races are filed: how often you had help, how you placed, and what you said decided it. It opens when you sign up."</p>
                {(played > 0).then(|| view! { <p class="note">"You already have " {played} " races waiting as a guest."</p> })}
                <a class="button primary" href="/account">"Sign up to open it"</a>
            }
            .into_any();
        }
        match data.get() {
            None => view! { <p class="notice">"Opening the ledger"</p> }.into_any(),
            Some(Err(e)) => view! { <p class="error">{e}</p> }.into_any(),
            Some(Ok(l)) if l.rounds == 0 => view! {
                <p>"Nothing filed yet."</p>
                <a class="button primary" href="/play">"Run your first race"</a>
            }
            .into_any(),
            Some(Ok(l)) => ledger_view(l).into_any(),
        }
    };

    view! {
        <section class="panel ledger">
            <p class="kicker">"Ledger"</p>
            <h1>{move || session.me.get().filter(|m| m.registered).map(|m| m.name).unwrap_or_else(|| "Your ledger".into())}</h1>
            {content}
        </section>
    }
}
