//! Definitions share the existing admin-only badges policy. Changing a design
//! never rewrites members' grants. Deletion leaves old IDs unresolvable.
use super::*;
use crate::{media, profile_media};
use salve_api::{BadgeDesign, BadgeId, BadgeImage, CatalogChange, CustomBadge, Upload};
use serde::Serialize;
use std::io::Cursor;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Catalog {
    v: u8,
    policy: OwnedEventId,
    items: Vec<Item>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Item {
    id: BadgeId,
    design: BadgeDesign,
    #[serde(skip_serializing_if = "Option::is_none")]
    image: Option<String>,
}

impl Catalog {
    fn read(event: &Record, levels: &RoomPowerLevels, power: &Record) -> Result<Self> {
        if !issuer(levels, BADGES, &event.sender) {
            return Err(denied());
        }
        let catalog = Self::deserialize(&event.content).map_err(|_| denied())?;
        if catalog.v != 1 || catalog.policy != power.event_id {
            return Err(denied());
        }
        catalog.validate()?;
        Ok(catalog)
    }

    fn validate(&self) -> Result<()> {
        if self.items.len() > BadgeDesign::LIMIT {
            return Err(denied());
        }
        let mut names = std::collections::HashSet::with_capacity(self.items.len());
        for (index, item) in self.items.iter().enumerate() {
            if !item.design.valid()
                || item.image.as_deref().is_some_and(|uri| profile_media::valid_mxc(uri).is_none())
                || !names.insert(item.design.name.to_lowercase())
                || self.items[..index].iter().any(|other| item.id == other.id)
            {
                return Err(denied());
            }
        }
        Ok(())
    }

    fn apply(&mut self, change: &CatalogChange) -> Result<Option<usize>> {
        let index = |id| self.items.iter().position(|item| item.id == id).ok_or_else(changed);
        let upload = match change {
            CatalogChange::Delete(id) => {
                self.items.remove(index(*id)?);
                None
            }
            CatalogChange::Save { id, design, image } => {
                let i = match id {
                    Some(id) => {
                        let i = index(*id)?;
                        self.items[i].design.clone_from(design);
                        i
                    }
                    None => {
                        let mut bytes = [0; 16];
                        getrandom::fill(&mut bytes).map_err(error::unexpected)?;
                        self.items.push(Item { id: BadgeId(bytes), design: design.clone(), image: None });
                        self.items.len() - 1
                    }
                };
                match image {
                    BadgeImage::Remove => {
                        self.items[i].image = None;
                        None
                    }
                    BadgeImage::Keep => None,
                    BadgeImage::Replace(_) => Some(i),
                }
            }
        };
        self.validate()?;
        Ok(upload)
    }
}

pub(super) async fn load(
    session: &Session,
    room: &Room,
    event: &Record,
    levels: &RoomPowerLevels,
    power: &Record,
) -> Result<Arc<[CustomBadge]>> {
    let catalog = Catalog::read(event, levels, power)?;
    if event.sender != session.own_user()? {
        joined(room, &event.sender).await?;
    }
    Ok(catalog
        .items
        .into_iter()
        .map(|item| CustomBadge {
            id: item.id,
            design: item.design,
            image: session.avatar_id(item.image.as_deref().and_then(profile_media::valid_mxc)),
        })
        .collect())
}

fn png(bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.len() > 256 * 1024 || image::guess_format(bytes).ok()? != image::ImageFormat::Png {
        return None;
    }
    let image = media::decode(bytes, 192 * 192)?;
    if image.width() != image.height() {
        return None;
    }
    let mut output = Cursor::new(Vec::new());
    image.write_to(&mut output, image::ImageFormat::Png).ok()?;
    Some(output.into_inner())
}

async fn upload(session: &Session, file: &Upload) -> Result<String> {
    let bytes = Arc::clone(&file.bytes);
    #[cfg(not(target_family = "wasm"))]
    let data = tokio::task::spawn_blocking(move || png(&bytes)).await.map_err(error::unexpected)?;
    #[cfg(target_family = "wasm")]
    let data = png(&bytes);
    let data = data.ok_or_else(|| Failure::new(FailureKind::InvalidProfileImage, "Invalid badge image"))?;
    media::check_size(&session.client, data.len()).await?;
    let response = session.client.media().upload(&mime::IMAGE_PNG, data, None).await.map_err(error::sdk)?;
    Ok(response.content_uri.to_string())
}

pub(super) async fn update(
    session: &Session,
    room: &Room,
    user: &UserId,
    current: &Recognition,
    change: &CatalogChange,
    levels: &RoomPowerLevels,
    power: &Record,
) -> Result<Value> {
    let event = fetch(room, BADGES, CATALOG).await?;
    if event.as_ref().map(Record::id) != current.catalog_event {
        return Err(changed());
    }
    let mut catalog = match event {
        Some(event) => Catalog::read(&event, levels, power)?,
        None => Catalog { v: 1, policy: power.event_id.clone(), items: Vec::new() },
    };
    if let Some(index) = catalog.apply(change)?
        && let CatalogChange::Save { image: BadgeImage::Replace(file), .. } = change
    {
        let uri = upload(session, file).await?;
        if &inspect(session, room, user, &mut Issuers::default()).await? != current {
            return Err(changed());
        }
        catalog.items[index].image = Some(uri);
        catalog.validate()?;
    }
    if !applicable(session, room, user) {
        return Err(changed());
    }
    serde_json::to_value(catalog).map_err(error::unexpected)
}

#[cfg(test)]
mod tests {
    use super::*;
    use matrix_sdk::ruma::event_id;
    use salve_api::BadgeColor;

    fn entry(n: u8) -> Item {
        Item {
            id: BadgeId([n; 16]),
            design: BadgeDesign {
                name: format!("Club {n}"),
                description: "A contribution".into(),
                color: BadgeColor::Green,
            },
            image: Some("mxc://example.org/valid-image".into()),
        }
    }

    fn catalog() -> Catalog {
        Catalog { v: 1, policy: event_id!("$policy").to_owned(), items: vec![entry(1), entry(2)] }
    }

    #[test]
    fn reject_forged_images_duplicate_ids_and_ambiguous_names() {
        let mut list = catalog();
        list.validate().unwrap();
        for url in ["https://example.org/a", "mxc://example.org/../file", "mxc://example.org/a?b"] {
            list.items[0].image = Some(url.to_owned());
            assert!(list.validate().is_err());
        }
        list.items[0].image = None;
        list.items[0].design.name = "CLUB 2".into();
        assert!(list.validate().is_err());
        list.items[0].design.name = "Club 1".into();
        list.items[0].id = list.items[1].id;
        assert!(list.validate().is_err());
        list.items[0] = entry(1);
        list.items[0].design.description = "<script>".into();
        assert!(list.validate().is_err());
    }

    #[test]
    fn catalog_capacity_and_removal_do_not_reuse_old_ids() {
        let mut list = catalog();
        list.items = (0..BadgeDesign::LIMIT as u8).map(entry).collect();
        list.validate().unwrap();
        list.items.push(entry(99));
        assert!(list.validate().is_err());
        list.items.pop();
        let removed = list.items[0].id;
        list.apply(&CatalogChange::Delete(removed)).unwrap();
        assert!(list.apply(&CatalogChange::Delete(removed)).is_err());
        list.apply(&CatalogChange::Save { id: None, design: entry(0).design, image: BadgeImage::Keep })
            .unwrap();
        assert!(list.items.iter().all(|item| item.id != removed));
        assert!(png(b"not a picture").is_none());
        assert!(png(&vec![0; 256 * 1024 + 1]).is_none());
    }
}
