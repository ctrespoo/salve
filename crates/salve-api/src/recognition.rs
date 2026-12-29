//! Recognition is meaningful only in the issuing Matrix Space.
use crate::{EventId, RoomId, UserId};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommunityMember {
    pub space: RoomId,
    pub user: UserId,
}

/// A short community label. Keep the exact issuing Space ID available in details.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommunityTag(Arc<str>);

impl CommunityTag {
    /// Accept two to six ASCII letters or digits. Store the canonical uppercase form.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        ((2..=6).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_alphanumeric()))
            .then(|| Self(text.to_ascii_uppercase().into()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Catalog entries never grant Matrix permissions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommunityBadge {
    Mentor,
    Artist,
    Organizer,
    Custom(BadgeId),
}

impl CommunityBadge {
    pub const ALL: [Self; 3] = [Self::Mentor, Self::Artist, Self::Organizer];

    pub fn valid_list(values: &[Self]) -> bool {
        values.len() <= Self::ALL.len() + BadgeDesign::LIMIT
            && values.iter().enumerate().all(|(i, badge)| !values[..i].contains(badge))
    }
}

/// A stable, randomly generated ID. Names can change or be reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BadgeId(pub [u8; 16]);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BadgeColor {
    #[default]
    Gold,
    Coral,
    Pink,
    Violet,
    Blue,
    Green,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BadgeDesign {
    pub name: String,
    pub description: String,
    pub color: BadgeColor,
}

impl BadgeDesign {
    // Bound the size of the shared state event, including UTF-8 and MXC references.
    pub const LIMIT: usize = 24;
    pub const MAX_IMAGE_BYTES: usize = 4 * 1024 * 1024;
    pub const NAME: usize = 24;
    pub const DESCRIPTION: usize = 96;

    pub fn valid(&self) -> bool {
        [(&self.name, Self::NAME), (&self.description, Self::DESCRIPTION)].into_iter().all(|(s, limit)| {
            !s.is_empty() && s.trim() == s && crate::ProfileStyle::valid_text(s) && s.chars().count() <= limit
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomBadge {
    pub id: BadgeId,
    pub design: BadgeDesign,
    pub image: Option<crate::MediaId>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum BadgeImage {
    Keep,
    Remove,
    Replace(crate::Upload),
}

#[derive(Clone, Debug, PartialEq)]
pub enum CatalogChange {
    Save { id: Option<BadgeId>, design: BadgeDesign, image: BadgeImage },
    Delete(BadgeId),
}

/// The homeserver and the core both recheck authorization on writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecognitionAccess {
    View,
    Configure,
    Manage { identity: bool, badges: bool },
}

/// Bind edits to the exact state reviewed in the open card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recognition {
    pub access: RecognitionAccess,
    pub tag: Option<CommunityTag>,
    pub badges: Arc<[CommunityBadge]>,
    pub catalog: Arc<[CustomBadge]>,
    pub catalog_event: Option<EventId>,
    pub catalog_unverified: bool,
    pub policy: EventId,
    pub identity: Option<EventId>,
    pub assignment: Option<EventId>,
    pub membership: Option<EventId>,
}

impl Recognition {
    pub fn custom(&self, id: BadgeId) -> Option<&CustomBadge> {
        self.catalog.iter().find(|item| item.id == id)
    }

    pub fn available(&self, badge: CommunityBadge) -> bool {
        match badge {
            CommunityBadge::Custom(id) => self.custom(id).is_some(),
            CommunityBadge::Artist | CommunityBadge::Mentor | CommunityBadge::Organizer => true,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum RecognitionChange {
    /// Only after explicit admin confirmation. Only these two event thresholds may increase.
    RestrictToAdmins,
    SetTag(Option<CommunityTag>),
    SetBadges(Arc<[CommunityBadge]>),
    ResetCatalog,
    Catalog(Arc<CatalogChange>),
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepts_only_short_safe_tags_and_distinct_catalog_entries() {
        assert_eq!(CommunityTag::parse(" Rio2 ").unwrap().as_str(), "RIO2");
        for bad in ["", "x", "ABCDEFG", "ADM\nIN", "@USER", "<tag>", "ΑDMIN", "IO.GIT", "A B"] {
            assert!(CommunityTag::parse(bad).is_none());
        }
        assert!(CommunityBadge::valid_list(&CommunityBadge::ALL));
        assert!(!CommunityBadge::valid_list(&[CommunityBadge::Mentor; 2]));
    }
}
