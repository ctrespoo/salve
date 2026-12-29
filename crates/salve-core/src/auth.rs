//! Provider discovery, password and browser sign-in, registration, restoration and sign-out.

use crate::{
    actor::Ctx,
    error::{self, Result},
    session::{self, Auth, Record, Server, StoreRef, build_client},
};
use matrix_sdk::{
    Client, HttpError,
    authentication::oauth::{
        ClientRegistrationData, OAuthAuthorizationData, OAuthError,
        error::{OAuthAuthorizationCodeError, OAuthDiscoveryError},
        registration::{ApplicationType, ClientMetadata, Localized, OAuthGrantType},
    },
    ruma::{
        api::{
            client::{
                account::register,
                discovery::get_authorization_server_metadata::v1::Prompt,
                session::get_login_types::v3::LoginType,
                uiaa::{self, AuthData, AuthType, UiaaInfo},
            },
            error::ErrorKind,
        },
        serde::Raw,
    },
    sliding_sync::Version,
    utils::UrlOrQuery,
};
use salve_api::{Event, Failure, FailureKind, Outcome, Provider, Registration, Secret, SessionState};
use std::rc::Rc;
use url::Url;

/// Read the account saved on this device. Emit `SignedOut` immediately if none exists.
pub(crate) fn saved_account(ctx: &Ctx) -> Option<Record> {
    match session::read_record(ctx) {
        Ok(record) => {
            session::remove_orphan_stores(ctx, record.as_ref().map(|record| &record.store));
            if record.is_none() {
                ctx.emit(Event::Session(SessionState::SignedOut { reason: None }));
            }
            record
        }
        // File locks and incomplete Windows profile restoration can be temporary. Preserve the data and
        // retry on next launch.
        Err(failure) => {
            log::error!(error:? = failure; "Could not read saved account");
            ctx.unreadable_record.set(true);
            ctx.emit(Event::Session(SessionState::SignedOut { reason: Some(failure) }));
            None
        }
    }
}

pub(crate) async fn restore(ctx: &Rc<Ctx>, record: Record) {
    ctx.emit(Event::Session(SessionState::Restoring));
    let restored = async {
        let client = session::restore_client(ctx, &record).await?;
        session::activate(ctx, client, record, false).await
    };
    if let Err(failure) = restored.await {
        ctx.emit(Event::Session(SessionState::SignedOut { reason: Some(failure) }));
    }
}

pub(crate) async fn sign_out(ctx: &Rc<Ctx>) -> Result<Outcome> {
    ctx.session()?;
    session::end(ctx, None, true).await;
    Ok(Outcome::Done)
}

pub(crate) async fn discover(ctx: &Ctx, server: &str) -> Result<Provider> {
    let client = build_client(ctx, Server::Typed(server), None).await?;
    let password = match client.matrix_auth().get_login_types().await {
        Ok(types) => types.flows.iter().any(|flow| matches!(flow, LoginType::Password(_))),
        Err(error) if transient(&error) => return Err(error::http(error)),
        // OAuth-only providers may lack `/login`.
        Err(error) => {
            log::debug!("No legacy login methods: {error}");
            false
        }
    };
    let oauth = match client.oauth().server_metadata().await {
        Ok(metadata) => Some(metadata),
        Err(OAuthDiscoveryError::Http(error)) if transient(&error) => return Err(error::http(error)),
        Err(error) => {
            log::debug!("No OAuth metadata: {error}");
            None
        }
    };
    let registration = match &oauth {
        Some(metadata) if metadata.prompt_values_supported.contains(&Prompt::Create) => Registration::Browser,
        Some(_) => Registration::Unavailable,
        None => probe_registration(&client).await?,
    };
    if !password && oauth.is_none() {
        return Err(Failure::new(
            FailureKind::ProviderUnsupported,
            "The provider supports neither password nor OAuth login",
        ));
    }
    Ok(Provider {
        // Keep the name entered by the user even if discovery points to another address.
        server: server.trim().trim_end_matches('/').into(),
        password,
        browser: oauth.is_some(),
        registration,
    })
}

/// Whether a discovery request may succeed on retry. Any other failure is the provider's answer.
fn transient(error: &HttpError) -> bool {
    match error.as_client_api_error() {
        Some(response) => matches!(response.status_code.as_u16(), 429 | 500 | 502..),
        None => matches!(error, HttpError::Reqwest(_)),
    }
}

