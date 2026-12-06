use leptos::{prelude::*, task::spawn_local};
use leptos_router::hooks::use_navigate;
use rigged_shared::api::GlobalStats;

use crate::{api, session::Session};

fn evidence(s: &GlobalStats) -> Option<String> {
    if s.human_wins == 0 {
        return None;
    }
    let pct = (s.rigged_wins as f64 / s.human_wins as f64 * 100.0).round();
    let mut line = format!(
        "{} races filed so far. Of the {} won by people, {pct}% went to someone holding a hidden edge.",
        s.rounds, s.human_wins
    );
    if s.rigged_wins_answered > 0 {
        line.push_str(&format!(
            " Asked what decided it, {} of the {} who answered credited their own skill or strategy.",
            s.rigged_wins_credit_self, s.rigged_wins_answered
        ));
    }
    Some(line)
}

#[component]
pub fn Home() -> impl IntoView {
    let session = Session::get();
    let stats = RwSignal::new(None::<GlobalStats>);
    spawn_local(async move {
        if let Ok(s) = api::global().await {
            let _ = stats.try_set(Some(s));
        }
    });

    let navigate = use_navigate();
    let room_error = RwSignal::new(None::<String>);
    let open_room = move |_| {
        let navigate = navigate.clone();
        spawn_local(async move {
            match api::create_room().await {
                Ok(room) => navigate(&format!("/play?room={}", room.code), Default::default()),
                Err(err) => room_error.set(Some(err)),
            }
        });
    };

    view! {
        <section class="hero">
            <p class="kicker">"Case file 07 · nahaq.com"</p>
            <h1>"Rigged"</h1>
            <p class="lede">
                "A 60-second coin race for up to eight players. Same arena, same coins, same rules. "
                "Except half the field is quietly dealt an edge, and nobody is told until the end."
            </p>
            <div class="actions">
                <a class="button primary" href="/play">"Play now"</a>
                <Show when=move || session.registered()>
                    <button class="button" on:click=open_room.clone()>"Open a private room"</button>
                </Show>
            </div>
            {move || room_error.get().map(|e| view! { <p class="error">{e}</p> })}
            <p class="fineprint">"No signup needed to play. Empty seats are filled by bots, and bots are labelled."</p>
        </section>

        <section class="how">
            <h2>"How a race works"</h2>
            <ol>
                <li><strong>"Race."</strong> " Sixty seconds to collect more coins than anyone else."</li>
                <li><strong>"Answer."</strong> " Before anything is revealed, say what decided your result: skill, strategy, luck, or a rigged game."</li>
                <li><strong>"Reveal."</strong> " See who had which edge, and what each of them said."</li>
            </ol>
        </section>

        {move || stats.get().and_then(|s| evidence(&s)).map(|line| view! {
            <section class="evidence">
                <span class="stamp small">"Evidence"</span>
                <p>{line}</p>
            </section>
        })}

        <section class="perks">
            <h2>"Sign up and you get"</h2>
            <ul>
                <li><strong>"The Ledger."</strong> " Every race you ran, which ones you had help in, and what you said decided them."</li>
                <li><strong>"Private rooms."</strong> " A five-letter code for friends. You decide when the race starts."</li>
                <li><strong>"Your guest races."</strong> " Signing up keeps everything you played before."</li>
            </ul>
            <p class="fineprint">"Username and password only. No email, no ads, no tracking. One cookie keeps you signed in."</p>
            <Show when=move || !session.registered()>
                <a class="button" href="/account">"Sign up"</a>
            </Show>
        </section>
    }
}
