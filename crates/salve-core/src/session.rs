//! Connected session including the client, sync, background tasks and saved credentials.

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
    Account, AccountManagement, Connection, DeviceId, Event, Failure, FailureKind, MediaId, Membership,
    RoomId, SessionState, UserId,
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

/// Data needed to reopen the account offline.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Record {
    pub(crate) store: StoreRef,
    pub(crate) homeserver: String,
    /// Sliding sync version advertised by the provider (MSC4186).
    pub(crate) sliding_stable: bool,
    pub(crate) auth: Auth,
    /// Last own profile name returned by the account endpoint. Earlier
    /// installations have no value until the next successful connection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) display_name: Option<String>,
    #[serde(default)]
    pub(crate) availability: salve_api::Availability,
    #[serde(default)]
    pub(crate) sharing: salve_api::SocialSharing,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) enum Auth {
    Password(Box<MatrixSession>),
    Browser(Box<OAuthSession>),
}

/// Local account store with a random database name and encryption passphrase.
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

pub(crate) fn random_hex<const N: usize>() -> Result<String> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(error::unexpected)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

pub(crate) enum Server<'a> {
    /// Server name or URL entered by the user.
    Typed(&'a str),
    /// Previously discovered server URL and sync version.
    Known { url: &'a str, sliding_stable: bool },
}

/// Build the client. Without `store`, use in-memory storage for discovery and registration.
pub(crate) async fn build_client(ctx: &Ctx, server: Server<'_>, store: Option<&StoreRef>) -> Result<Client> {
    let builder = Client::builder()
        .handle_refresh_tokens()
        .with_threading_support(matrix_sdk::ThreadingSupport::Enabled { with_subscriptions: false })
        // Limit retries so persistent 5xx responses cannot keep a command pending forever.
        .request_config(RequestConfig::new().retry_limit(3))
        .with_encryption_settings(EncryptionSettings {
            auto_enable_cross_signing: true,
            auto_enable_backups: true,
            backup_download_strategy: BackupDownloadStrategy::AfterDecryptionFailure,
        });
    let address = provider_address(match server {
        Server::Typed(input) => input,
        Server::Known { url, .. } => url,
    })?;
    let local_http = address.scheme() == "http";
    #[cfg(not(target_family = "wasm"))]
    let builder = if local_http {
        builder
    } else {
        // Cover redirects and discovery as well as authenticated requests.
        // Keep the SDK's timeouts and HTTP/2 liveness checks.
        let http = matrix_sdk::reqwest::Client::builder()
            .user_agent("matrix-rust-sdk")
            .https_only(true)
            .min_tls_version(matrix_sdk::reqwest::tls::Version::TLS_1_2)
            .timeout(Duration::from_secs(30))
            .http2_keep_alive_interval(Duration::from_secs(10))
            .http2_keep_alive_timeout(Duration::from_secs(5))
            .http2_keep_alive_while_idle(true)
            .build()
            .map_err(error::unexpected)?;
        builder.http_client(http)
    };
    let builder = match server {
        Server::Typed(_) => builder
            .server_name_or_homeserver_url(address.as_str())
            .sliding_sync_version_builder(VersionBuilder::Discover),
        Server::Known { sliding_stable, .. } => {
            let version = if sliding_stable { VersionBuilder::Stable } else { VersionBuilder::Unstable };
            builder.homeserver_url(address.as_str()).sliding_sync_version_builder(version)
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
    let client = builder.build().await.map_err(build_failure)?;
    // The well-known document may delegate to another homeserver. Check
    // that destination before using the client for login or session restore.
    validate_provider(&client.homeserver(), local_http)?;
    Ok(client)
}

fn invalid_address() -> Failure {
    Failure::new(FailureKind::InvalidProviderUrl, "Expected a Matrix server name or HTTPS address")
}

fn provider_address(value: &str) -> Result<url::Url> {
    let input = value.trim();
    if input.is_empty() || input.contains(['\\', '@']) || input.chars().any(char::is_whitespace) {
        return Err(invalid_address());
    }
    let address = if input.contains("://") {
        url::Url::parse(input)
    } else if is_loopback(input.trim_end_matches('/')) {
        url::Url::parse(&format!("http://{input}"))
    } else {
        url::Url::parse(&format!("https://{input}"))
    }
    .map_err(|_| invalid_address())?;
    validate_provider(&address, true)?;
    Ok(address)
}

fn validate_provider(address: &url::Url, local_http: bool) -> Result<()> {
    if !safe_management_url(address)
        || address.query().is_some()
        || address.fragment().is_some()
        || !local_http && address.scheme() != "https"
    {
        return Err(invalid_address());
    }
    Ok(())
}

/// Local development servers can use HTTP. Match loopback exactly to prevent lookalikes such as
/// `localhost.example.org` from receiving passwords over an insecure connection.
fn is_loopback(server: &str) -> bool {
    let (host, port) = server.split_once(':').unwrap_or((server, ""));
    matches!(host, "localhost" | "127.0.0.1") && port.bytes().all(|byte| byte.is_ascii_digit())
}

fn safe_management_url(url: &url::Url) -> bool {
    url.username().is_empty()
        && url.password().is_none()
        && url
            .host_str()
            .is_some_and(|host| url.scheme() == "https" || url.scheme() == "http" && is_loopback(host))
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

/// Delete the local store. [`remove_orphan_stores`] retries files that are still open.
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
        log::warn!("Local database removal deferred until next launch");
    }
    #[cfg(target_family = "wasm")]
    crate::runtime::browser::delete_databases(
        &format!("{}-{}", ctx.config.data_dir.display(), store.name),
        None,
    );
}

/// Remove stores left behind by sign-outs or cancelled sign-ins.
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
                log::warn!(error:? = error; "Could not remove previous database");
            }
        }
    }
    #[cfg(target_family = "wasm")]
    {
        // IndexedDB databases cannot be renamed. Keep them all while an unreadable account is backed up.
        if !matches!(ctx.config.secrets.get(&crate::secrets::backup_key(RECORD_KEY)), Ok(None)) {
            return;
        }
        let prefix = ctx.config.data_dir.display();
        let keep = keep.map(|store| format!("{prefix}-{}", store.name));
        crate::runtime::browser::delete_databases(&format!("{prefix}-account-"), keep.as_deref());
    }
}

