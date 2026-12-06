//! Impressum, privacy notice and self-service data deletion.
//! Operator details come from the server's LEGAL_* environment variables.

use leptos::{prelude::*, task::spawn_local};
use rigged_shared::api::LegalInfo;

use crate::{api, session::Session};

const LAST_UPDATED: &str = "6 December 2026";

fn use_legal() -> RwSignal<Option<LegalInfo>> {
    let info = RwSignal::new(None::<LegalInfo>);
    spawn_local(async move {
        let result = api::legal().await.unwrap_or_default();
        let _ = info.try_set(Some(result));
    });
    info
}

fn operator_block(info: &LegalInfo) -> AnyView {
    if !info.configured() {
        return view! {
            <p class="error">"The operator has not filled in these details yet."</p>
        }
        .into_any();
    }
    let lines = info
        .address_lines
        .iter()
        .cloned()
        .map(|line| view! { <span>{line}</span><br /> })
        .collect_view();
    let email = info.email.clone().unwrap_or_default();
    let mailto = format!("mailto:{email}");
    view! {
        <address class="operator">
            <strong>{info.name.clone()}</strong><br />
            {lines}
            "E-Mail: " <a href=mailto>{email}</a>
        </address>
    }
    .into_any()
}

#[component]
pub fn Impressum() -> impl IntoView {
    let info = use_legal();
    view! {
        <section class="panel legal">
            <p class="kicker">"Legal notice"</p>
            <h1>"Impressum"</h1>
            <h2>"Angaben gemäß § 5 DDG"</h2>
            {move || info.get().map(|i| operator_block(&i))}
            <p class="fineprint">
                "Rigged is a free, non-commercial game. There are no ads, no payments and no paid features."
            </p>
        </section>
    }
}

#[component]
pub fn Privacy() -> impl IntoView {
    let info = use_legal();
    let hosting = move || {
        info.get().map(|i| match i.hosting {
            Some(host) => format!(
                "The server is run for us by {host}, which processes the data only on our behalf under a data processing agreement (Art. 28 GDPR)."
            ),
            None => "The server is run for us by a hosting provider that processes the data only on our behalf under a data processing agreement (Art. 28 GDPR).".into(),
        })
    };

    view! {
        <section class="panel legal">
            <p class="kicker">"Privacy notice"</p>
            <h1>"Privacy"</h1>
            <p class="lede">
                "What Rigged stores about you, why, and for how long. The short version: a username if you choose one, "
                "your race results, and one cookie that keeps you signed in. No analytics, no ads, no third-party requests."
            </p>

            <h2>"Who is responsible"</h2>
            <p>"The controller under Art. 4(7) GDPR is:"</p>
            {move || info.get().map(|i| operator_block(&i))}

            <h2>"Visiting the site"</h2>
            <p>
                "To deliver pages, the server has to process your IP address and the request itself. Rigged keeps no access logs, "
                "so this is not stored once the request is answered. Rarely, a technical error log (for example a failed encrypted "
                "connection) contains an IP address; these logs are rotated automatically and used for nothing else. "
                "Fonts and every other file come from this server, so your browser contacts no third party. "
                "Legal basis: Art. 6(1)(f) GDPR, our interest in running the site securely."
            </p>

            <h2>"Playing as a guest"</h2>
            <p>
                "On your first visit we create a guest account: a random ID, a generated name such as guest-1234, and the time of "
                "your last visit. For each race you finish we store the hidden edge you were dealt, your coins, your rank and the "
                "answer you gave. Legal basis: Art. 6(1)(b) GDPR, providing the game you chose to use."
            </p>

            <h2>"Signing up"</h2>
            <p>
                "If you sign up we also store your username and your password as a salted Argon2id hash, so nobody, including us, "
                "can read your password. We do not ask for an email address. Legal basis: Art. 6(1)(b) GDPR."
            </p>

            <h2>"The one cookie"</h2>
            <p>
                "A cookie named rigged_sid holds a random session token for up to 30 days. Your browser cannot read it from "
                "scripts, and it is sent only to this site. It is strictly necessary to provide the game you asked for, so no "
                "consent is needed (§ 25(2) No. 2 TDDDG). Rigged sets no other cookies and uses no local storage."
            </p>

            <h2>"How long we keep it"</h2>
            <ul>
                <li>"Guest accounts are deleted automatically 30 days after your last visit."</li>
                <li>"Registered accounts are kept until you delete them."</li>
                <li>"Sessions end after 30 days or when you log out."</li>
                <li>
                    "When an account is deleted, its race results lose every link to it and remain only as anonymous numbers, "
                    "which feed the statistics on the home page."
                </li>
            </ul>

            <h2>"Who else sees it"</h2>
            <p>"Nobody else. " {hosting}</p>

            <h2>"Your rights"</h2>
            <p>
                "You can ask for access to your data (Art. 15 GDPR), correction (Art. 16), deletion (Art. 17), restriction "
                "(Art. 18), a copy in a portable format (Art. 20), and you can object to processing based on Art. 6(1)(f) "
                "(Art. 21). Write to the email address above. You can also complain to a data protection supervisory "
                "authority, for example the one in the EU country where you live."
            </p>

            <h2>"Delete your data now"</h2>
            <p>"This works for guests and registered players alike."</p>
            <DeleteData />

            <p class="fineprint">"Last updated: " {LAST_UPDATED}</p>
        </section>
    }
}

#[derive(Clone, Copy, PartialEq)]
enum DeleteStage {
    Idle,
    Confirm,
    Working,
    Done,
}

/// Two-step "delete my data" control.
#[component]
pub fn DeleteData() -> impl IntoView {
    let session = Session::get();
    let stage = RwSignal::new(DeleteStage::Idle);
    let error = RwSignal::new(None::<String>);

    let confirm = move |_| {
        stage.set(DeleteStage::Working);
        error.set(None);
        spawn_local(async move {
            match api::delete_account().await {
                Ok(()) => {
                    stage.set(DeleteStage::Done);
                    session.me.set(None);
                    session.refresh();
                }
                Err(e) => {
                    error.set(Some(e));
                    stage.set(DeleteStage::Confirm);
                }
            }
        });
    };

    view! {
        <div class="delete-data">
            {move || match stage.get() {
                DeleteStage::Idle => view! {
                    <button class="button danger" on:click=move |_| stage.set(DeleteStage::Confirm)>
                        "Delete my data"
                    </button>
                }
                .into_any(),
                DeleteStage::Confirm | DeleteStage::Working => view! {
                    <p>"This deletes your account and unlinks every race from it. It cannot be undone."</p>
                    <div class="actions">
                        <button
                            class="button danger"
                            disabled=move || stage.get() == DeleteStage::Working
                            on:click=confirm
                        >
                            "Yes, delete everything"
                        </button>
                        <button class="button" on:click=move |_| stage.set(DeleteStage::Idle)>"Cancel"</button>
                    </div>
                }
                .into_any(),
                DeleteStage::Done => view! {
                    <p class="filed">"Deleted. You now have a fresh, empty guest session."</p>
                }
                .into_any(),
            }}
            {move || error.get().map(|e| view! { <p class="error">{e}</p> })}
        </div>
    }
}
