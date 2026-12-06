//! The current player (guest or registered), shared through context.

use leptos::{prelude::*, task::spawn_local};
use rigged_shared::api::Me;

use crate::api;

#[derive(Clone, Copy)]
pub struct Session {
    pub me: RwSignal<Option<Me>>,
    /// True once the first `/api/session` call has finished, successfully or not.
    pub loaded: RwSignal<bool>,
}

impl Session {
    pub fn provide() -> Self {
        let session = Self {
            me: RwSignal::new(None),
            loaded: RwSignal::new(false),
        };
        provide_context(session);
        session.refresh();
        session
    }

    pub fn get() -> Self {
        expect_context::<Session>()
    }

    /// Fetch the current user; creates a guest session on first visit.
    pub fn refresh(self) {
        spawn_local(async move {
            match api::session().await {
                Ok(me) => self.me.set(Some(me)),
                Err(err) => leptos::logging::warn!("session: {err}"),
            }
            self.loaded.set(true);
        });
    }

    pub fn registered(self) -> bool {
        self.me
            .with(|me| me.as_ref().is_some_and(|me| me.registered))
    }
}
