use comap_app::migration::{Change, MetaField, Report};
use comap_app::model::{
    Code, CodeMeaning, CodeTerm, CodeVersions, Codes, Concept, Concepts, CustomMeaning, DataMeta,
    Mapping, MeaningState, Tag, VersionV2, Vocabularies, Vocabulary, VocabularyOrigin,
    VocabularyVersionOrigin,
};
use comap_app::model::{MappingMeta, RawRevision, Revision, RevisionInfo, SaveRevision};
use comap_app::remap::{CodeInVersions, RemapReport, VocabularyUpdate};
use comap_shared::{CodeId, ConceptId, SeriesName, VocabularyId, VocabularyVersion};
use ts_rs::TS;

use comap_codes::db::lookup::{CodeMatchGroup, MatchedCode};

use super::model::{ConceptsCodes, DatabaseCodes, ImportedCode, ServerVocabulary};
use super::remap::RemapResponse;

macro_rules! export {
    ($config:expr; $($ty:ty),* $(,)?) => {
        $(<$ty>::export_all($config).unwrap();)*
    };
}

// Run by `make export-ts`, writes to TS_RS_EXPORT_DIR
#[test]
fn export_bindings() {
    export!(
        &ts_rs::Config::from_env();
        SeriesName,
        VocabularyVersion,
        VocabularyId,
        ConceptId,
        CodeId,
        MappingMeta,
        VocabularyUpdate,
        CodeInVersions,
        RemapReport,
        RevisionInfo,
        Revision,
        RawRevision,
        SaveRevision,
        MetaField,
        Change,
        Report,
        Tag,
        Vocabularies,
        Concepts,
        Codes,
        CodeVersions,
        Mapping,
        VersionV2,
        DataMeta,
        Vocabulary,
        VocabularyVersionOrigin,
        VocabularyOrigin,
        Concept,
        Code,
        CodeMeaning,
        CustomMeaning,
        MeaningState,
        CodeTerm,
        RemapResponse,
        ImportedCode,
        ConceptsCodes,
        DatabaseCodes,
        ServerVocabulary,
        MatchedCode,
        CodeMatchGroup,
    );
}
