//! Account profile, device names and revoking another session.

use crate::{
    actor::Ctx,
    error::{self, Result},
    media,
};
use matrix_sdk::ruma::{
    OwnedDeviceId,
    api::client::uiaa::{AuthData, AuthType, MatrixUserIdentifier, Password, UserIdentifier},
};
use salve_api::{DeviceId, Failure, FailureKind, Outcome, Secret, Upload};

pub(crate) async fn set_display_name(ctx: &Ctx, name: &str) -> Result<Outcome> {
    let session = ctx.session()?;
    let name = name.trim();
    let name = (!name.is_empty()).then_some(name);
    session.client.account().set_display_name(name).await.map_err(error::sdk)?;
    session.refresh_account(ctx).await;
    Ok(Outcome::Done)
}

pub(crate) async fn set_avatar(ctx: &Ctx, avatar: Option<Upload>) -> Result<Outcome> {
    let session = ctx.session()?;
    let account = session.client.account();
    match avatar {
        Some(avatar) => {
            let avatar = crate::profile_media::static_avatar(avatar).await?;
            let url = media::upload(&session.client, &avatar).await?;
            account.set_avatar_url(Some(&url)).await.map_err(error::sdk)?;
        }
        None => account.set_avatar_url(None).await.map_err(error::sdk)?,
    }
    session.refresh_account(ctx).await;
    Ok(Outcome::Done)
}

pub(crate) async fn rename_device(ctx: &Ctx, device: &DeviceId, name: &str) -> Result<Outcome> {
    let session = ctx.session()?;
    let device: OwnedDeviceId = device.as_str().into();
    session.client.rename_device(&device, name.trim()).await.map_err(error::http)?;
    let _ = session.security_dirty.unbounded_send(());
    Ok(Outcome::Done)
}

/// A challenge never crosses accounts or leaves the core. It contains the
/// server's session handle, never the user's password.
pub(crate) struct DeviceChallenge {
    device: DeviceId,
    session: Option<String>,
}

pub(crate) async fn sign_out_device(
    ctx: &Ctx,
    device: &DeviceId,
    password: Option<&Secret>,
) -> Result<Outcome> {
    let session = ctx.session()?;
    if !session.password_login() {
        return Err(Failure::new(FailureKind::ManageAtProvider, "Provider-managed sessions"));
    }
    let client = &session.client;
    if device.as_str().is_empty() || client.device_id().is_none_or(|id| id.as_str() == device.as_str()) {
        return Err(Failure::new(FailureKind::PermissionDenied, "Use sign out for this device"));
    }
    let auth = match password {
        Some(secret) => {
            // Keep the challenge until the provider answers so a failed request can be retried.
            let challenge = session
                .device_challenge
                .borrow()
                .as_ref()
                .filter(|auth| &auth.device == device)
                .map(|auth| auth.session.clone())
                .ok_or_else(|| error::not_found("No matching device sign-out request"))?;
            let me = session.own_user()?;
            let mut answer = Password::new(
                UserIdentifier::Matrix(MatrixUserIdentifier::new(me.to_string())),
                secret.expose().to_owned(),
            );
            answer.session = challenge;
            Some(AuthData::Password(answer))
        }
        None => {
            session.device_challenge.take();
            let devices = client.devices().await.map_err(error::http)?;
            if !devices.devices.iter().any(|d| d.device_id.as_str() == device.as_str()) {
                let _ = session.security_dirty.unbounded_send(());
                return Err(error::not_found("Device no longer listed"));
            }
            None
        }
    };
    if session.closed.get() {
        return Err(Failure::new(FailureKind::Cancelled, "Signed out"));
    }
    let target = OwnedDeviceId::from(device.as_str());
    match client.delete_devices(&[target], auth).await {
        Ok(_) => {
            session.device_challenge.borrow_mut().take_if(|auth| &auth.device == device);
            let _ = session.security_dirty.unbounded_send(());
            Ok(Outcome::Done)
        }
        Err(error) => {
            let Some(info) = error.as_uiaa_response() else {
                // Keep provider response bodies out of reauthentication errors.
                return Err(Failure::new(error::http_kind(&error), "Device sign-out failed"));
            };
            if !info.flows.iter().any(|flow| flow.stages == [AuthType::Password]) {
                return Err(Failure::new(
                    FailureKind::ManageAtProvider,
                    "Additional authentication required",
                ));
            }
            session
                .device_challenge
                .replace(Some(DeviceChallenge { device: device.clone(), session: info.session.clone() }));
            if password.is_some() {
                return Err(Failure::new(FailureKind::WrongCredentials, "Reauthentication failed"));
            }
            Ok(Outcome::DevicePasswordRequired(device.clone()))
        }
    }
}