/// Return `Ok(None)` when there is no saved account.
pub(crate) fn read_record(ctx: &Ctx) -> Result<Option<Record>> {
    let Some(json) = ctx.config.secrets.get(RECORD_KEY).map_err(error::storage)? else { return Ok(None) };
    serde_json::from_str(&json).map(Some).map_err(error::storage)
}

/// Before replacing an unreadable account, back up the secret and keep its databases out of the scope of
/// [`remove_orphan_stores`].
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
            let kept = ctx.config.data_dir.join(format!("preserved-{name}"));
            if let Err(error) = std::fs::rename(entry.path(), kept) {
                log::warn!(error:? = error; "Could not retain database");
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
    pub(crate) delivered: crate::delivery::Receipts,
    pub(crate) acknowledgements: RefCell<crate::delivery::Outgoing>,
    pub(crate) privacy: Rc<Cell<salve_api::ChatPrivacy>>,
    pub(crate) members: RefCell<HashMap<OwnedRoomId, AbortHandle>>,
    pub(crate) recognition: RefCell<Option<(salve_api::CommunityMember, AbortHandle)>>,
    pub(crate) recent_recognition: RefCell<crate::recognition::Recent>,
    pub(crate) media: MediaRegistry,
    pub(crate) profile_downloads: tokio::sync::Semaphore,
    pub(crate) image_spaces: tokio::sync::OnceCell<matrix_sdk_ui::spaces::SpaceService>,
    /// Wake the room and community snapshot loop.
    pub(crate) rooms_dirty: UnboundedSender<Option<OwnedRoomId>>,
    pub(crate) security_dirty: UnboundedSender<()>,
    pub(crate) device_challenge: RefCell<Option<crate::account::DeviceChallenge>>,
    pub(crate) verifications: security::Verifications,
    pub(crate) online: Cell<bool>,
    /// A closed session must reject new tasks and suppress account updates from in-flight requests.
    pub(crate) closed: Cell<bool>,
    pub(crate) bookmark_updates: futures_util::lock::Mutex<()>,
    pub(crate) contact_updates: futures_util::lock::Mutex<()>,
    pub(crate) organizing: Cell<bool>,
    pub(crate) send_order: futures_util::lock::Mutex<()>,
    /// Serialize direct chat creation. Remember new rooms until `m.direct` syncs to keep a second click
    /// from creating duplicates.
    pub(crate) directs: futures_util::lock::Mutex<HashMap<OwnedUserId, OwnedRoomId>>,
    /// Peer of a newly created or accepted direct chat still missing from `m.direct`.
    pub(crate) direct_hints: RefCell<HashMap<OwnedRoomId, OwnedUserId>>,
    /// Rooms may appear before their creation requests finish and establish their type.
    pub(crate) creating: Cell<u32>,
    /// Newly created channels awaiting a link from their community.
    pub(crate) unlisted: RefCell<HashSet<OwnedRoomId>>,
    pub(crate) waiters: queue::Waiters,
    /// Queues paused by transient failures and waiting for retry.
    pub(crate) stopped: RefCell<HashSet<OwnedRoomId>>,
    /// Keep accepted community invites visible until there is something to show.
    pub(crate) joining: RefCell<HashMap<OwnedRoomId, Membership>>,
    /// Joined rooms published to the UI. Only a confirmed DM has a receipt peer.
    pub(crate) listed: watch::Sender<HashMap<RoomId, Option<salve_api::Person>>>,
    /// Only messages received after this point trigger alerts.
    pub(crate) started: MilliSecondsSinceUnixEpoch,
    pub(crate) presence: Presences,
    pub(crate) social: crate::social::Social,
    pub(crate) ignored: RefCell<BTreeSet<OwnedUserId>>,
    /// Serialize updates to the ignored user list.
    pub(crate) ignoring: futures_util::lock::Mutex<()>,
    pub(crate) searches: RefCell<search::Searches>,
    pub(crate) draft_updates: tokio::sync::Mutex<()>,
}

