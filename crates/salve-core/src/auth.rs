//! Descoberta do provedor, entrada por senha ou navegador, cadastro, restauração e saída.

use crate::{
    actor::Ctx,
    error::{self, Result},
    session::{self, Auth, Record, Server, StoreRef, build_client},
};
use matrix_sdk::{
    Client,
    authentication::oauth::{
        ClientRegistrationData, OAuthError,
        error::OAuthAuthorizationCodeError,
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
use std::{rc::Rc, sync::Arc};
use url::Url;

/// Conta salva neste aparelho. Sem ela, já anuncia `SignedOut`.
pub(crate) fn saved_account(ctx: &Ctx) -> Option<Record> {
    match session::read_record(ctx) {
        Ok(record) => {
            session::remove_orphan_stores(ctx, record.as_ref().map(|record| &record.store));
            if record.is_none() {
                ctx.emit(Event::Session(SessionState::SignedOut { reason: None }));
            }
            record
        }
        // Pode ser passageiro (arquivo preso, perfil do Windows restaurado pela metade): nada é
        // apagado e a próxima abertura tenta de novo.
        Err(failure) => {
            log::error!("conta salva ilegível: {failure}");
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
        // Provedores só OAuth não respondem `/login`.
        Err(error) => {
            log::debug!("sem tipos de login clássicos: {error}");
            false
        }
    };
    let oauth = client.oauth().server_metadata().await.ok();
    let registration = match &oauth {
        Some(metadata) if metadata.prompt_values_supported.contains(&Prompt::Create) => Registration::Browser,
        Some(_) => Registration::Unavailable,
        None => probe_registration(&client).await?,
    };
    if !password && oauth.is_none() {
        return Err(Failure::new(FailureKind::ProviderUnsupported, "o provedor não oferece senha nem OAuth"));
    }
    Ok(Provider {
        // O nome que a pessoa digitou, e não o endereço técnico para onde ele aponta.
        server: server.trim().trim_end_matches('/').into(),
        password,
        browser: oauth.is_some(),
        registration,
    })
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

/// Fluxo de cadastro que o Salve conclui sozinho: só `dummy` e token de convite.
fn simple_flow(info: &UiaaInfo) -> Option<&[AuthType]> {
    info.flows
        .iter()
        .map(|flow| flow.stages.as_slice())
        .filter(|stages| {
            stages.iter().all(|stage| matches!(stage, AuthType::Dummy | AuthType::RegistrationToken))
        })
        .min_by_key(|stages| stages.len())
}

/// Conta recém-autenticada, à espera de ativação.
pub(crate) struct Login {
    pub(crate) client: Client,
    pub(crate) record: Record,
}

/// Entra em um banco novo, anotado em `pending_store` para ser apagado se não virar sessão.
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
    // A sessão OAuth vem primeiro: `matrix_auth` também enxerga os tokens dela, mas não
    // sabe renová-los.
    let auth = if let Some(session) = client.oauth().full_session() {
        Auth::Browser(Box::new(session))
    } else {
        let session = client
            .matrix_auth()
            .session()
            .ok_or_else(|| error::unexpected("o provedor não devolveu a sessão"))?;
        Auth::Password(Box::new(session))
    };
    let record = Record {
        store,
        homeserver: client.homeserver().to_string(),
        sliding_stable: matches!(client.sliding_sync_version(), Version::Stable),
        auth,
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
    // Cada volta cumpre uma etapa; os fluxos aceitos têm no máximo duas.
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
                    Failure::new(FailureKind::RegistrationTokenInvalid, "falta o token de convite")
                })?;
                let mut stage = uiaa::RegistrationToken::new(token.trim().to_owned());
                stage.session.clone_from(&info.session);
                AuthData::RegistrationToken(stage)
            }
            _ => {
                return Err(Failure::new(
                    FailureKind::RegistrationClosed,
                    "o provedor exige etapas que só a página dele oferece",
                ));
            }
        });
    }
    Err(Failure::new(FailureKind::Unexpected, "o cadastro não terminou"))
}

pub(crate) async fn with_browser(ctx: &Ctx, server: &str, create: bool) -> Result<Login> {
    with_new_store(ctx, server, async |client| authorize(ctx, client, create).await).await
}

#[cfg(not(target_family = "wasm"))]
async fn authorize(ctx: &Ctx, client: &Client, create: bool) -> Result<()> {
    use matrix_sdk::utils::local_server::LocalServerBuilder;
    let (redirect, answer) = LocalServerBuilder::new().spawn().await.map_err(error::unexpected)?;
    let redirect = session::page_redirect(&ctx.config.redirect).cloned().unwrap_or(redirect);
    start_authorization(ctx, client, redirect, ApplicationType::Native, create).await?;
    let query =
        answer.await.ok_or_else(|| Failure::new(FailureKind::Cancelled, "autorização interrompida"))?;
    finish_authorization(client, UrlOrQuery::Query(query.0)).await
}

#[cfg(target_family = "wasm")]
async fn authorize(ctx: &Ctx, client: &Client, create: bool) -> Result<()> {
    use crate::runtime::{OAUTH_CHANNEL, browser};
    let redirect = session::page_redirect(&ctx.config.redirect)
        .cloned()
        .ok_or_else(|| error::unexpected("a Web precisa de OAuthRedirect::Page"))?;
    let answer = browser::oauth_callback(OAUTH_CHANNEL);
    start_authorization(ctx, client, redirect, ApplicationType::Web, create).await?;
    let callback = browser::resolve(answer)
        .await
        .and_then(|value| value.as_string())
        .ok_or_else(|| Failure::new(FailureKind::Cancelled, "autorização interrompida"))?;
    let callback = Url::parse(&callback).map_err(error::unexpected)?;
    finish_authorization(client, UrlOrQuery::Url(callback)).await
}

/// Registra o cliente no provedor e publica o endereço que a interface deve abrir.
async fn start_authorization(
    ctx: &Ctx,
    client: &Client,
    redirect: Url,
    application: ApplicationType,
    create: bool,
) -> Result<()> {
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
    let url: Arc<str> = login
        .build()
        .await
        .map_err(|error| Failure::new(FailureKind::ProviderUnsupported, error.to_string()))?
        .url
        .as_str()
        .into();
    ctx.emit(Event::Session(SessionState::WaitingBrowser { url }));
    Ok(())
}

async fn finish_authorization(client: &Client, callback: UrlOrQuery) -> Result<()> {
    client.oauth().finish_login(callback).await.map_err(|error| {
        // Só a recusa na página do provedor é silenciosa; o resto precisa aparecer.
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
