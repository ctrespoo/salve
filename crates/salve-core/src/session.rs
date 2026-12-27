//! Sessão conectada: cliente, sincronização, tarefas de fundo e o registro salvo no cofre.

use crate::{
    OAuthRedirect,
    actor::Ctx,
    error::{self, Result},
    media::MediaRegistry,
    notify, people,
    presence::{self, Presences},
    queue, rooms, search, security,
    timeline::Timelines,
};
use futures_channel::mpsc::{self, UnboundedSender};
use futures_util::{StreamExt, future::AbortHandle, pin_mut, select};
use matrix_sdk::{
    Client, SessionChange,
    authentication::{matrix::MatrixSession, oauth::OAuthSession},
    config::RequestConfig,
    encryption::{BackupDownloadStrategy, EncryptionSettings},
    ruma::{MilliSecondsSinceUnixEpoch, OwnedRoomId, OwnedUserId},
    sleep::sleep,
    sliding_sync::VersionBuilder,
    store::RoomLoadSettings,
    timeout::timeout,
};
use matrix_sdk_ui::{room_list_service, sync_service, sync_service::SyncService};
use salve_api::{
    Account, Connection, DeviceId, Event, Failure, FailureKind, MediaId, Membership, RoomId, SessionState,
    UserId,
};
use serde::{Deserialize, Serialize};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeSet, HashMap, HashSet},
    rc::Rc,
    sync::Arc,
    time::Duration,
};
use tokio::sync::{
    broadcast::{Receiver, error::RecvError},
    watch,
};

const RECORD_KEY: &str = "session";

/// O que é preciso para reabrir a conta sem rede.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Record {
    pub(crate) store: StoreRef,
    pub(crate) homeserver: String,
    /// Versão da sincronização moderna descoberta no provedor (MSC4186).
    pub(crate) sliding_stable: bool,
    pub(crate) auth: Auth,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) enum Auth {
    Password(Box<MatrixSession>),
    Browser(Box<OAuthSession>),
}

/// Banco local de uma conta: nome sorteado e a senha que o cifra.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct StoreRef {
    name: String,
    passphrase: String,
}

impl StoreRef {
    pub(crate) fn random() -> Result<Self> {
        Ok(Self { name: format!("account-{}", random_hex::<8>()?), passphrase: random_hex::<32>()? })
    }
}

fn random_hex<const N: usize>() -> Result<String> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(error::unexpected)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

