//! Aparelhos, verificação por comparação de símbolos (SAS) e chave de recuperação.

use crate::{
    actor::Ctx,
    error::{self, Result},
    manage::parse_user,
    session::Session,
};
use futures_channel::mpsc::{self, UnboundedReceiver, UnboundedSender};
use futures_util::{FutureExt, StreamExt, future::LocalBoxFuture, pin_mut, select, stream::FuturesUnordered};
use matrix_sdk::{
    encryption::{
        VerificationState,
        recovery::RecoveryState as SdkRecovery,
        verification::{SasState, SasVerification, VerificationRequest, VerificationRequestState},
    },
    ruma::{
        OwnedUserId,
        events::{
            key::verification::{cancel::CancelCode, request::ToDeviceKeyVerificationRequestEvent},
            room::message::{MessageType, OriginalSyncRoomMessageEvent},
        },
    },
};
use salve_api::{
    Device, DeviceId, Event, Failure, FailureKind, Outcome, RecoveryState, Secret, Security, UserId,
    Verification, VerificationCode, VerificationId, VerificationStep, VerificationTarget,
};
use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::Arc};

struct Flow {
    request: VerificationRequest,
    sas: Option<SasVerification>,
}

/// Verificações em andamento. Uma removida daqui não publica mais nada.
#[derive(Default)]
pub(crate) struct Verifications {
    flows: RefCell<HashMap<String, Flow>>,
    incoming: RefCell<Option<UnboundedSender<VerificationRequest>>>,
}

impl Verifications {
    pub(crate) fn clear(&self) {
        self.flows.borrow_mut().clear();
    }

    fn follow(&self, request: VerificationRequest) -> Result<()> {
        let sender = self.incoming.borrow();
        let sender = sender.as_ref().ok_or_else(|| error::unexpected("verificação indisponível"))?;
        sender.unbounded_send(request).map_err(error::unexpected)
    }
}

pub(crate) fn watch(ctx: &Ctx, session: &Rc<Session>, changes: UnboundedReceiver<()>) {
    let (found, requests) = mpsc::unbounded::<(OwnedUserId, String)>();
    let from_device = found.clone();
    session.client.add_event_handler(move |event: ToDeviceKeyVerificationRequestEvent| {
        let found = from_device.clone();
        async move {
            let flow = event.content.transaction_id.to_string();
            let _ = found.unbounded_send((event.sender, flow));
        }
    });
    session.client.add_event_handler(move |event: OriginalSyncRoomMessageEvent| {
        let found = found.clone();
        async move {
            if let MessageType::VerificationRequest(_) = event.content.msgtype {
                let _ = found.unbounded_send((event.sender, event.event_id.to_string()));
            }
        }
    });
    let (incoming, ours) = mpsc::unbounded();
    session.verifications.incoming.replace(Some(incoming));
    session.spawn(ctx, follow_requests(Rc::clone(session), requests, ours));
    session.spawn(ctx, publish_security(Rc::clone(session), changes));
}

/// Dono das verificações em andamento: as recebidas e as iniciadas aqui.
async fn follow_requests(
    session: Rc<Session>,
    mut received: UnboundedReceiver<(OwnedUserId, String)>,
    mut started: UnboundedReceiver<VerificationRequest>,
) {
    let mut flows = FuturesUnordered::<LocalBoxFuture<'_, ()>>::new();
    loop {
        let request = select! {
            found = received.next() => {
                let Some((user, flow)) = found else { return };
                let own = session.client.user_id() == Some(&*user);
                let encryption = session.client.encryption();
                let request = encryption.get_verification_request(&user, &flow);
                // Um pedido próprio enviado a uma sala também passa pelo handler.
                request.await.filter(|request| !(own && request.we_started()))
            }
            request = started.next() => request,
            () = flows.select_next_some() => None,
        };
        if let Some(request) = request
            && !session.verifications.flows.borrow().contains_key(request.flow_id())
        {
            let flow = Flow { request: request.clone(), sas: None };
            session.verifications.flows.borrow_mut().insert(request.flow_id().to_owned(), flow);
            flows.push(Box::pin(follow(&session, request)));
        }
    }
}

struct Progress<'a> {
    session: &'a Session,
    request: VerificationRequest,
    device_name: Option<Arc<str>>,
}

impl Progress<'_> {
    fn publish(&self, step: VerificationStep) {
        let flow = self.request.flow_id();
        if !self.session.verifications.flows.borrow().contains_key(flow) {
            return;
        }
        self.session.emit(Event::Verification(Some(Verification {
            id: VerificationId::new(flow),
            user: UserId::new(self.request.other_user_id().as_str()),
            device_name: self.device_name.clone(),
            own_device: self.request.is_self_verification(),
            step,
        })));
    }

    fn cancelled(&self, code: &CancelCode, reason: &str) {
        let kind = match code {
            CancelCode::MismatchedSas | CancelCode::KeyMismatch | CancelCode::MismatchedCommitment => {
                FailureKind::VerificationMismatch
            }
            _ => FailureKind::Cancelled,
        };
        self.publish(VerificationStep::Cancelled(Failure::new(kind, reason)));
    }
}

