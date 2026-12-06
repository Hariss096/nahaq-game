//! Rigged browser client: Leptos (CSR) compiled to WebAssembly.

mod api;
mod copy;
mod game;
mod pages;
mod session;

use leptos::prelude::*;
use leptos_router::{
    components::{Route, Router, Routes},
    path,
};

use crate::session::Session;

fn main() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(App);
}

#[component]
fn App() -> impl IntoView {
    let session = Session::provide();
    let account_label = move || match session.me.get() {
        Some(me) if me.registered => me.name,
        _ => "Sign up".to_owned(),
    };

    view! {
        <Router>
            <header class="masthead">
                <a href="/" class="wordmark">"Rigged"</a>
                <nav>
                    <a href="/play">"Play"</a>
                    <a href="/ledger">"Ledger"</a>
                    <a href="/account" class="account-link">{account_label}</a>
                </nav>
            </header>
            <main>
                <Routes fallback=|| view! { <p class="notice">"Nothing is filed under this address."</p> }>
                    <Route path=path!("/") view=pages::home::Home />
                    <Route path=path!("/play") view=pages::play::Play />
                    <Route path=path!("/account") view=pages::account::Account />
                    <Route path=path!("/ledger") view=pages::ledger::LedgerPage />
                    <Route path=path!("/privacy") view=pages::legal::Privacy />
                    <Route path=path!("/impressum") view=pages::legal::Impressum />
                </Routes>
            </main>
            <footer class="colophon">
                <p>
                    "A " <a href="https://nahaq.com">"nahaq.com"</a> " game. "
                    <span lang="ur">"ناحق"</span> " is Urdu for injustice."
                </p>
                <p class="fineprint">"Built in Rust: Axum on the server, Leptos compiled to WebAssembly in your browser."</p>
                <p class="legal-links">
                    <a href="/privacy">"Privacy"</a>
                    <a href="/impressum">"Impressum"</a>
                </p>
            </footer>
        </Router>
    }
}