#[derive(Clone, Copy)]
enum ProfileSource {
    Local,
    Provider,
}

impl Session {
    pub(crate) fn password_login(&self) -> bool {
        matches!(self.record.borrow().auth, Auth::Password(_))
    }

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
        self.client.user_id().ok_or_else(|| Failure::new(FailureKind::SessionExpired, "Signed out"))
    }

    pub(crate) fn abort_tasks(&self) {
        self.closed.set(true);
        for task in self.tasks.borrow_mut().drain(..) {
            task.abort();
        }
        if let Some((_, task)) = self.recognition.take() {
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

    pub(crate) fn save_availability(&self, ctx: &Ctx, mode: salve_api::Availability) -> Result<()> {
        let mut record = self.record.borrow_mut();
        if record.availability == mode {
            return Ok(());
        }
        let previous = std::mem::replace(&mut record.availability, mode);
        if let Err(failure) = write_record(ctx, &record) {
            record.availability = previous;
            return Err(failure);
        }
        Ok(())
    }

    pub(crate) fn save_sharing(
        &self,
        ctx: &Ctx,
        next: salve_api::SocialSharing,
    ) -> Result<salve_api::Outcome> {
        let mut record = self.record.borrow_mut();
        let previous = std::mem::replace(&mut record.sharing, next);
        if let Err(error) = write_record(ctx, &record) {
            record.sharing = previous;
            return Err(error);
        }
        self.social.configure(next);
        self.emit(Event::SocialSharing(next));
        Ok(salve_api::Outcome::Done)
    }

    pub(crate) fn is_ignored(&self, user: &matrix_sdk::ruma::UserId) -> bool {
        self.ignored.borrow().contains(user)
    }

    async fn account(&self, ctx: &Ctx, source: ProfileSource) -> Result<Account> {
        let user_id = self.own_user()?;
        let device_id = self
            .client
            .device_id()
            .ok_or_else(|| Failure::new(FailureKind::SessionExpired, "Missing account device"))?;
        let account = self.client.account();
        // A restored session can paint immediately, even on a slow network.
        // Never use a name from an arbitrary room as this account's profile.
        let cached_name = || self.record.borrow().display_name.clone();
        let (name, avatar) = match source {
            ProfileSource::Local => (cached_name(), account.get_cached_avatar_url().await.ok().flatten()),
            ProfileSource::Provider => {
                let name = match timeout(account.get_display_name(), Duration::from_secs(5)).await {
                    Ok(Ok(name)) => {
                        let mut record = self.record.borrow_mut();
                        if !self.closed.get()
                            && record.display_name != name
                            && name.as_ref().is_none_or(|v| v.len() <= 1024)
                        {
                            record.display_name.clone_from(&name);
                            if let Err(error) = write_record(ctx, &record) {
                                log::warn!(error:? = error; "Could not save the account display name");
                            }
                        }
                        name
                    }
                    _ => cached_name(),
                };
                let avatar = match timeout(account.get_avatar_url(), Duration::from_secs(5)).await {
                    Ok(Ok(url)) => url,
                    _ => account.get_cached_avatar_url().await.ok().flatten(),
                };
                (name, avatar)
            }
        };
        let name = name.unwrap_or_else(|| user_id.localpart().to_owned());
        let management = if self.password_login() {
            AccountManagement::InApp
        } else {
            let metadata = self.client.oauth().cached_server_metadata().await.ok();
            let url = metadata
                .and_then(|metadata| metadata.account_management_uri)
                .filter(safe_management_url)
                .map(|url| Arc::from(url.as_str()));
            AccountManagement::Provider { url }
        };
        Ok(Account {
            user_id: UserId::new(user_id.as_str()),
            device_id: DeviceId::new(device_id.as_str()),
            display_name: name.into(),
            avatar: avatar.map(|url| self.media.avatar(&url)),
            management,
        })
    }

    pub(crate) async fn refresh_account(&self, ctx: &Ctx) {
        self.publish_account(ctx, ProfileSource::Provider).await;
    }

    async fn publish_account(&self, ctx: &Ctx, source: ProfileSource) {
        match self.account(ctx, source).await {
            // Sign-out may have occurred during profile lookup.
            Ok(_) if self.closed.get() => {}
            Ok(account) => self.emit(Event::Session(SessionState::SignedIn(account))),
            Err(failure) => log::warn!(error:? = failure; "Account unavailable"),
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
                log::warn!(error:? = failure; "Could not persist renewed credentials");
            }
        }
    }
}

