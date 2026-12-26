use super::*;
use axum::http::HeaderMap;
use std::{fs, path::Path};

/// Diretório próprio de cada teste, apagado no fim.
struct Fixture {
    root: PathBuf,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("salve-site-{}-{name}", std::process::id()));
        for (path, content) in [
            ("web/index.html", "<!doctype html><title>Salve</title>"),
            ("web/callback.html", "<!doctype html><title>Entrando</title>"),
            ("web/assets/2026.1226.105/salve.wasm", "wasm"),
            ("web/assets/2026.1226.105/salve.wasm.br", "comprimido"),
            ("web/assets/icons/eye.svg", "<svg/>"),
            ("releases/releases.win.json", "{}"),
            ("releases/Salve-2026.1226.105-full.nupkg", "pacote"),
        ] {
            Self::write(&root, path, content);
        }
        Self { root }
    }

    fn write(root: &Path, path: &str, content: &str) {
        let path = root.join(path);
        let parent = path.parent().expect("caminho com pasta");
        fs::create_dir_all(parent).expect("criar pasta de teste");
        fs::write(path, content).expect("escrever arquivo de teste");
    }

    fn router(&self) -> Router {
        router(&Config {
            port: 0,
            web_dir: self.root.join("web"),
            releases_dir: self.root.join("releases"),
            connect_extra: String::new(),
        })
        .expect("configuração válida")
    }

    async fn request(
        &self,
        method: Method,
        path: &str,
        extra: &[(&str, &str)],
    ) -> (StatusCode, HeaderMap, String) {
        let mut request = Request::builder().method(method).uri(path);
        for (name, value) in extra {
            request = request.header(*name, *value);
        }
        let response = self
            .router()
            .oneshot(request.body(Body::empty()).expect("pedido válido"))
            .await
            .expect("o roteador não falha");
        let (parts, body) = response.into_parts();
        let body = axum::body::to_bytes(body, 1 << 20).await.expect("corpo legível");
        (parts.status, parts.headers, String::from_utf8_lossy(&body).into_owned())
    }

    async fn get(&self, path: &str) -> (StatusCode, HeaderMap, String) {
        self.request(Method::GET, path, &[]).await
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.root) {
            eprintln!("sobrou {}: {error}", self.root.display());
        }
    }
}

fn value<'a>(headers: &'a HeaderMap, name: &str) -> &'a str {
    headers.get(name).and_then(|value| value.to_str().ok()).unwrap_or_default()
}

#[tokio::test]
async fn health() {
    let site = Fixture::new("health");
    let (status, _, body) = site.get("/healthz").await;
    assert_eq!((status, body.as_str()), (StatusCode::OK, "ok"));
}

#[tokio::test]
async fn app_routes_with_dots_get_the_index() {
    let site = Fixture::new("spa");
    for path in ["/", "/sala/!abc:matrix.org", "/u/@ana:example.org", "/entrar?loginToken=a.b"] {
        let (status, headers, body) = site.get(path).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        assert!(body.contains("<title>Salve</title>"), "{path}");
        assert_eq!(value(&headers, "content-type"), "text/html", "{path}");
    }
}

#[tokio::test]
async fn missing_files_stay_missing() {
    let site = Fixture::new("missing");
    for path in ["/nada.js", "/assets/2026.1/nada", "/releases/nada.nupkg", "/favicon.ico"] {
        assert_eq!(site.get(path).await.0, StatusCode::NOT_FOUND, "{path}");
    }
    assert_eq!(site.request(Method::POST, "/sala", &[]).await.0, StatusCode::METHOD_NOT_ALLOWED);
}

#[tokio::test]
async fn pages_are_never_cached_nor_revalidated() {
    let site = Fixture::new("html");
    let future = [("if-modified-since", "Fri, 01 Jan 2100 00:00:00 GMT"), ("if-none-match", "*")];
    for path in ["/", "/index.html", "/callback.html", "/sala/a.b"] {
        let (status, headers, body) = site.request(Method::GET, path, &future).await;
        assert_eq!(status, StatusCode::OK, "{path}");
        assert!(!body.is_empty(), "{path}");
        assert_eq!(value(&headers, "cache-control"), "no-store", "{path}");
        assert!(headers.get(header::LAST_MODIFIED).is_none(), "{path}");
        assert!(headers.get(header::ETAG).is_none(), "{path}");
    }
}

#[tokio::test]
async fn versioned_assets_are_immutable_and_precompressed() {
    let site = Fixture::new("assets");
    let path = "/assets/2026.1226.105/salve.wasm";
    let (status, headers, body) = site.request(Method::GET, path, &[("accept-encoding", "br")]).await;
    assert_eq!((status, body.as_str()), (StatusCode::OK, "comprimido"));
    assert_eq!(value(&headers, "content-type"), "application/wasm");
    assert_eq!(value(&headers, "content-encoding"), "br");
    assert!(value(&headers, "cache-control").contains("immutable"));

    let (_, headers, _) = site.get("/assets/icons/eye.svg").await;
    assert_eq!(value(&headers, "cache-control"), "no-cache");
}

#[tokio::test]
async fn feed_is_revalidated_and_packages_are_immutable() {
    let site = Fixture::new("feed");
    let (status, headers, _) = site.get("/releases/releases.win.json").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(value(&headers, "cache-control"), "no-cache");

    let package = "/releases/Salve-2026.1226.105-full.nupkg";
    let (_, headers, _) = site.get(package).await;
    assert!(value(&headers, "cache-control").contains("immutable"));
    let (status, _, body) = site.request(Method::GET, package, &[("range", "bytes=0-1")]).await;
    assert_eq!((status, body.as_str()), (StatusCode::PARTIAL_CONTENT, "pa"));
}

#[tokio::test]
async fn download_points_to_the_published_installer() {
    let site = Fixture::new("download");
    assert_eq!(site.get("/download/windows").await.0, StatusCode::NOT_FOUND);
    Fixture::write(&site.root, "releases/Salve-win-Setup.exe", "MZ");
    let (status, headers, _) = site.get("/download/windows").await;
    assert_eq!(status, StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(value(&headers, "location"), "/releases/Salve-win-Setup.exe");
}

#[tokio::test]
async fn security_headers_allow_the_login_popup() {
    let site = Fixture::new("security");
    let (_, headers, _) = site.get("/").await;
    let csp = value(&headers, "content-security-policy");
    assert!(csp.contains("script-src 'self' 'wasm-unsafe-eval';"), "{csp}");
    assert!(csp.contains("frame-ancestors 'none'"), "{csp}");
    assert_eq!(value(&headers, "x-content-type-options"), "nosniff");
    assert!(headers.get("cross-origin-opener-policy").is_none());
    assert!(headers.get("cross-origin-embedder-policy").is_none());
}

#[test]
fn extra_origins_cannot_add_directives() {
    assert!(content_security_policy("http://localhost:8008").is_ok());
    assert!(content_security_policy("x; script-src *").is_err());
}