pub(crate) enum Server<'a> {
    /// Digitado pela pessoa: nome do servidor ou endereço.
    Typed(&'a str),
    /// Endereço e versão já descobertos, guardados no registro.
    Known { url: &'a str, sliding_stable: bool },
}

/// Cria o cliente. Sem `store`, tudo fica em memória (descoberta e cadastro).
pub(crate) async fn build_client(ctx: &Ctx, server: Server<'_>, store: Option<&StoreRef>) -> Result<Client> {
    let builder = Client::builder()
        .handle_refresh_tokens()
        // Sem limite, um provedor com erro 5xx deixaria o pedido sem resposta para sempre.
        .request_config(RequestConfig::new().retry_limit(3))
        .with_encryption_settings(EncryptionSettings {
            auto_enable_cross_signing: true,
            auto_enable_backups: true,
            backup_download_strategy: BackupDownloadStrategy::AfterDecryptionFailure,
        });
    let builder = match server {
        Server::Typed(input) => {
            let input = input.trim();
            let input = if is_loopback(input) { format!("http://{input}") } else { input.to_owned() };
            builder
                .server_name_or_homeserver_url(input)
                .sliding_sync_version_builder(VersionBuilder::Discover)
        }
        Server::Known { url, sliding_stable } => {
            let version = if sliding_stable { VersionBuilder::Stable } else { VersionBuilder::Unstable };
            builder.homeserver_url(url).sliding_sync_version_builder(version)
        }
    };
    #[cfg(not(target_family = "wasm"))]
    let builder = match store {
        Some(store) => builder.sqlite_store(ctx.config.data_dir.join(&store.name), Some(&store.passphrase)),
        None => builder,
    };
    #[cfg(target_family = "wasm")]
    let builder = match store {
        Some(store) => builder.indexeddb_store(
            &format!("{}-{}", ctx.config.data_dir.display(), store.name),
            Some(&store.passphrase),
        ),
        None => builder,
    };
    builder.build().await.map_err(build_failure)
}

/// Servidores de desenvolvimento na própria máquina não têm TLS. O nome precisa ser exato:
/// `localhost.exemplo.org` não pode receber a senha em texto aberto.
fn is_loopback(server: &str) -> bool {
    let (host, port) = server.split_once(':').unwrap_or((server, ""));
    matches!(host, "localhost" | "127.0.0.1") && port.bytes().all(|byte| byte.is_ascii_digit())
}

fn build_failure(error: matrix_sdk::ClientBuildError) -> Failure {
    use matrix_sdk::ClientBuildError as E;
    let kind = match &error {
        E::SlidingSyncVersion(_) => FailureKind::ProviderUnsupported,
        E::InvalidServerName | E::AutoDiscovery(_) | E::Url(_) | E::Http(_) => FailureKind::ProviderNotFound,
        #[cfg(not(target_family = "wasm"))]
        E::SqliteStore(_) => FailureKind::Storage,
        #[cfg(target_family = "wasm")]
        E::IndexeddbStore(_) => FailureKind::Storage,
        _ => FailureKind::Unexpected,
    };
    Failure::new(kind, error.to_string())
}

/// Apaga o banco local. Um arquivo ainda aberto fica para [`remove_orphan_stores`].
pub(crate) async fn wipe_store(ctx: &Ctx, store: &StoreRef) {
    #[cfg(not(target_family = "wasm"))]
    {
        let path = ctx.config.data_dir.join(&store.name);
        for _ in 0..10 {
            match std::fs::remove_dir_all(&path) {
                Ok(()) => return,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
                Err(_) => sleep(Duration::from_millis(200)).await,
            }
        }
        log::warn!("o banco local será apagado na próxima abertura");
    }
    #[cfg(target_family = "wasm")]
    crate::runtime::browser::delete_databases(
        &format!("{}-{}", ctx.config.data_dir.display(), store.name),
        None,
    );
}

/// Remove bancos de contas que já saíram ou de entradas canceladas.
pub(crate) fn remove_orphan_stores(ctx: &Ctx, keep: Option<&StoreRef>) {
    #[cfg(not(target_family = "wasm"))]
    {
        let Ok(entries) = std::fs::read_dir(&ctx.config.data_dir) else { return };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if name.starts_with("account-")
                && keep.is_none_or(|store| store.name != name)
                && let Err(error) = std::fs::remove_dir_all(entry.path())
            {
                log::warn!("banco antigo não apagado: {error}");
            }
        }
    }
    #[cfg(target_family = "wasm")]
    {
        let prefix = ctx.config.data_dir.display();
        let keep = keep.map(|store| format!("{prefix}-{}", store.name));
        crate::runtime::browser::delete_databases(&format!("{prefix}-account-"), keep.as_deref());
    }
}

/// `Ok(None)`: não há conta salva.
pub(crate) fn read_record(ctx: &Ctx) -> Result<Option<Record>> {
    let Some(json) = ctx.config.secrets.get(RECORD_KEY).map_err(error::storage)? else { return Ok(None) };
    serde_json::from_str(&json).map(Some).map_err(error::storage)
}

/// Antes de uma conta nova substituir uma ilegível: a cópia do segredo e os bancos são guardados
/// sob outro nome, fora do alcance de [`remove_orphan_stores`].
pub(crate) fn preserve_unreadable(ctx: &Ctx) {
    if !ctx.unreadable_record.replace(false) {
        return;
    }
    ctx.config.secrets.preserve(RECORD_KEY);
    #[cfg(not(target_family = "wasm"))]
    {
        let Ok(entries) = std::fs::read_dir(&ctx.config.data_dir) else { return };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str().filter(|name| name.starts_with("account-")) else { continue };
            let kept = ctx.config.data_dir.join(format!("preservado-{name}"));
            if let Err(error) = std::fs::rename(entry.path(), kept) {
                log::warn!("banco não preservado: {error}");
            }
        }
    }
}

fn write_record(ctx: &Ctx, record: &Record) -> Result<()> {
    let json = serde_json::to_string(record).map_err(error::storage)?;
    ctx.config.secrets.set(RECORD_KEY, &json).map_err(error::storage)
}

pub(crate) fn forget_record(ctx: &Ctx) {
    ctx.config.secrets.remove(RECORD_KEY);
}

pub(crate) async fn restore_client(ctx: &Ctx, record: &Record) -> Result<Client> {
    let server = Server::Known { url: &record.homeserver, sliding_stable: record.sliding_stable };
    let client = build_client(ctx, server, Some(&record.store)).await?;
    match &record.auth {
        Auth::Password(session) => client
            .matrix_auth()
            .restore_session((**session).clone(), RoomLoadSettings::default())
            .await
            .map_err(error::sdk)?,
        Auth::Browser(session) => client
            .oauth()
            .restore_session((**session).clone(), RoomLoadSettings::default())
            .await
            .map_err(error::sdk)?,
    }
    Ok(client)
}