/// Save credentials, start sync and publish the initial snapshots.
pub(crate) async fn activate(ctx: &Rc<Ctx>, client: Client, record: Record, fresh: bool) -> Result<()> {
    write_record(ctx, &record)?;
    client.send_queue().enable_upload_progress(true);
    let sync =
        SyncService::builder(client.clone()).with_offline_mode().build().await.map_err(error::unexpected)?;

    let (rooms_dirty, rooms_changes) = mpsc::unbounded();
    let (security_dirty, security_changes) = mpsc::unbounded();
    let mode = record.availability;
    let (presence, receivers) = Presences::new(mode);
    presence::prepare(&client, mode).await?;
    let delivered = crate::delivery::Receipts::restore(&client, &record.store.passphrase).await;
    let session = Rc::new(Session {
        client,
        sync,
        events: ctx.event_sender(),
        social: crate::social::Social::new(record.sharing, mode),
        record: RefCell::new(record),
        tasks: RefCell::default(),
        timelines: Timelines::default(),
        delivered,
        acknowledgements: Default::default(),
        privacy: Rc::clone(&ctx.privacy),
        members: RefCell::default(),
        recognition: RefCell::default(),
        recent_recognition: RefCell::default(),
        media: MediaRegistry::default(),
        profile_downloads: tokio::sync::Semaphore::new(2),
        image_spaces: Default::default(),
        rooms_dirty,
        security_dirty,
        device_challenge: RefCell::default(),
        verifications: security::Verifications::default(),
        online: Cell::new(false),
        closed: Cell::new(false),
        bookmark_updates: Default::default(),
        contact_updates: Default::default(),
        organizing: Cell::new(false),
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
        searches: RefCell::default(),
        draft_updates: Default::default(),
    });
    ctx.set_session(Rc::clone(&session));
    // Subscribe before the first network request to persist any token refresh.
    let session_changes = session.client.subscribe_to_session_changes();
    ctx.emit(Event::Connection(Connection::Connecting));
    session.publish_account(ctx, if fresh { ProfileSource::Provider } else { ProfileSource::Local }).await;

    // Install subscribers before the first sync to avoid missing updates.
    notify::listen(ctx, &session);
    ctx.calls.attach(&session);
    security::watch(ctx, &session, security_changes);
    rooms::watch(ctx, &session, rooms_changes);
    people::watch_ignored(ctx, &session).await;
    crate::contacts::watch(ctx, &session).await;
    crate::typing::listen(ctx, &session);
    presence::watch(ctx, &session, receivers);
    crate::social::watch(ctx, &session);
    session.spawn(ctx, watch_session_changes(Rc::clone(ctx), Rc::clone(&session), session_changes));
    let updates = session.client.send_queue().subscribe();
    session.spawn(ctx, queue::watch(Rc::clone(&session), updates));
    session.spawn(ctx, watch_connection(Rc::clone(ctx), Rc::clone(&session), fresh));
    session.sync.start().await;

    let queue = session.client.send_queue();
    queue.respawn_tasks_for_rooms_with_unsent_requests().await;
    // Sign-out during activation must stop the new tasks as well.
    if session.closed.get() {
        session.sync.stop().await;
    }
    Ok(())
}

