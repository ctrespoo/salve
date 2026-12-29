//! Public Matrix profile field and separate account-local contact copy.
use crate::{
    error::{self, Result},
    session::Session,
};
use matrix_sdk::ruma::profile::{ProfileFieldName, ProfileFieldValue};
use salve_api::{Failure, FailureKind, Outcome, ProfileCover, ProfileStyle};
use serde_json::{Value, json};

pub(crate) const FIELD: &str = "io.github.ctrespoo.salve.profile";
const LOCAL: &[u8] = b"io.github.ctrespoo.salve.local-profile.v2";
const LIMIT: usize = 3072;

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
        .filter(|v| ProfileStyle::valid_text(v))
        .unwrap_or_default()
        .trim()
        .into();
    let fields = value
        .get("fields")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(ProfileStyle::MAX_FIELDS)
        .filter_map(Value::as_str)
        .filter(|v| ProfileStyle::valid_field(v))
        .map(|v| v.trim().into())
        .collect();
    ProfileStyle {
        bio,
        cover,
        avatar_gif: value.get("avatar_gif").and_then(Value::as_str).and_then(crate::profile_media::reference),
        banner: value.get("banner").and_then(Value::as_str).and_then(crate::profile_media::reference),
        fields,
        palette: value
            .get("palette")
            .and_then(|v| serde::Deserialize::deserialize(v).ok())
            .unwrap_or_default(),
        gradient: value.get("gradient").and_then(Value::as_bool).unwrap_or(false),
        decoration: value
            .get("decoration")
            .and_then(|v| serde::Deserialize::deserialize(v).ok())
            .unwrap_or_default(),
    }
}

pub(crate) fn encode(style: &ProfileStyle) -> Result<Value> {
    if !style.valid() {
        return Err(Failure::new(FailureKind::Unexpected, "Invalid profile text"));
    }
    let cover = match style.cover {
        ProfileCover::Auto => "auto",
        ProfileCover::Rooftops => "laje",
        ProfileCover::Ocean => "mar",
        ProfileCover::Forest => "mata",
        ProfileCover::Festival => "festa",
    };
    let mut data = json!({"v":2,"bio":style.bio.trim(),"cover":cover,"palette":style.palette,
        "gradient":style.gradient,"decoration":style.decoration,"fields":style.fields});
    for (key, id) in [("avatar_gif", &style.avatar_gif), ("banner", &style.banner)] {
        if let Some(id) = id {
            crate::profile_media::validate(id)?;
            data[key] = Value::String(id.as_str().to_owned());
        }
    }
    Ok(data)
}

/// Re-read before writing to keep extensions added by other clients. Never
/// copy opaque keys into a contact response or across audiences.
fn merge(previous: Option<Value>, style: &ProfileStyle) -> Result<Option<Value>> {
    let mut next = encode(style)?;
    let invalid = || Failure::new(FailureKind::ProviderUnsupported, "Unsupported profile format");
    if let Some(previous) = previous {
        let old = previous.as_object().ok_or_else(invalid)?;
        let known = encode(&parse(Some(&previous)))?;
        let values = next.as_object_mut().ok_or_else(invalid)?;
        for (key, value) in old {
            if (!values.contains_key(key) && !matches!(key.as_str(), "avatar_gif" | "banner"))
                || (key == "v" && value.as_u64().is_some_and(|v| v > 2))
                || (matches!(key.as_str(), "palette" | "decoration" | "cover")
                    && value.is_string()
                    && known.get(key) == values.get(key)
                    && known.get(key) != Some(value))
            {
                values.insert(key.to_owned(), value.clone());
            }
        }
    }
    if next == encode(&ProfileStyle::default())? {
        return Ok(None);
    }
    if serde_json::to_vec(&next).map_err(error::unexpected)?.len() > LIMIT {
        return Err(invalid());
    }
    Ok(Some(next))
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
    if !supported(session).await? {
        return Err(Failure::new(
            FailureKind::ProviderUnsupported,
            "Extended Matrix profiles are unavailable",
        ));
    }
    let account = session.client.account();
    let mut profile = account.fetch_user_profile_of(session.own_user()?).await.map_err(error::sdk)?;
    let previous = profile.data.remove(FIELD);
    let exists = previous.is_some();
    if let Some(value) = merge(previous, &style)? {
        let field = ProfileFieldValue::new(FIELD, value).map_err(error::unexpected)?;
        account.set_profile_field(field).await.map_err(error::sdk)?;
    } else if exists {
        account.delete_profile_field(ProfileFieldName::from(FIELD)).await.map_err(error::sdk)?;
    }
    Ok(Outcome::ProfileStyle(Some(style)))
}

// SDK 0.21 stores custom values as raw SQLite blobs on Windows. Protect
// them before the write. Its IndexedDB backend already encrypts these values.
fn local_bytes(value: &Value) -> Result<Vec<u8>> {
    let bytes = serde_json::to_vec(value).map_err(error::storage)?;
    #[cfg(windows)]
    let bytes = crate::secrets::DpapiSecrets::protect(&bytes).map_err(error::storage)?;
    Ok(bytes)
}