pub(crate) struct Session {
    pub(crate) client: Client,
    pub(crate) sync: SyncService,
    events: UnboundedSender<Event>,
    record: RefCell<Record>,
    tasks: RefCell<Vec<AbortHandle>>,
    pub(crate) timelines: Timelines,
    pub(crate) members: RefCell<HashMap<OwnedRoomId, AbortHandle>>,
    pub(crate) media: MediaRegistry,
    /// Avisa o laço dos retratos de salas e comunidades.
    pub(crate) rooms_dirty: UnboundedSender<Option<OwnedRoomId>>,
    pub(crate) security_dirty: UnboundedSender<()>,
    pub(crate) verifications: security::Verifications,
    pub(crate) online: Cell<bool>,
    /// Encerrada: pedidos ainda em andamento não podem criar tarefas nem publicar a conta.
    pub(crate) closed: Cell<bool>,
    pub(crate) send_order: futures_util::lock::Mutex<()>,
    /// Uma conversa privada é aberta por vez; guarda as criadas antes de o `m.direct` voltar do
    /// servidor, para um segundo clique não criar outra.
    pub(crate) directs: futures_util::lock::Mutex<HashMap<OwnedUserId, OwnedRoomId>>,
    /// Com quem é a conversa privada que o `m.direct` ainda não conta: criada ou aceita agora.
    pub(crate) direct_hints: RefCell<HashMap<OwnedRoomId, OwnedUserId>>,
    /// Criações em andamento: até terminarem não se sabe o que são as salas que aparecem.
    pub(crate) creating: Cell<u32>,
    /// Canais criados que ainda não constam na comunidade.
    pub(crate) unlisted: RefCell<HashSet<OwnedRoomId>>,
    pub(crate) waiters: queue::Waiters,
    /// Salas com a fila parada depois de um erro passageiro, à espera do reenvio.
    pub(crate) stopped: RefCell<HashSet<OwnedRoomId>>,
    /// Convites de comunidade aceitos que ainda não têm o que mostrar: seguem como convite.
    pub(crate) joining: RefCell<HashMap<OwnedRoomId, Membership>>,
    /// Salas e comunidades que a interface já recebeu como suas.
    pub(crate) listed: watch::Sender<HashSet<RoomId>>,
    /// Só mensagens a partir daqui geram aviso.
    pub(crate) started: MilliSecondsSinceUnixEpoch,
    pub(crate) presence: Presences,
    pub(crate) ignored: RefCell<BTreeSet<OwnedUserId>>,
    /// Um pedido de ignorar por vez.
    pub(crate) ignoring: futures_util::lock::Mutex<()>,
    pub(crate) search_edits: RefCell<HashMap<OwnedRoomId, search::Edits>>,
}

impl Session {
    pub(crate) fn emit(&self, event: Event) {
        let _ = self.events.unbounded_send(event);
    }

    pub(crate) fn spawn(&self, ctx: &Ctx, task: impl Future<Output = ()> + 'static) {
        if self.closed.get() {
            return;
        }
        let handle = ctx.spawn(task);
        self.tasks.borrow_mut().push(handle);
    }

    pub(crate) fn own_user(&self) -> Result<&matrix_sdk::ruma::UserId> {
        self.client.user_id().ok_or_else(|| Failure::new(FailureKind::SessionExpired, "conta desconectada"))
    }

    pub(crate) fn abort_tasks(&self) {
        self.closed.set(true);
        for task in self.tasks.borrow_mut().drain(..) {
            task.abort();
        }
        for (_, task) in self.members.borrow_mut().drain() {
            task.abort();
        }
        self.timelines.clear();
        self.verifications.clear();
        self.waiters.clear();
    }

    pub(crate) async fn shutdown(&self) {
        self.abort_tasks();
        self.sync.stop().await;
        if self.online.get() {
            presence::leave(&self.client).await;
        }
    }

    pub(crate) fn is_ignored(&self, user: &matrix_sdk::ruma::UserId) -> bool {
        self.ignored.borrow().contains(user)
    }

