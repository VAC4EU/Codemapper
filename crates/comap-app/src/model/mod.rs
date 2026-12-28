pub mod mapping;
mod project;
mod revision;
mod user;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub use mapping::*;
pub use project::{ProjectInfo, ProjectPermission};
pub use revision::{RawRevision, Revision, RevisionInfo, SaveRevision};
pub use user::{User, UserRole};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MappingInfo {
    pub mapping_shortkey: String,
    pub mapping_name: String,
    pub project_name: String,
    pub status: Option<String>,
    pub meta: MappingMeta,
    pub description: String,
}

/// Descriptive meta data of a mapping, stored outside the revisions
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
pub struct MappingMeta {
    pub system: Option<String>,
    #[serde(rename = "type")]
    pub type_: Option<String>,
    pub definition: Option<String>,
    #[serde(default)]
    pub projects: Vec<String>,
}
