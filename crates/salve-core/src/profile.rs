//! Optional public profile decorations. Only ship a short text and a known cover ID.
//! An unrelated client or an older homeserver must still be able to display the profile.

use crate::{
    error::{self, Result},
    session::Session,
};
use matrix_sdk::ruma::profile::{ProfileFieldName, ProfileFieldValue};
use salve_api::{Failure, FailureKind, Outcome, ProfileCover, ProfileStyle};
use serde_json::{Value, json};

pub(crate) const FIELD: &str = "io.github.ctrespoo.salve.profile";

async fn supported(session: &Session) -> Result<bool> {
    let capability =
        session.client.homeserver_capabilities().extended_profile_fields().await.map_err(error::sdk)?;
    Ok(capability.can_set_field(&ProfileFieldName::from(FIELD)))
}

pub(crate) fn parse(value: Option<&Value>) -> ProfileStyle {
    let Some(value) = value else { return ProfileStyle::default() };
    let cover = match value.get("cover").and_then(Value::as_str) {
        Some("laje") => ProfileCover::Rooftops,
        Some("mar") => ProfileCover::Ocean,
        Some("mata") => ProfileCover::Forest,
        Some("festa") => ProfileCover::Festival,
        _ => ProfileCover::Auto,
    };
    let bio = value
        .get("bio")
        .and_then(Value::as_str)
        .filter(|v| ProfileStyle::valid_bio(v))
        .unwrap_or_default()
        .trim()
        .into();
    ProfileStyle { bio, cover }
}

fn encode(style: &ProfileStyle) -> Result<Value> {
    if !ProfileStyle::valid_bio(&style.bio) {
        return Err(Failure::new(FailureKind::Unexpected, "Invalid profile bio"));
    }
    let cover = match style.cover {
        ProfileCover::Auto => "auto",
        ProfileCover::Rooftops => "laje",
        ProfileCover::Ocean => "mar",
        ProfileCover::Forest => "mata",
        ProfileCover::Festival => "festa",
    };
    Ok(json!({ "bio": style.bio.trim(), "cover": cover }))
}

pub(crate) async fn load(session: &Session) -> Result<Outcome> {
    if !supported(session).await? {
        return Ok(Outcome::ProfileStyle(None));
    }
    let profile =
        session.client.account().fetch_user_profile_of(session.own_user()?).await.map_err(error::sdk)?;
    Ok(Outcome::ProfileStyle(Some(parse(profile.get(FIELD)))))
}

pub(crate) async fn save(session: &Session, style: ProfileStyle) -> Result<Outcome> {
    let value = encode(&style)?;
    if !supported(session).await? {
        return Err(Failure::new(
            FailureKind::ProviderUnsupported,
            "Extended Matrix profiles are unavailable",
        ));
    }
    let account = session.client.account();
    if style.cover == ProfileCover::Auto && style.bio.trim().is_empty() {
        account.delete_profile_field(ProfileFieldName::from(FIELD)).await.map_err(error::sdk)?;
    } else {
        let field = ProfileFieldValue::new(FIELD, value)
            .map_err(|e| Failure::new(FailureKind::Unexpected, e.to_string()))?;
        account.set_profile_field(field).await.map_err(error::sdk)?;
    }
    Ok(Outcome::ProfileStyle(Some(style)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_a_known_cover_and_plain_text_or_falls_back() {
        for cover in ProfileCover::ALL {
            let style = ProfileStyle { cover, bio: "Café, music and 🏄".into() };
            let value = encode(&style).unwrap();
            assert_eq!(parse(Some(&value)), style);
        }
        assert_eq!(parse(None), ProfileStyle::default());
        assert_eq!(parse(Some(&json!(["hello"]))), ProfileStyle::default());
        assert_eq!(
            parse(Some(&json!({"cover":"https://example.org/track", "bio":"\u{202e}spoof"}))),
            ProfileStyle::default()
        );
        assert_eq!(parse(Some(&json!({"cover":"mata", "bio":"x".repeat(161)}))).cover, ProfileCover::Forest);
    }

    #[test]
    fn rejects_long_or_multiline_bios_before_publishing() {
        let mut style = ProfileStyle { cover: ProfileCover::Auto, bio: "é".repeat(160).into() };
        assert!(encode(&style).is_ok());
        for invalid in ["🎉".repeat(161), "a\nb".into(), "\0".into()] {
            style.bio = invalid.into();
            assert!(encode(&style).is_err());
        }
    }
}