    pub(crate) async fn account(&self) -> Result<Account> {
        let user_id = self.own_user()?;
        let device_id = self
            .client
            .device_id()
            .ok_or_else(|| Failure::new(FailureKind::SessionExpired, "conta sem aparelho"))?;
        let account = self.client.account();
        // Sem rede ficam os dados guardados no banco local.
        let name = match timeout(account.get_display_name(), Duration::from_secs(5)).await {
            Ok(Ok(name)) => name,
            _ => None,
        };
        let name = name.unwrap_or_else(|| user_id.localpart().to_owned());
        let avatar = match timeout(account.get_avatar_url(), Duration::from_secs(5)).await {
            Ok(Ok(url)) => url,
            _ => account.get_cached_avatar_url().await.ok().flatten(),
        };
        let manage_url = match self.record.borrow().auth {
            Auth::Password(_) => false,
            Auth::Browser(_) => true,
        };
        let manage_url = if manage_url {
            let metadata = self.client.oauth().cached_server_metadata().await.ok();
            metadata.and_then(|metadata| metadata.account_management_uri).map(|url| Arc::from(url.as_str()))
        } else {
            None
        };
        Ok(Account {
            user_id: UserId::new(user_id.as_str()),
            device_id: DeviceId::new(device_id.as_str()),
            display_name: name.into(),
            avatar: avatar.map(|url| self.media.avatar(&url)),
            manage_url,
        })
    }

    pub(crate) async fn publish_account(&self) {
        match self.account().await {
            // A conta pode ter saído enquanto o perfil era consultado.
            Ok(_) if self.closed.get() => {}
            Ok(account) => self.emit(Event::Session(SessionState::SignedIn(account))),
            Err(failure) => log::warn!("conta indisponível: {failure}"),
        }
    }

    pub(crate) fn avatar_id(&self, url: Option<&matrix_sdk::ruma::MxcUri>) -> Option<MediaId> {
        url.map(|url| self.media.avatar(&url.to_owned()))
    }

    fn persist(&self, ctx: &Ctx) {
        let mut record = self.record.borrow_mut();
        let updated = match &record.auth {
            Auth::Password(_) => self.client.matrix_auth().session().map(|s| Auth::Password(Box::new(s))),
            Auth::Browser(_) => self.client.oauth().full_session().map(|s| Auth::Browser(Box::new(s))),
        };
        if let Some(auth) = updated {
            record.auth = auth;
            if let Err(failure) = write_record(ctx, &record) {
                log::warn!("tokens renovados não foram salvos: {failure}");
            }
        }
    }
}

/// Salva o registro, liga a sincronização e publica os primeiros retratos.
pub(crate) async fn activate(ctx: &Rc<Ctx>, client: Client, record: Record, fresh: bool) -> Result<()> {
    write_record(ctx, &record)?;
    client.send_queue().enable_upload_progress(true);
    let sync =
        SyncService::builder(client.clone()).with_offline_mode().build().await.map_err(error::unexpected)?;

    let (rooms_dirty, rooms_changes) = mpsc::unbounded();
    let (security_dirty, security_changes) = mpsc::unbounded();
    let (presence, pokes) = Presences::new();
    let session = Rc::new(Session {
        client,
        sync,
        events: ctx.event_sender(),
        record: RefCell::new(record),
        tasks: RefCell::default(),
        timelines: Timelines::default(),
        members: RefCell::default(),
        media: MediaRegistry::default(),
        rooms_dirty,
        security_dirty,
        verifications: security::Verifications::default(),
        online: Cell::new(false),
        closed: Cell::new(false),
        send_order: Default::default(),
        directs: Default::default(),
        direct_hints: RefCell::default(),
        creating: Cell::new(0),
        unlisted: RefCell::default(),
        waiters: Default::default(),
        stopped: RefCell::default(),
        joining: RefCell::default(),
        listed: watch::Sender::default(),
        started: MilliSecondsSinceUnixEpoch::now(),
        presence,
        ignored: RefCell::default(),
        ignoring: Default::default(),
        search_edits: RefCell::default(),
    });
    ctx.set_session(Rc::clone(&session));
    // Antes de qualquer pedido à rede: um token renovado aqui precisa ser salvo.
    let session_changes = session.client.subscribe_to_session_changes();
    ctx.emit(Event::Connection(Connection::Connecting));
    session.publish_account().await;

    // Os assinantes são criados antes do primeiro sync para nada se perder.
    notify::listen(ctx, &session);
    ctx.calls.attach(&session);
    security::watch(ctx, &session, security_changes);
    rooms::watch(ctx, &session, rooms_changes);
    people::watch_ignored(ctx, &session).await;
    presence::watch(ctx, &session, pokes);
    session.spawn(ctx, watch_session_changes(Rc::clone(ctx), Rc::clone(&session), session_changes));
    let updates = session.client.send_queue().subscribe();
    session.spawn(ctx, queue::watch(Rc::clone(&session), updates));
    session.spawn(ctx, watch_connection(Rc::clone(&session), fresh));
    session.sync.start().await;

    let queue = session.client.send_queue();
    queue.respawn_tasks_for_rooms_with_unsent_requests().await;
    // Saíram da conta durante a ativação: nada pode continuar rodando.
    if session.closed.get() {
        session.sync.stop().await;
    }
    Ok(())
}

