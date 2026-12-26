//! Perfil da conta e nome dos aparelhos.

use crate::{
    actor::Ctx,
    error::{self, Result},
    media,
};
use matrix_sdk::ruma::OwnedDeviceId;
use salve_api::{DeviceId, Outcome, Upload};

pub(crate) async fn set_display_name(ctx: &Ctx, name: &str) -> Result<Outcome> {
    let session = ctx.session()?;
    let name = name.trim();
    let name = (!name.is_empty()).then_some(name);
    session.client.account().set_display_name(name).await.map_err(error::sdk)?;
    session.publish_account().await;
    Ok(Outcome::Done)
}

pub(crate) async fn set_avatar(ctx: &Ctx, avatar: Option<Upload>) -> Result<Outcome> {
    let session = ctx.session()?;
    let account = session.client.account();
    match avatar {
        Some(avatar) => {
            let url = media::upload(&session.client, &avatar).await?;
            account.set_avatar_url(Some(&url)).await.map_err(error::sdk)?;
        }
        None => account.set_avatar_url(None).await.map_err(error::sdk)?,
    }
    session.publish_account().await;
    Ok(Outcome::Done)
}

pub(crate) async fn rename_device(ctx: &Ctx, device: &DeviceId, name: &str) -> Result<Outcome> {
    let session = ctx.session()?;
    let device: OwnedDeviceId = device.as_str().into();
    session.client.rename_device(&device, name.trim()).await.map_err(error::http)?;
    let _ = session.security_dirty.unbounded_send(());
    Ok(Outcome::Done)
}
