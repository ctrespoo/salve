//! Descoberta do SFU do provedor e troca do token OpenID pelo token do SFU (`/sfu/get`).

use crate::error::{self, Result};
use matrix_sdk::{Client, RoomState, reqwest, ruma::RoomId, timeout::timeout};
use salve_api::{Failure, FailureKind};
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::Duration;
use url::Url;

const TIMEOUT: Duration = Duration::from_secs(15);
const MAX_RESPONSE: usize = 64 * 1024;

pub(super) struct Token {
    pub(super) url: String,
    pub(super) jwt: String,
}

fn unavailable(detail: impl std::fmt::Display) -> Failure {
    Failure::new(FailureKind::CallsUnavailable, detail.to_string())
}

/// O endereço aponta para a própria máquina.
pub(super) fn is_local(address: &str) -> bool {
    let Ok(url) = Url::parse(address) else { return false };
    url.host_str().is_some_and(|host| {
        matches!(host, "localhost" | "127.0.0.1" | "[::1]") || host.ends_with(".localhost")
    })
}

/// O SFU que um endereço nomeia: `ws`, `wss`, `http` e `https` chegam ao mesmo lugar.
pub(super) fn sfu_key(address: &str) -> String {
    let Ok(url) = Url::parse(address) else { return address.to_owned() };
    let host = url.host_str().unwrap_or_default();
    let port = url.port_or_known_default().unwrap_or_default();
    format!("{host}:{port}{}", url.path().trim_end_matches('/'))
}

/// Sem TLS só na própria máquina: os tokens não podem viajar em texto aberto.
pub(super) fn is_safe_url(address: &str, secure: &str, insecure: &str) -> bool {
    let Ok(url) = Url::parse(address) else { return false };
    url.scheme() == secure || (url.scheme() == insecure && is_local(address))
}

/// O serviço é escolhido por terceiros. No Windows não se segue redirecionamento, que reenviaria o
/// token a outro endereço; na Web quem cuida disso é o navegador.
fn http_client() -> Result<reqwest::Client> {
    let builder = reqwest::Client::builder();
    #[cfg(not(target_family = "wasm"))]
    let builder = builder.redirect(reqwest::redirect::Policy::none());
    #[cfg(all(debug_assertions, not(target_family = "wasm")))]
    let builder = trust_test_authority(builder)?;
    builder.build().map_err(error::unexpected)
}

/// Só em compilações de desenvolvimento: aceita a autoridade de `SSL_CERT_FILE`, como o LiveKit já
/// faz, para os testes com TLS local. Sem isso o Windows só confia no próprio repositório.
#[cfg(all(debug_assertions, not(target_family = "wasm")))]
fn trust_test_authority(builder: reqwest::ClientBuilder) -> Result<reqwest::ClientBuilder> {
    let Some(path) = std::env::var_os("SSL_CERT_FILE") else { return Ok(builder) };
    let pem = std::fs::read(path).map_err(error::unexpected)?;
    let authorities = reqwest::Certificate::from_pem_bundle(&pem).map_err(error::unexpected)?;
    Ok(builder.tls_certs_merge(authorities))
}

