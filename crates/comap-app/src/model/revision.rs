//! Revisions of a mapping

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use ts_rs::TS;

use super::Mapping;
use crate::migration::Report;

#[derive(Serialize, Deserialize, TS)]
pub struct RevisionInfo {
    pub version: i32,
    pub author: String,
    pub timestamp: String,
    pub summary: String,
}

#[derive(Serialize, TS)]
pub struct Revision {
    #[serde(flatten)]
    #[ts(flatten)]
    pub info: RevisionInfo,
    pub mapping: Mapping,
    /// What the migration of the stored data to the latest format changed
    pub migration: Report,
}

/// A revision with its mapping as stored, in the latest format
#[derive(Serialize, TS)]
pub struct RawRevision {
    #[serde(flatten)]
    #[ts(flatten)]
    pub info: RevisionInfo,
    #[ts(as = "Mapping")]
    pub mapping: Box<RawValue>,
}

#[derive(Deserialize, TS)]
pub struct SaveRevision {
    pub mapping: Mapping,
    pub summary: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_revision_json() {
        let revision = RawRevision {
            info: RevisionInfo {
                version: 3,
                author: "a".into(),
                timestamp: "t".into(),
                summary: "s".into(),
            },
            mapping: RawValue::from_string(r#"{"formatVersion":"2"}"#.into()).unwrap(),
        };
        assert_eq!(
            serde_json::to_string(&revision).unwrap(),
            r#"{"version":3,"author":"a","timestamp":"t","summary":"s","mapping":{"formatVersion":"2"}}"#
        );
    }
}