async fn watch_connection(session: Rc<Session>, fresh: bool) {
    let states = session.sync.state();
    let list_states = session.sync.room_list_service().state();
    let mut state = states.get();
    let mut list = list_states.get();
    let states = states.fuse();
    let list_states = list_states.fuse();
    pin_mut!(states, list_states);
    let mut synced = false;
    let mut published = Connection::Connecting;
    loop {
        let running = matches!(list, room_list_service::State::Running);
        let connection = match state {
            sync_service::State::Offline => Connection::Offline,
            sync_service::State::Running if running => Connection::Online,
            sync_service::State::Running | sync_service::State::Idle if fresh && !synced => {
                Connection::Syncing
            }
            sync_service::State::Running if synced => Connection::Online,
            sync_service::State::Running
            | sync_service::State::Idle
            | sync_service::State::Terminated
            | sync_service::State::Error(_) => Connection::Connecting,
        };
        session.online.set(connection == Connection::Online);
        if connection != published {
            published = connection;
            session.emit(Event::Connection(connection));
            if connection == Connection::Online {
                synced = true;
                session.client.send_queue().set_enabled(true).await;
                session.stopped.borrow_mut().clear();
                let _ = session.rooms_dirty.unbounded_send(None);
                let _ = session.security_dirty.unbounded_send(());
                session.publish_account().await;
            }
            session.timelines.refresh();
        }
        if matches!(state, sync_service::State::Error(_) | sync_service::State::Terminated) {
            sleep(Duration::from_secs(3)).await;
            session.sync.start().await;
        }
        select! {
            next = states.next() => match next {
                Some(next) => state = next,
                None => return,
            },
            next = list_states.next() => match next {
                Some(next) => list = next,
                None => return,
            },
        }
    }
}

async fn watch_session_changes(ctx: Rc<Ctx>, session: Rc<Session>, mut changes: Receiver<SessionChange>) {
    loop {
        match changes.recv().await {
            Ok(SessionChange::TokensRefreshed) => session.persist(&ctx),
            Ok(SessionChange::UnknownToken(_)) => {
                let owner = Rc::clone(&ctx);
                // Em tarefa própria: encerrar a sessão aborta esta.
                ctx.spawn(async move {
                    let reason = Failure::new(FailureKind::SessionExpired, "token recusado");
                    end(&owner, Some(reason), false).await;
                });
                return;
            }
            Err(RecvError::Lagged(_)) => session.persist(&ctx),
            Err(RecvError::Closed) => return,
        }
    }
}

/// Encerra a conta neste aparelho. `logout` também invalida o token no provedor.
pub(crate) async fn end(ctx: &Rc<Ctx>, reason: Option<Failure>, logout: bool) {
    let Some(session) = ctx.take_session() else { return };
    // Antes de o token deixar de valer.
    ctx.calls.detach().await;
    session.shutdown().await;
    // Apagado antes da rede: uma entrada nova durante o logout não pode perder o registro dela.
    let store = session.record.borrow().store.clone();
    forget_record(ctx);
    if logout {
        let result = timeout(session.client.logout().into_future(), Duration::from_secs(10)).await;
        if !matches!(result, Ok(Ok(()))) {
            log::warn!("o provedor não confirmou a saída");
        }
    }
    drop(session);
    wipe_store(ctx, &store).await;
    ctx.emit(Event::Rooms([].into()));
    ctx.emit(Event::Communities([].into()));
    ctx.emit(Event::Session(SessionState::SignedOut { reason }));
}

/// Endereço de retorno da autorização na Web.
pub(crate) fn page_redirect(redirect: &OAuthRedirect) -> Option<&url::Url> {
    match redirect {
        OAuthRedirect::Loopback => None,
        OAuthRedirect::Page(url) => Some(url),
    }
}

#[cfg(test)]
mod tests {
    use super::is_loopback;

    #[test]
    fn only_the_exact_local_hosts_skip_tls() {
        assert!(is_loopback("localhost") && is_loopback("127.0.0.1:18008"));
        assert!(!is_loopback("localhost.example.org"));
        assert!(!is_loopback("127.0.0.1.example.org"));
        assert!(!is_loopback("localhost:80@example.org"));
    }
}