fn local_value(bytes: &[u8]) -> Result<Value> {
    #[cfg(windows)]
    let bytes = crate::secrets::DpapiSecrets::unprotect(bytes).map_err(error::storage)?;
    #[cfg(windows)]
    let bytes = bytes.as_slice();
    serde_json::from_slice(bytes).map_err(error::storage)
}

async fn stored(session: &Session) -> Result<Option<Value>> {
    let bytes = session.client.state_store().get_custom_value(LOCAL).await.map_err(error::storage)?;
    bytes.as_deref().map(local_value).transpose()
}

pub(crate) async fn local(session: &Session) -> Result<ProfileStyle> {
    Ok(parse(stored(session).await?.as_ref()))
}

pub(crate) async fn save_local(session: &Session, style: ProfileStyle) -> Result<Outcome> {
    let store = session.client.state_store();
    if let Some(value) = merge(stored(session).await?, &style)? {
        store.set_custom_value_no_read(LOCAL, local_bytes(&value)?).await.map_err(error::storage)?;
    } else {
        store.remove_custom_value(LOCAL).await.map_err(error::storage)?;
    }
    Ok(Outcome::DeviceStyle(style))
}

#[cfg(test)]
mod tests {
    use super::*;
    use salve_api::{ProfileDecoration, ProfilePalette};

    #[cfg(windows)]
    #[test]
    fn windows_local_style_uses_dpapi_and_rejects_damaged_storage() {
        let profile = json!({"bio":"device-only details"});
        let mut bytes = local_bytes(&profile).unwrap();
        let plain = b"device-only details";
        assert!(!bytes.windows(plain.len()).any(|part| part == plain));
        assert_eq!(local_value(&bytes).unwrap(), profile);
        bytes.truncate(bytes.len() / 2);
        assert!(local_value(&bytes).is_err());
        assert!(local_value(profile.to_string().as_bytes()).is_err());
    }

    #[test]
    fn legacy_fields_and_unknown_options_survive_edits() {
        for cover in ProfileCover::ALL {
            let style = ProfileStyle { cover, bio: "Café, music and 🏄".into(), ..Default::default() };
            assert_eq!(parse(Some(&encode(&style).unwrap())), style);
        }
        let previous = json!({"cover":"mata","bio":"hello","palette":"future","other":{"key":1}});
        let mut style = parse(Some(&previous));
        assert_eq!(style.cover, ProfileCover::Forest);
        assert_eq!(style.palette, ProfilePalette::Sun);
        style.bio = "changed".into();
        let value = merge(Some(previous), &style).unwrap().unwrap();
        assert_eq!(value["palette"], "future");
        assert_eq!(value["other"]["key"], 1);
        assert_eq!(value["bio"], "changed");
        assert!(encode(&style).unwrap().get("other").is_none());
        assert!(merge(Some(json!([])), &style).is_err());
    }

    #[test]
    fn deletes_only_when_every_option_is_default() {
        let style = ProfileStyle {
            decoration: ProfileDecoration::Flower,
            gradient: true,
            fields: ["Rio".into(), "🌻".into()].into(),
            ..Default::default()
        };
        let encoded = merge(None, &style).unwrap().unwrap();
        assert_eq!(parse(Some(&encoded)), style);
        assert!(merge(Some(encoded), &ProfileStyle::default()).unwrap().is_none());
        assert!(merge(Some(json!({"future":true})), &ProfileStyle::default()).unwrap().is_some());
    }

    #[test]
    fn only_valid_matrix_references_are_saved_and_removal_keeps_unknown_fields() {
        let previous = json!({"v":2,"banner":"mxc://example.org/art","avatar_gif":"https://example.org/tracker","future":true});
        let mut style = parse(Some(&previous));
        assert!(style.avatar_gif.is_none());
        assert_eq!(style.banner.as_ref().unwrap().as_str(), "mxc://example.org/art");
        assert!(merge(None, &style).unwrap().is_some());
        style.banner = None;
        let clean = merge(Some(previous), &style).unwrap().unwrap();
        assert!(clean.get("avatar_gif").is_none() && clean.get("banner").is_none());
        assert_eq!(clean["future"], true);
        style.banner = Some(salve_api::ProfileMediaId::new("file:///tmp/art"));
        assert_eq!(encode(&style).unwrap_err().kind, FailureKind::InvalidProfileImage);
    }

    #[test]
    fn rejects_long_or_multiline_bios_before_publishing() {
        let mut style = ProfileStyle { bio: "é".repeat(160).into(), ..Default::default() };
        assert!(encode(&style).is_ok());
        for invalid in
            ["🎉".repeat(161), "a\nb".into(), "\0".into(), "<b>x</b>".into(), "\u{202e}spoof".into()]
        {
            style.bio = invalid.into();
            assert!(encode(&style).is_err());
        }
        assert_eq!(
            parse(Some(&json!({"cover":"https://example.org","fields":["x".repeat(49),"<img>","extra"]}))),
            ProfileStyle::default()
        );
        assert_eq!(parse(Some(&json!({"cover":"mata","bio":"x".repeat(161)}))).cover, ProfileCover::Forest);
    }
}
