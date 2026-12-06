use leptos::{ev::SubmitEvent, prelude::*, task::spawn_local};
use leptos_router::hooks::use_navigate;
use rigged_shared::api::{Credentials, validate_password, validate_username};

use crate::{api, pages::legal::DeleteData, session::Session};

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Signup,
    Login,
}

#[component]
pub fn Account() -> impl IntoView {
    let session = Session::get();
    let navigate = use_navigate();
    let mode = RwSignal::new(Mode::Signup);
    let username = RwSignal::new(String::new());
    let password = RwSignal::new(String::new());
    let error = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);

    let submit = move |ev: SubmitEvent| {
        ev.prevent_default();
        if busy.get_untracked() {
            return;
        }
        let creds = Credentials {
            username: username.get_untracked().trim().to_owned(),
            password: password.get_untracked(),
        };
        let current = mode.get_untracked();
        if current == Mode::Signup
            && let Err(e) =
                validate_username(&creds.username).and_then(|_| validate_password(&creds.password))
        {
            error.set(Some(e));
            return;
        }
        busy.set(true);
        error.set(None);
        let navigate = navigate.clone();
        spawn_local(async move {
            let result = match current {
                Mode::Signup => api::signup(&creds).await,
                Mode::Login => api::login(&creds).await,
            };
            let _ = busy.try_set(false);
            match result {
                Ok(me) => {
                    session.me.set(Some(me));
                    password.set(String::new());
                    navigate("/ledger", Default::default());
                }
                Err(e) => {
                    let _ = error.try_set(Some(e));
                }
            }
        });
    };

    let logout = move |_| {
        spawn_local(async move {
            if let Err(e) = api::logout().await {
                error.set(Some(e));
                return;
            }
            session.me.set(None);
            session.refresh();
        });
    };

    let signed_in = move || {
        session.me.get().filter(|me| me.registered).map(|me| {
            view! {
                <section class="panel">
                    <p class="kicker">"Signed in"</p>
                    <h1>{me.name}</h1>
                    <p>{me.rounds_played} " races on your ledger."</p>
                    <div class="actions">
                        <a class="button primary" href="/ledger">"Open your ledger"</a>
                        <button class="button" on:click=logout>"Log out"</button>
                    </div>
                    {move || error.get().map(|e| view! { <p class="error">{e}</p> })}
                    <h2>"Delete account"</h2>
                    <DeleteData />
                </section>
            }
        })
    };

    let guest_rounds = move || {
        session
            .me
            .get()
            .filter(|me| !me.registered && me.rounds_played > 0)
            .map(|me| view! { <p class="note">"You have " {me.rounds_played} " races as a guest. Signing up keeps them."</p> })
    };

    view! {
        {signed_in}
        <Show when=move || !session.registered()>
            <section class="panel">
                <div class="tabs" role="tablist">
                    <button role="tab" class:active=move || mode.get() == Mode::Signup
                        on:click=move |_| { mode.set(Mode::Signup); error.set(None); }>"Sign up"</button>
                    <button role="tab" class:active=move || mode.get() == Mode::Login
                        on:click=move |_| { mode.set(Mode::Login); error.set(None); }>"Log in"</button>
                </div>
                {guest_rounds}
                <form on:submit=submit.clone()>
                    <label>
                        "Username"
                        <input type="text" autocomplete="username" required minlength="3" maxlength="20"
                            prop:value=move || username.get()
                            on:input=move |ev| username.set(event_target_value(&ev)) />
                    </label>
                    <label>
                        "Password"
                        <input type="password" required minlength="8" maxlength="128"
                            autocomplete=move || if mode.get() == Mode::Signup { "new-password" } else { "current-password" }
                            prop:value=move || password.get()
                            on:input=move |ev| password.set(event_target_value(&ev)) />
                    </label>
                    {move || error.get().map(|e| view! { <p class="error">{e}</p> })}
                    <button class="button primary" type="submit" disabled=move || busy.get()>
                        {move || match (mode.get(), busy.get()) {
                            (_, true) => "One moment",
                            (Mode::Signup, false) => "Sign up",
                            (Mode::Login, false) => "Log in",
                        }}
                    </button>
                </form>
                <p class="fineprint">
                    "No email needed. We store your username, a salted Argon2 hash of your password, and your race results. "
                    "If you forget your password there is no reset, so pick one you will remember."
                </p>
            </section>
        </Show>
    }
}
