use crate::Config;
use anyhow::{Context, Result};
use axum::{
    Router,
    body::Body,
    extract::{Request, State},
    http::{HeaderName, HeaderValue, Method, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Redirect, Response},
    routing::get,
};
use std::{convert::Infallible, path::PathBuf, sync::Arc};
use tower::ServiceExt;
use tower_http::services::{ServeDir, ServeFile};

/// Último segmento com uma destas extensões é um arquivo: se faltar, é 404.
/// Qualquer outro caminho é uma rota do aplicativo, mesmo com ponto (`/sala/!a:matrix.org`).
const FILE_EXTENSIONS: &[&str] = &[
    "css",
    "exe",
    "gif",
    "html",
    "ico",
    "jpg",
    "js",
    "json",
    "map",
    "minisig",
    "mjs",
    "mp3",
    "mp4",
    "nupkg",
    "ogg",
    "png",
    "svg",
    "ttf",
    "txt",
    "wasm",
    "wav",
    "webmanifest",
    "webp",
    "woff",
    "woff2",
    "xml",
    "zip",
];

const INSTALLER_SUFFIX: &str = "-win-Setup.exe";

#[derive(Debug)]
struct Site {
    web_dir: PathBuf,
    releases_dir: PathBuf,
    csp: HeaderValue,
}

/// Monta o servidor.
///
/// # Errors
/// `connect_extra` com caracteres que não cabem em um cabeçalho ou com `;`.
pub fn router(config: &Config) -> Result<Router> {
    let site = Arc::new(Site {
        web_dir: config.web_dir.clone(),
        releases_dir: config.releases_dir.clone(),
        csp: content_security_policy(&config.connect_extra)?,
    });
    let spa_site = Arc::clone(&site);
    let web = ServeDir::new(&config.web_dir).precompressed_br().precompressed_gzip().fallback(
        tower::service_fn(move |request: Request| {
            let site = Arc::clone(&spa_site);
            async move { Ok::<_, Infallible>(spa(&site, request).await) }
        }),
    );
    Ok(Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/download/windows", get(download_windows))
        .with_state(Arc::clone(&site))
        .nest_service("/releases", ServeDir::new(&config.releases_dir))
        .fallback_service(web)
        .layer(middleware::from_fn_with_state(site, headers)))
}

fn content_security_policy(connect_extra: &str) -> Result<HeaderValue> {
    anyhow::ensure!(!connect_extra.contains(';'), "SALVE_CSP_CONNECT_EXTRA não pode conter ';'");
    let policy = format!(
        "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; \
         connect-src 'self' https: wss: blob: data: {connect_extra}; img-src 'self' https: data: blob:; \
         media-src 'self' https: blob: data: mediastream:; font-src 'self' data:; worker-src 'self' blob:; \
         object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'"
    );
    HeaderValue::from_str(&policy).context("SALVE_CSP_CONNECT_EXTRA inválida")
}

/// O nome do instalador vem do empacotamento; aqui vale o que estiver publicado.
async fn download_windows(State(site): State<Arc<Site>>) -> Response {
    match installer_name(&site.releases_dir).await {
        Some(name) => Redirect::temporary(&format!("/releases/{name}")).into_response(),
        None => (StatusCode::NOT_FOUND, "O instalador para Windows ainda não foi publicado.").into_response(),
    }
}

async fn installer_name(releases_dir: &std::path::Path) -> Option<String> {
    let mut entries = tokio::fs::read_dir(releases_dir).await.ok()?;
    let mut found: Option<String> = None;
    while let Ok(Some(entry)) = entries.next_entry().await {
        let Ok(name) = entry.file_name().into_string() else { continue };
        let safe = name.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte));
        if safe && name.ends_with(INSTALLER_SUFFIX) && found.as_ref().is_none_or(|other| name < *other) {
            found = Some(name);
        }
    }
    found
}

fn extension(path: &str) -> Option<&str> {
    path.rsplit('/').next()?.rsplit_once('.').map(|(_, extension)| extension)
}

fn is_file_path(path: &str) -> bool {
    path.starts_with("/assets/")
        || extension(path)
            .is_some_and(|found| FILE_EXTENSIONS.iter().any(|known| found.eq_ignore_ascii_case(known)))
}

/// Rota do aplicativo recebe o `index.html`.
async fn spa(site: &Site, request: Request) -> Response {
    let navigation =
        matches!(*request.method(), Method::GET | Method::HEAD) && !is_file_path(request.uri().path());
    if !navigation {
        return StatusCode::NOT_FOUND.into_response();
    }
    let index = ServeFile::new(site.web_dir.join("index.html")).precompressed_br().precompressed_gzip();
    match index.oneshot(request).await {
        Ok(response) => response.map(Body::new),
        Err(never) => match never {},
    }
}

/// `/assets/<versão>/…` nunca muda de conteúdo. A versão começa com um dígito.
fn is_immutable(path: &str) -> bool {
    path.ends_with(".nupkg")
        || path
            .strip_prefix("/assets/")
            .is_some_and(|rest| rest.starts_with(|first: char| first.is_ascii_digit()) && rest.contains('/'))
}

/// Páginas: a raiz, os arquivos `.html` e as rotas do aplicativo.
fn is_page(path: &str) -> bool {
    !path.starts_with("/releases/")
        && (!is_file_path(path) || extension(path).is_some_and(|found| found.eq_ignore_ascii_case("html")))
}

async fn headers(State(site): State<Arc<Site>>, mut request: Request, next: Next) -> Response {
    let path = request.uri().path().to_owned();
    let page = is_page(&path) && path != "/healthz" && path != "/download/windows";
    // Depois de voltar a uma imagem anterior, um 304 manteria no navegador o HTML que
    // aponta para uma versão que já não existe.
    if page {
        for conditional in [header::IF_MODIFIED_SINCE, header::IF_NONE_MATCH] {
            request.headers_mut().remove(conditional);
        }
    }
    let mut response = next.run(request).await;
    let found = response.status().is_success() || response.status() == StatusCode::NOT_MODIFIED;
    let cache = if page {
        "no-store"
    } else if found && is_immutable(&path) {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    let headers = response.headers_mut();
    if page {
        headers.remove(header::LAST_MODIFIED);
        headers.remove(header::ETAG);
    }
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    headers.insert(header::VARY, HeaderValue::from_static("accept-encoding"));
    headers.insert(header::CONTENT_SECURITY_POLICY, site.csp.clone());
    // Sem Cross-Origin-Opener-Policy: o login OAuth abre o provedor em outra janela.
    for (name, value) in [
        ("x-content-type-options", "nosniff"),
        ("x-frame-options", "DENY"),
        ("referrer-policy", "no-referrer"),
        ("strict-transport-security", "max-age=31536000"),
        ("permissions-policy", "camera=(self), microphone=(self), display-capture=(self), geolocation=()"),
    ] {
        headers.insert(HeaderName::from_static(name), HeaderValue::from_static(value));
    }
    response
}

#[cfg(test)]
mod tests;