async fn follow(session: &Session, request: VerificationRequest) {
    let changes = request.changes().fuse();
    pin_mut!(changes);
    let mut state = request.state();
    let mut progress = Progress { session, request, device_name: None };
    loop {
        match state {
            VerificationRequestState::Created { .. } => {
                progress.publish(VerificationStep::WaitingOther);
            }
            VerificationRequestState::Requested { other_device_data, .. } => {
                progress.device_name = other_device_data.display_name().map(Into::into);
                progress.publish(VerificationStep::Requested);
            }
            VerificationRequestState::Ready { other_device_data, .. } => {
                progress.device_name = other_device_data.display_name().map(Into::into);
                progress.publish(VerificationStep::WaitingOther);
                // Só quem pediu começa a comparação, para os dois lados não se atropelarem.
                if progress.request.we_started()
                    && let Err(error) = progress.request.start_sas().await
                {
                    log::warn!("comparação não iniciada: {error}");
                }
            }
            VerificationRequestState::Transitioned { verification } => {
                if let Some(sas) = verification.sas() {
                    return compare(&progress, sas).await;
                }
            }
            VerificationRequestState::Done => return progress.publish(VerificationStep::Done),
            VerificationRequestState::Cancelled(info) => {
                return progress.cancelled(info.cancel_code(), info.reason());
            }
        }
        match changes.next().await {
            Some(next) => state = next,
            None => return,
        }
    }
}

async fn compare(progress: &Progress<'_>, sas: SasVerification) {
    let flow = progress.request.flow_id();
    if let Some(entry) = progress.session.verifications.flows.borrow_mut().get_mut(flow) {
        entry.sas = Some(sas.clone());
    }
    let changes = sas.changes().fuse();
    pin_mut!(changes);
    let mut state = sas.state();
    loop {
        match state {
            SasState::Started { .. } => {
                progress.publish(VerificationStep::WaitingOther);
                if !sas.we_started()
                    && let Err(error) = sas.accept().await
                {
                    log::warn!("comparação não aceita: {error}");
                }
            }
            SasState::Created { .. } | SasState::Accepted { .. } => {
                progress.publish(VerificationStep::WaitingOther);
            }
            SasState::KeysExchanged { emojis, decimals } => {
                let code = match emojis {
                    Some(emojis) => VerificationCode::Emoji(
                        emojis
                            .emojis
                            .iter()
                            .map(|emoji| (emoji.symbol.into(), emoji.description.into()))
                            .collect(),
                    ),
                    None => VerificationCode::Numbers([decimals.0, decimals.1, decimals.2]),
                };
                progress.publish(VerificationStep::Compare(code));
            }
            SasState::Confirmed => progress.publish(VerificationStep::Confirming),
            SasState::Done { .. } => {
                let _ = progress.session.security_dirty.unbounded_send(());
                return progress.publish(VerificationStep::Done);
            }
            SasState::Cancelled(info) => {
                return progress.cancelled(info.cancel_code(), info.reason());
            }
        }
        match changes.next().await {
            Some(next) => state = next,
            None => return,
        }
    }
}

pub(crate) async fn start(session: &Session, target: VerificationTarget) -> Result<Outcome> {
    let encryption = session.client.encryption();
    let user = match target {
        VerificationTarget::OwnDevices => session.own_user()?.to_owned(),
        VerificationTarget::User(user) => parse_user(&user)?,
    };
    let mut identity = encryption.get_user_identity(&user).await.map_err(error::storage)?;
    if identity.is_none() {
        identity = encryption.request_user_identity(&user).await.map_err(error::unexpected)?;
    }
    let identity =
        identity.ok_or_else(|| error::not_found("a conta ainda não tem identidade de criptografia"))?;
    let request = identity.request_verification().await.map_err(error::unexpected)?;
    session.verifications.follow(request)?;
    Ok(Outcome::Done)
}

fn flow_parts(
    session: &Session,
    id: &VerificationId,
) -> Option<(VerificationRequest, Option<SasVerification>)> {
    let flows = session.verifications.flows.borrow();
    flows.get(id.as_str()).map(|flow| (flow.request.clone(), flow.sas.clone()))
}

pub(crate) async fn accept(session: &Session, id: &VerificationId) -> Result<Outcome> {
    let (request, _) = flow_parts(session, id).ok_or_else(|| error::not_found(id))?;
    request.accept().await.map_err(error::sdk)?;
    Ok(Outcome::Done)
}

pub(crate) async fn confirm(session: &Session, id: &VerificationId, matches: bool) -> Result<Outcome> {
    let sas = flow_parts(session, id).and_then(|(_, sas)| sas).ok_or_else(|| error::not_found(id))?;
    let result = if matches { sas.confirm().await } else { sas.mismatch().await };
    result.map_err(error::sdk)?;
    Ok(Outcome::Done)
}

