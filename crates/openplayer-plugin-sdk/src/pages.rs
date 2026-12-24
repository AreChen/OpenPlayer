//! Native page windows. Layout and IDs are portable. The host owns rendering,
//! navigation history and the mapping of image IDs to authorized resources.
use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::manifest::{human_text, identifier};

pub const MAX_PAGE_ITEMS: u16 = 256;

/// JSON in a successful ListMedia completion. IDs refer to items within the
/// authorized folder and are resolved by the host, never interpreted as paths.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct MediaList {
    pub items: Vec<MediaListItem>,
    pub total: u32,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MediaListItem {
    pub id: String,
    pub name: String,
    pub position_ms: u64,
    pub duration_ms: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PageRequest {
    pub page: String,
    /// Zero-based index of the first item in the requested window.
    pub offset: u32,
    pub limit: u16,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum PageLayout {
    List {},
    Grid { columns: u8 },
    Posters { density: PosterDensity },
    Landscape { density: PosterDensity },
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum PosterDensity {
    Comfortable,
    #[default]
    Standard,
    Compact,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PageItem {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
    /// Opaque image handle in this plugin's namespace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// Optional destination for a user-activated child page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    #[serde(default)]
    pub progress: u8,
    #[serde(default)]
    pub badge: String,
    #[serde(default)]
    pub play: Option<String>,
}

impl PageItem {
    // A full page allows longer descriptions than a shelf or spotlight.
    pub(crate) fn valid(&self, detail_limit: usize) -> bool {
        identifier(&self.id)
            && human_text(&self.title, 512)
            && (self.detail.is_empty() || human_text(&self.detail, detail_limit))
            && self.progress <= 100
            && (self.badge.is_empty() || human_text(&self.badge, 40))
            && [&self.image, &self.page, &self.play]
                .into_iter()
                .all(|id| id.as_deref().is_none_or(identifier))
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct NativePage {
    pub page: String,
    pub title: String,
    pub layout: PageLayout,
    pub offset: u32,
    /// Total number of items available, including those outside this window.
    pub total: u32,
    pub items: Vec<PageItem>,
}

impl PageRequest {
    pub fn validate(&self) -> Result<(), String> {
        if !identifier(&self.page) || !(1..=MAX_PAGE_ITEMS).contains(&self.limit) {
            return Err("invalid page request".into());
        }
        Ok(())
    }
}

impl NativePage {
    /// A component may choose its own window on an ordinary click event.
    pub(crate) fn validate_component(&self) -> Result<(), String> {
        let limit = u16::try_from(self.items.len())
            .map_err(|_| "too many page items")?
            .max(1);
        self.validate(&PageRequest {
            page: self.page.clone(),
            offset: self.offset,
            limit,
        })
    }

    /// Validate against the exact window dispatched to the plugin. An offset
    /// past the end after a collection shrinks returns an empty window.
    pub fn validate(&self, request: &PageRequest) -> Result<(), String> {
        request.validate()?;
        let count = self
            .total
            .saturating_sub(request.offset)
            .min(request.limit.into());
        if self.page != request.page
            || self.offset != request.offset
            || self.items.len() != count as usize
            || !human_text(&self.title, 256)
            || matches!(self.layout, PageLayout::Grid { columns } if !(1..=16).contains(&columns))
        {
            return Err("invalid page window or layout".into());
        }
        let mut ids = HashSet::new();
        for item in &self.items {
            if !item.valid(2048) || !ids.insert(&item.id) {
                return Err("invalid or duplicate page item".into());
            }
        }
        Ok(())
    }
}