async fn watch_connection(ctx: Rc<Ctx>, session: Rc<Session>, fresh: bool) {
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
            if connection != Connection::Online {
                session.social.invalidate();
                crate::recognition::clear_if(&session, |_| true);
            }
            session.social.wake();
            published = connection;
            session.emit(Event::Connection(connection));
            if connection == Connection::Online {
                synced = true;
                session.client.send_queue().set_enabled(true).await;
                session.stopped.borrow_mut().clear();
                let _ = session.rooms_dirty.unbounded_send(None);
                let _ = session.security_dirty.unbounded_send(());
                session.refresh_account(&ctx).await;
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
                // Use a separate task because ending the session aborts this one.
                ctx.spawn(async move {
                    let reason = Failure::new(FailureKind::SessionExpired, "Token rejected");
                    end(&owner, Some(reason), false).await;
                });
                return;
            }
            Err(RecvError::Lagged(_)) => session.persist(&ctx),
            Err(RecvError::Closed) => return,
        }
    }
}

/// Sign out on this device. With `logout`, also revoke the token at the provider.
pub(crate) async fn end(ctx: &Rc<Ctx>, reason: Option<Failure>, logout: bool) {
    let Some(session) = ctx.take_session() else { return };
    // Complete this step before invalidating the token.
    ctx.calls.detach().await;
    session.shutdown().await;
    // Clear the record before network I/O to avoid deleting a new session established during sign-out.
    let store = session.record.borrow().store.clone();
    forget_record(ctx);
    if logout {
        let result = timeout(session.client.logout().into_future(), Duration::from_secs(10)).await;
        if !matches!(result, Ok(Ok(()))) {
            log::warn!("Provider did not confirm sign-out");
        }
    }
    drop(session);
    wipe_store(ctx, &store).await;
    ctx.emit(Event::Rooms([].into()));
    ctx.emit(Event::Communities([].into()));
    ctx.emit(Event::Session(SessionState::SignedOut { reason }));
}

/// Web authorization callback URL.
pub(crate) fn page_redirect(redirect: &OAuthRedirect) -> Option<&url::Url> {
    match redirect {
        OAuthRedirect::Loopback => None,
        OAuthRedirect::Page(url) => Some(url),
    }
}

#[cfg(test)]
mod tests {
    use super::{is_loopback, provider_address, safe_management_url, validate_provider};

    #[test]
    fn provider_addresses_require_tls_and_cannot_downgrade_during_discovery() {
        for value in ["example.org", "example.org:8448", "https://example.org/matrix/"] {
            let address = provider_address(value).unwrap();
            assert_eq!(address.scheme(), "https");
            assert!(validate_provider(&address, false).is_ok());
        }
        for value in ["localhost:18008", "http://127.0.0.1:18008"] {
            let address = provider_address(value).unwrap();
            assert_eq!(address.scheme(), "http");
            assert!(validate_provider(&address, false).is_err());
        }
        for value in [
            "http://example.org",
            "http://localhost.example.org",
            "https://u:p@example.org",
            "localhost:18008@example.org",
            "bad provider",
            "ftp://example.org",
            "https://example.org/#login",
            "example.org?access_token=placeholder",
        ] {
            assert!(provider_address(value).is_err(), "{value}");
        }
    }

    #[test]
    fn management_links_only_allow_web_pages_without_embedded_credentials() {
        let accepted = |value| safe_management_url(&url::Url::parse(value).unwrap());
        assert!(accepted("https://accounts.example.org/sessions"));
        assert!(accepted("http://localhost:18090/account"));
        for value in [
            "javascript:alert(0)",
            "file:///a",
            "http://example.org/account",
            "http://localhost.example.org",
            "https://a@example.org/",
        ] {
            assert!(!accepted(value), "{value}");
        }
    }

    #[test]
    fn only_the_exact_local_hosts_skip_tls() {
        assert!(is_loopback("localhost") && is_loopback("127.0.0.1:18008"));
        assert!(!is_loopback("localhost.example.org"));
        assert!(!is_loopback("127.0.0.1.example.org"));
        assert!(!is_loopback("localhost:80@example.org"));
    }
}