async fn probe_registration(client: &Client) -> Result<Registration> {
    let Err(error) = client.matrix_auth().register(register::v3::Request::new()).await else {
        return Ok(Registration::Unavailable);
    };
    let Some(info) = error.as_uiaa_response() else {
        return match error.client_api_error_kind() {
            Some(ErrorKind::Forbidden) => Ok(Registration::Unavailable),
            _ => Err(error::sdk(error)),
        };
    };
    Ok(match simple_flow(info) {
        Some(flow) => Registration::Form { needs_token: flow.contains(&AuthType::RegistrationToken) },
        None => Registration::ExternalPage { url: client.homeserver().as_str().into() },
    })
}

/// Salve can complete registration flows requiring only `dummy` authentication and an invitation token.
fn simple_flow(info: &UiaaInfo) -> Option<&[AuthType]> {
    info.flows
        .iter()
        .map(|flow| flow.stages.as_slice())
        .filter(|stages| {
            stages.iter().all(|stage| matches!(stage, AuthType::Dummy | AuthType::RegistrationToken))
        })
        .min_by_key(|stages| stages.len())
}

/// Newly authenticated account awaiting activation.
pub(crate) struct Login {
    pub(crate) client: Client,
    pub(crate) record: Record,
}

/// Use a fresh database. Track it in `pending_store` until the session is activated or abandoned.
async fn with_new_store(
    ctx: &Ctx,
    server: &str,
    login: impl AsyncFnOnce(&Client) -> Result<()>,
) -> Result<Login> {
    session::preserve_unreadable(ctx);
    let store = StoreRef::random()?;
    ctx.pending_store.replace(Some(store.clone()));
    let client = build_client(ctx, Server::Typed(server), Some(&store)).await?;
    login(&client).await?;
    // Check for OAuth first. `matrix_auth` can see the same tokens but cannot refresh them.
    let auth = if let Some(session) = client.oauth().full_session() {
        Auth::Browser(Box::new(session))
    } else {
        let session = client
            .matrix_auth()
            .session()
            .ok_or_else(|| error::unexpected("The provider returned no session"))?;
        Auth::Password(Box::new(session))
    };
    let record = Record {
        store,
        homeserver: client.homeserver().to_string(),
        sliding_stable: matches!(client.sliding_sync_version(), Version::Stable),
        auth,
        display_name: None,
        availability: Default::default(),
        sharing: Default::default(),
    };
    Ok(Login { client, record })
}

async fn password_login(ctx: &Ctx, client: &Client, user: &str, password: &Secret) -> Result<()> {
    client
        .matrix_auth()
        .login_username(user.trim(), password.expose())
        .initial_device_display_name(&ctx.config.device_name)
        .await
        .map_err(|error| {
            let mut failure = error::sdk(error);
            if failure.kind == FailureKind::PermissionDenied {
                failure.kind = FailureKind::WrongCredentials;
            }
            failure
        })?;
    Ok(())
}

pub(crate) async fn with_password(ctx: &Ctx, server: &str, user: &str, password: Secret) -> Result<Login> {
    with_new_store(ctx, server, async |client| password_login(ctx, client, user, &password).await).await
}

pub(crate) async fn register(
    ctx: &Ctx,
    server: &str,
    user: &str,
    password: Secret,
    token: Option<&str>,
) -> Result<Login> {
    let probe = build_client(ctx, Server::Typed(server), None).await?;
    create_account(&probe, user.trim(), &password, token).await?;
    with_password(ctx, server, user, password).await
}