/// Cancela, se ainda em andamento, e tira a verificação da tela.
pub(crate) async fn cancel(ctx: &Ctx, session: &Session, id: &VerificationId) -> Result<Outcome> {
    let flow = session.verifications.flows.borrow_mut().remove(id.as_str());
    ctx.emit(Event::Verification(None));
    if let Some(Flow { request, sas }) = flow
        && !request.is_done()
        && !request.is_cancelled()
    {
        match sas {
            Some(sas) => sas.cancel().await.map_err(error::sdk)?,
            None => request.cancel().await.map_err(error::sdk)?,
        }
    }
    Ok(Outcome::Done)
}

pub(crate) async fn enable_recovery(session: &Session) -> Result<Outcome> {
    let recovery = session.client.encryption().recovery();
    let key = recovery.enable().await.map_err(error::unexpected)?;
    let _ = session.security_dirty.unbounded_send(());
    Ok(Outcome::RecoveryKey(Secret::new(key)))
}

pub(crate) async fn recover(session: &Session, key: Secret) -> Result<Outcome> {
    use matrix_sdk::encryption::recovery::RecoveryError;
    let encryption = session.client.encryption();
    encryption.recovery().recover(key.expose().trim()).await.map_err(|error| {
        let kind = match &error {
            RecoveryError::SecretStorage(_) => FailureKind::WrongRecoveryKey,
            _ => FailureKind::Unexpected,
        };
        Failure::new(kind, error.to_string())
    })?;
    // As conversas já abertas pedem de novo as chaves que faltavam.
    for room in session.timelines.rooms() {
        if let Err(error) = encryption.backups().download_room_keys_for_room(&room).await {
            log::warn!("chaves de {room} não baixadas: {error}");
        }
    }
    let _ = session.security_dirty.unbounded_send(());
    Ok(Outcome::Done)
}

async fn publish_security(session: Rc<Session>, mut changes: UnboundedReceiver<()>) {
    let encryption = session.client.encryption();
    let states = encryption.verification_state().fuse();
    let recovery = encryption.recovery().state_stream().fuse();
    let devices = encryption.devices_stream().await;
    let devices = match devices {
        Ok(devices) => devices.left_stream(),
        Err(error) => {
            log::warn!("sem avisos de aparelhos: {error}");
            futures_util::stream::pending().right_stream()
        }
    }
    .fuse();
    pin_mut!(states, recovery, devices);
    let mut published: Option<Security> = None;
    loop {
        let previous = published.as_ref().map(|security| Arc::clone(&security.devices));
        let security = snapshot(&session, previous.unwrap_or_else(|| [].into())).await;
        if published.as_ref() != Some(&security) {
            published = Some(security.clone());
            session.emit(Event::Security(security));
        }
        select! {
            state = states.next() => if state.is_none() { return },
            state = recovery.next() => if state.is_none() { return },
            update = devices.next() => {
                // Só interessa o que muda nesta conta.
                if let Some(update) = update
                    && !session.client.user_id().is_some_and(|me| {
                        update.new.contains_key(me) || update.changed.contains_key(me)
                    })
                {
                    continue;
                }
            }
            change = changes.next() => if change.is_none() { return },
        }
        while let Some(Some(())) = changes.next().now_or_never() {}
    }
}

async fn snapshot(session: &Session, previous: Arc<[Device]>) -> Security {
    let encryption = session.client.encryption();
    let devices = match session.client.devices().await {
        Ok(response) => {
            let mut list = Vec::with_capacity(response.devices.len());
            for device in response.devices {
                let verified = match session.client.user_id() {
                    Some(me) => encryption
                        .get_device(me, &device.device_id)
                        .await
                        .ok()
                        .flatten()
                        .is_some_and(|device| device.is_verified_with_cross_signing()),
                    None => false,
                };
                list.push(Device {
                    current: session.client.device_id() == Some(&*device.device_id),
                    id: DeviceId::new(device.device_id.as_str()),
                    name: device.display_name.unwrap_or_default().into(),
                    verified,
                    last_seen_ms: device.last_seen_ts.map(|at| i64::from(at.0)),
                });
            }
            list.sort_by(|a, b| b.current.cmp(&a.current).then_with(|| a.id.cmp(&b.id)));
            list.into()
        }
        // Sem rede a última lista continua valendo.
        Err(error) => {
            log::debug!("aparelhos indisponíveis: {error}");
            previous
        }
    };
    Security {
        this_device_verified: encryption.verification_state().get() == VerificationState::Verified,
        recovery: match encryption.recovery().state() {
            SdkRecovery::Unknown => RecoveryState::Unknown,
            SdkRecovery::Enabled => RecoveryState::Enabled,
            SdkRecovery::Disabled => RecoveryState::Disabled,
            SdkRecovery::Incomplete => RecoveryState::Incomplete,
        },
        devices,
    }
}