/// Corpo da resposta, limitado para um serviço hostil não esgotar a memória.
async fn body(response: reqwest::Response) -> Result<Vec<u8>> {
    let failed = |error: reqwest::Error| Failure::new(FailureKind::ConnectionLost, error.to_string());
    let too_big = || unavailable("resposta grande demais do serviço de chamadas");
    if response.content_length().is_some_and(|length| length > MAX_RESPONSE as u64) {
        return Err(too_big());
    }
    #[cfg(not(target_family = "wasm"))]
    {
        let mut response = response;
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(failed)? {
            if bytes.len() + chunk.len() > MAX_RESPONSE {
                return Err(too_big());
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }
    #[cfg(target_family = "wasm")]
    {
        let bytes = response.bytes().await.map_err(failed)?;
        if bytes.len() > MAX_RESPONSE {
            return Err(too_big());
        }
        Ok(bytes.to_vec())
    }
}

async fn fetch_json(request: reqwest::RequestBuilder) -> Result<Value> {
    let exchange = async {
        let lost = |error: reqwest::Error| Failure::new(FailureKind::ConnectionLost, error.to_string());
        let response = request.send().await.and_then(reqwest::Response::error_for_status).map_err(lost)?;
        body(response).await
    };
    let bytes = timeout(exchange, TIMEOUT)
        .await
        .map_err(|_| Failure::new(FailureKind::ConnectionLost, "o serviço de chamadas não respondeu"))??;
    serde_json::from_slice(&bytes).map_err(error::unexpected)
}

/// Endereço do serviço de tokens anunciado pelo provedor da conta.
pub(super) async fn discover(client: &Client) -> Result<String> {
    // Uma falha aqui ainda deixa o `.well-known`, que é onde muitos provedores anunciam.
    let announced = client
        .discover_rtc_transports()
        .await
        .inspect_err(|error| log::warn!("serviços de chamada do provedor: {error}"))
        .ok()
        .flatten()
        .unwrap_or_default();
    let service = announced.iter().find_map(|transport| {
        let data = transport.data();
        data.get("livekit_service_url").and_then(Value::as_str).map(str::to_owned)
    });
    let service = match service {
        Some(service) => Some(service),
        // O ponto novo pode listar só o SFU; o serviço compatível continua no `.well-known`.
        None => well_known(client).await,
    };
    let service = service.ok_or_else(|| unavailable("o provedor não informa um serviço de chamadas"))?;
    if !is_safe_url(&service, "https", "http") {
        return Err(unavailable(format!("endereço de chamadas inseguro: {service}")));
    }
    Ok(service)
}

async fn well_known(client: &Client) -> Option<String> {
    let http = http_client().ok()?;
    let server = client.user_id().map(|user| format!("https://{}", user.server_name()));
    let homeserver = client.homeserver().as_str().trim_end_matches('/').to_owned();
    for base in server.into_iter().chain([homeserver]) {
        let Ok(body) = fetch_json(http.get(format!("{base}/.well-known/matrix/client"))).await else {
            continue;
        };
        let foci = body.get("org.matrix.msc4143.rtc_foci").and_then(Value::as_array);
        let found = foci
            .into_iter()
            .flatten()
            .find_map(|focus| focus.get("livekit_service_url").and_then(Value::as_str).map(str::to_owned));
        if found.is_some() {
            return found;
        }
    }
    None
}

#[derive(Deserialize)]
struct SfuResponse {
    url: String,
    jwt: String,
}

/// Token para entrar no SFU atendido por `service`.
pub(super) async fn token(client: &Client, service: &str, room: &RoomId) -> Result<Token> {
    if !is_safe_url(service, "https", "http") {
        return Err(unavailable(format!("endereço de chamadas inseguro: {service}")));
    }
    // A pessoa pode ter saído da sala enquanto a chamada seguia.
    if client.get_room(room).is_none_or(|room| room.state() != RoomState::Joined) {
        return Err(error::not_found(room));
    }
    let openid = client.account().request_openid_token().await.map_err(error::sdk)?;
    let device = client.device_id().ok_or_else(|| unavailable("conta sem aparelho"))?;
    let body = json!({
        "room": room,
        "device_id": device,
        "openid_token": {
            "access_token": openid.access_token,
            "token_type": openid.token_type.to_string(),
            "matrix_server_name": openid.matrix_server_name,
            "expires_in": openid.expires_in.as_secs(),
        },
    });
    let request = http_client()?
        .post(format!("{}/sfu/get", service.trim_end_matches('/')))
        .header("content-type", "application/json")
        .body(body.to_string());
    let response: SfuResponse =
        serde_json::from_value(fetch_json(request).await?).map_err(error::unexpected)?;
    // Alguns serviços informam o SFU como `https://`; o LiveKit aceita as duas formas.
    if !is_safe_url(&response.url, "wss", "ws") && !is_safe_url(&response.url, "https", "http") {
        return Err(unavailable("o serviço de chamadas devolveu um SFU inseguro"));
    }
    Ok(Token { url: response.url, jwt: response.jwt })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleartext_only_on_this_machine() {
        assert!(is_safe_url("https://sfu.example/jwt", "https", "http"));
        assert!(is_safe_url("http://localhost:18070", "https", "http"));
        assert!(is_safe_url("ws://salve.localhost:17980", "wss", "ws"));
        assert!(!is_safe_url("http://localhost.example.org", "https", "http"));
        assert!(!is_safe_url("ws://sfu.example", "wss", "ws"));
    }

    #[test]
    fn same_sfu_under_other_schemes() {
        assert_eq!(sfu_key("wss://sfu.example/"), sfu_key("https://SFU.example:443"));
        assert_ne!(sfu_key("ws://localhost:17980"), sfu_key("ws://localhost:17981"));
    }
}