async fn create_account(client: &Client, user: &str, password: &Secret, token: Option<&str>) -> Result<()> {
    let mut request = register::v3::Request::new();
    request.username = Some(user.to_owned());
    request.password = Some(password.expose().to_owned());
    request.inhibit_login = true;
    // Each iteration completes one stage. Supported flows have at most two.
    for _ in 0..4 {
        let Err(error) = client.matrix_auth().register(request.clone()).await else {
            return Ok(());
        };
        let Some(info) = error.as_uiaa_response() else {
            let mut failure = error::sdk(error);
            if failure.kind == FailureKind::PermissionDenied {
                failure.kind = FailureKind::RegistrationClosed;
            }
            return Err(failure);
        };
        if info.auth_error.is_some() {
            return Err(Failure::new(FailureKind::RegistrationTokenInvalid, error.to_string()));
        }
        let next =
            simple_flow(info).and_then(|flow| flow.iter().find(|stage| !info.completed.contains(stage)));
        request.auth = Some(match next {
            Some(AuthType::Dummy) => {
                let mut dummy = uiaa::Dummy::new();
                dummy.session.clone_from(&info.session);
                AuthData::Dummy(dummy)
            }
            Some(AuthType::RegistrationToken) => {
                let token = token.ok_or_else(|| {
                    Failure::new(FailureKind::RegistrationTokenInvalid, "Missing registration token")
                })?;
                let mut stage = uiaa::RegistrationToken::new(token.trim().to_owned());
                stage.session.clone_from(&info.session);
                AuthData::RegistrationToken(stage)
            }
            _ => {
                return Err(Failure::new(
                    FailureKind::RegistrationClosed,
                    "The remaining registration steps require the provider's website",
                ));
            }
        });
    }
    Err(Failure::new(FailureKind::Unexpected, "Registration incomplete"))
}

pub(crate) async fn with_browser(ctx: &Ctx, server: &str, create: bool) -> Result<Login> {
    with_new_store(ctx, server, async |client| authorize(ctx, client, create).await).await
}

#[cfg(not(target_family = "wasm"))]
async fn authorize(ctx: &Ctx, client: &Client, create: bool) -> Result<()> {
    use matrix_sdk::utils::local_server::LocalServerBuilder;
    let (redirect, answer) = LocalServerBuilder::new().spawn().await.map_err(error::unexpected)?;
    let redirect = session::page_redirect(&ctx.config.redirect).cloned().unwrap_or(redirect);
    let request = authorization(ctx, client, redirect, ApplicationType::Native, create).await?;
    ctx.emit(Event::Session(SessionState::WaitingBrowser { url: request.url.as_str().into() }));
    let query = answer.await.ok_or_else(|| Failure::new(FailureKind::Cancelled, "Authorization canceled"))?;
    finish_authorization(client, UrlOrQuery::Query(query.0)).await
}

#[cfg(target_family = "wasm")]
async fn authorize(ctx: &Ctx, client: &Client, create: bool) -> Result<()> {
    use crate::runtime::browser;
    let redirect = session::page_redirect(&ctx.config.redirect)
        .ok_or_else(|| error::unexpected("Web login requires OAuthRedirect::Page"))?;
    let request = authorization(ctx, client, redirect.clone(), ApplicationType::Web, create).await?;
    // Listen before the UI can open the authorization page, even on a fast redirect.
    let callback = {
        let (_channel, response) = browser::OAuthCallback::listen(redirect, request.state.secret())?;
        ctx.emit(Event::Session(SessionState::WaitingBrowser { url: request.url.as_str().into() }));
        response.await.map_err(|_| Failure::new(FailureKind::Cancelled, "Authorization canceled"))?
    };
    finish_authorization(client, UrlOrQuery::Url(callback)).await
}

/// Register the client and prepare a new authorization request for each attempt.
async fn authorization(
    ctx: &Ctx,
    client: &Client,
    redirect: Url,
    application: ApplicationType,
    create: bool,
) -> Result<OAuthAuthorizationData> {
    let mut metadata = ClientMetadata::new(
        application,
        vec![OAuthGrantType::AuthorizationCode { redirect_uris: vec![redirect.clone()] }],
        Localized::new(ctx.config.client_uri.clone(), []),
    );
    metadata.client_name = Some(Localized::new(ctx.config.app_name.to_string(), []));
    let data = ClientRegistrationData::new(Raw::new(&metadata).map_err(error::unexpected)?);
    let mut login = client.oauth().login(redirect, None, Some(data), None);
    if create {
        login = login.prompt(vec![Prompt::Create]);
    }
    login.build().await.map_err(|error| Failure::new(FailureKind::ProviderUnsupported, error.to_string()))
}

async fn finish_authorization(client: &Client, callback: UrlOrQuery) -> Result<()> {
    client.oauth().finish_login(callback).await.map_err(|error| {
        // Only a denial on the provider's page is silent. Display other failures.
        match &error {
            matrix_sdk::Error::OAuth(oauth)
                if matches!(
                    **oauth,
                    OAuthError::AuthorizationCode(OAuthAuthorizationCodeError::Cancelled)
                ) =>
            {
                Failure::new(FailureKind::Cancelled, error.to_string())
            }
            _ => error::sdk(error),
        }
    })
}
