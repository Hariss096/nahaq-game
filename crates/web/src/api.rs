//! Typed calls to the Axum REST API. Same-origin, so the session cookie rides along.

use gloo_net::http::{Request, Response};
use rigged_shared::api::{ApiError, Credentials, GlobalStats, Ledger, LegalInfo, Me, RoomCreated};
use serde::de::DeserializeOwned;

pub type ApiResult<T> = Result<T, String>;

fn network(err: gloo_net::Error) -> String {
    format!("Network error: {err}")
}

async fn parse<T: DeserializeOwned>(resp: Response) -> ApiResult<T> {
    if resp.ok() {
        return resp.json::<T>().await.map_err(|e| e.to_string());
    }
    match resp.json::<ApiError>().await {
        Ok(err) => Err(err.error),
        Err(_) => Err(format!("Request failed ({}).", resp.status())),
    }
}

pub async fn session() -> ApiResult<Me> {
    parse(
        Request::post("/api/session")
            .send()
            .await
            .map_err(network)?,
    )
    .await
}

pub async fn signup(creds: &Credentials) -> ApiResult<Me> {
    let req = Request::post("/api/signup").json(creds).map_err(network)?;
    parse(req.send().await.map_err(network)?).await
}

pub async fn login(creds: &Credentials) -> ApiResult<Me> {
    let req = Request::post("/api/login").json(creds).map_err(network)?;
    parse(req.send().await.map_err(network)?).await
}

pub async fn logout() -> ApiResult<()> {
    let resp = Request::post("/api/logout").send().await.map_err(network)?;
    if resp.ok() {
        Ok(())
    } else {
        Err(format!("Logout failed ({}).", resp.status()))
    }
}

pub async fn ledger() -> ApiResult<Ledger> {
    parse(Request::get("/api/ledger").send().await.map_err(network)?).await
}

pub async fn global() -> ApiResult<GlobalStats> {
    parse(Request::get("/api/global").send().await.map_err(network)?).await
}

pub async fn create_room() -> ApiResult<RoomCreated> {
    parse(Request::post("/api/rooms").send().await.map_err(network)?).await
}

pub async fn legal() -> ApiResult<LegalInfo> {
    parse(Request::get("/api/legal").send().await.map_err(network)?).await
}

pub async fn delete_account() -> ApiResult<()> {
    let resp = Request::delete("/api/account")
        .send()
        .await
        .map_err(network)?;
    if resp.ok() {
        Ok(())
    } else {
        Err(format!("Deletion failed ({}).", resp.status()))
    }
}
