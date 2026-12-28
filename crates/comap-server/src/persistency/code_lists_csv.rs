use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use axum::{
    Json,
    extract::State,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use axum_extra::extract::Query;
use serde::Deserialize;

use super::{AppState, assert_project_role};
use crate::code_mapper::{Lookup, VersionDescendants};
use crate::internal_error;
use crate::sessions::User;
use comap_app::db::LEGACY_VERSION;
use comap_app::model::{Code, Concept, Mapping};
use comap_app::model::{MappingMeta, ProjectPermission};
use comap_shared::{CodeId, ConceptId, VocabularyId, VocabularyVersion};

type CsvWriter = csv::Writer<Vec<u8>>;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeListsCsvForm {
    #[serde(default)]
    pub filename: String,
    #[serde(default)]
    pub project: String,
    #[serde(default)]
    pub mappings: Vec<String>,
    #[serde(default)]
    pub content: String,
    /// Restrict codes to `tags`
    #[serde(default)]
    pub filter_tags: bool,
    /// An empty string matches codes with no tag
    #[serde(default)]
    pub tags: Vec<String>,
    /// Restrict codes to `coding_systems`
    #[serde(default)]
    pub filter_coding_systems: bool,
    #[serde(default)]
    pub coding_systems: Vec<String>,
    /// Restrict descendant codes of mappings that include them to
    /// `descendant_coding_systems`
    #[serde(default)]
    pub filter_descendants: bool,
    #[serde(default)]
    pub descendant_coding_systems: Vec<String>,
    /// Omit the descendants that are disabled codes of the mapping
    #[serde(default)]
    pub exclude_disabled_descendants: bool,
}

struct LoadedMapping {
    shortkey: String,
    mapping_name: String,
    system: Option<String>,
    type_: Option<String>,
    definition: Option<String>,
    version: i32,
    data: Mapping,
    // voc -> version -> code -> descendant codes, filled only for
    // content=codelist when the mapping has includeDescendants set
    descendants: HashMap<String, HashMap<VocabularyVersion, VersionDescendants>>,
}

impl LoadedMapping {
    fn variable_name(&self) -> String {
        format!(
            "{}_{}_{}",
            self.system.as_deref().unwrap_or_default(),
            self.mapping_name,
            self.type_.as_deref().unwrap_or_default()
        )
    }
}

async fn generate_csv(
    state: &AppState,
    user: &User,
    form: &CodeListsCsvForm,
) -> Result<String, StatusCode> {
    assert_project_role(&state.app, user, &form.project, ProjectPermission::Reviewer).await?;

    let mut mappings: Vec<LoadedMapping> = Vec::new();
    for raw in &form.mappings {
        let mut mapping = load_mapping(state, &form.project, raw).await?;
        if form.content == "codelist" && mapping.data.meta.include_descendants {
            let filter = filter(form.filter_descendants, &form.descendant_coding_systems);
            add_descendants(state, &mut mapping, filter).await?;
        }
        mappings.push(mapping);
    }
    mappings.sort_by(|a, b| a.mapping_name.cmp(&b.mapping_name));

    match form.content.as_str() {
        "codelist" => write_codelist(
            &mappings,
            filter(form.filter_coding_systems, &form.coding_systems),
            filter(form.filter_tags, &form.tags),
            form.exclude_disabled_descendants,
        ),
        "metadata" => write_metadata(&mappings, &state.base_url),
        "coding_systems" => write_coding_systems(&mappings),
        _ => return Err(StatusCode::BAD_REQUEST),
    }
    .map_err(internal_error)
}

fn filter(enabled: bool, values: &[String]) -> Option<&[String]> {
    if enabled { Some(values) } else { None }
}

pub async fn code_lists_csv(
    State(state): State<AppState>,
    user: User,
    Json(form): Json<CodeListsCsvForm>,
) -> Result<Response, StatusCode> {
    let csv = generate_csv(&state, &user, &form).await?;
    Ok(([(header::CONTENT_TYPE, "text/csv")], csv).into_response())
}

pub async fn code_lists_csv_get(
    State(state): State<AppState>,
    user: User,
    Query(form): Query<CodeListsCsvForm>,
) -> Result<Response, StatusCode> {
    let csv = generate_csv(&state, &user, &form).await?;
    let suffix = match form.content.as_str() {
        "metadata" => " - meta",
        "coding_systems" => " - coding systems",
        _ => "",
    };
    let disposition = format!("attachment; filename=\"{}{}.csv\"", form.filename, suffix);
    Ok((
        [
            (header::CONTENT_TYPE, "text/csv".to_string()),
            (header::CONTENT_DISPOSITION, disposition),
        ],
        csv,
    )
        .into_response())
}

async fn add_descendants(
    state: &AppState,
    mapping: &mut LoadedMapping,
    coding_systems: Option<&[String]>,
) -> Result<(), StatusCode> {
    let mut codes_conn = state.codes.acquire().await.map_err(internal_error)?;
    let mut lookup = Lookup::new(&mut codes_conn);
    for (voc, vocabulary) in mapping.data.vocabularies.iter() {
        if let Some(coding_systems) = coding_systems
            && !coding_systems.iter().any(|c| c == voc.as_str())
        {
            continue;
        }
        let Some(voc_codes) = mapping.data.codes.get(voc) else {
            continue;
        };
        let codes: HashMap<VocabularyVersion, Vec<String>> = vocabulary
            .version_ids()
            .into_iter()
            .map(|x| {
                let codes = voc_codes
                    .iter()
                    .filter(|(_, code)| code.state_at(&x).is_some_and(|m| m.enabled))
                    .map(|(id, _)| id.to_string())
                    .collect();
                (x, codes)
            })
            .collect();
        let descendants = lookup
            .descendants(&VocabularyId(voc.to_string()), &codes)
            .await
            .map_err(internal_error)?;
        mapping
            .descendants
            .insert(voc.to_string(), descendants.into_iter().collect());
    }
    Ok(())
}

async fn load_mapping(
    state: &AppState,
    project: &str,
    raw_config: &str,
) -> Result<LoadedMapping, StatusCode> {
    let (shortkey, version_opt) = parse_mapping_config(raw_config)?;

    let info = state
        .app
        .case_definition_info(&shortkey, project)
        .await
        .map_err(internal_error)?
        .ok_or(StatusCode::NOT_FOUND)?;

    let revision = match version_opt {
        Some(v) => state.app.revision(&shortkey, v).await,
        None => state.app.latest_revision(&shortkey).await,
    }
    .map_err(internal_error)?
    .filter(|revision| revision.info.version != LEGACY_VERSION)
    .ok_or(StatusCode::NOT_FOUND)?
    .into_latest()
    .map_err(internal_error)?;

    revision.migration.log(&shortkey);

    let meta: MappingMeta = serde_json::from_str(&info.meta_json).unwrap_or_default();

    Ok(LoadedMapping {
        shortkey,
        mapping_name: info.name,
        system: meta.system,
        type_: meta.type_,
        definition: meta.definition,
        version: revision.info.version,
        data: revision.mapping,
        descendants: HashMap::new(),
    })
}

fn parse_mapping_config(raw: &str) -> Result<(String, Option<i32>), StatusCode> {
    let mut parts = raw.splitn(2, '@');
    let shortkey = parts.next().unwrap_or(raw).to_string();
    match parts.next() {
        None => Ok((shortkey, None)),
        Some(v) => {
            let version = v.parse::<i32>().map_err(|_| StatusCode::BAD_REQUEST)?;
            Ok((shortkey, Some(version)))
        }
    }
}

type Link<'a> = (&'a ConceptId, &'a Concept, Vec<&'a VocabularyVersion>);

/// The rows of a mapping's codes of one vocabulary
struct VocabularyRows<'a> {
    mapping: &'a LoadedMapping,
    voc: &'a str,
    tags: Option<&'a [String]>,
    voc_codes: &'a BTreeMap<CodeId, Code>,
    order: Vec<VocabularyVersion>,
    /// Enabled codes of concepts or without concept
    own_codes: HashSet<(&'a str, &'a VocabularyVersion)>,
    /// The concepts of every code with the versions of the links, by concept id
    links: HashMap<&'a str, Vec<Link<'a>>>,
    /// The tag of every own code above a descendant
    ancestors: HashMap<(&'a str, &'a VocabularyVersion), BTreeMap<&'a str, &'a str>>,
    written: HashSet<(String, VocabularyVersion)>,
    exclude_disabled_descendants: bool,
}

/// The versions of a descendant with the same meaning, tag and origin, with
/// the term of the latest version
struct DescendantGroup<'a> {
    versions: Vec<VocabularyVersion>,
    meaning: i32,
    term: &'a str,
    tag: String,
    origin: String,
}

/// E.g. `multiple:exclude+narrow`, ancestors without tag are ignored
fn combined_tag(tags: BTreeSet<&str>) -> String {
    let tags: Vec<&str> = tags.into_iter().filter(|t| !t.is_empty()).collect();
    match tags.as_slice() {
        [] => String::new(),
        [tag] => tag.to_string(),
        _ => {
            let parts: BTreeSet<&str> = tags
                .iter()
                .flat_map(|t| t.strip_prefix("multiple:").unwrap_or(t).split('+'))
                .collect();
            format!(
                "multiple:{}",
                parts.into_iter().collect::<Vec<_>>().join("+")
            )
        }
    }
}

fn join_versions(versions: &[VocabularyVersion]) -> String {
    versions
        .iter()
        .map(|v| v.as_str())
        .collect::<Vec<_>>()
        .join("+")
}

impl<'a> VocabularyRows<'a> {
    fn new(
        mapping: &'a LoadedMapping,
        voc: &'a str,
        tags: Option<&'a [String]>,
        exclude_disabled_descendants: bool,
    ) -> Option<Self> {
        let voc_codes = mapping.data.codes.get(voc)?;
        let in_concepts = mapping
            .data
            .concepts
            .values()
            .flat_map(|c| c.codes.get(voc).into_iter().flatten())
            .flat_map(|(id, groups)| {
                groups
                    .iter()
                    .flat_map(|g| &g.versions)
                    .map(move |x| (id.as_str(), x))
            });
        let unassigned = mapping
            .data
            .unassigned
            .get(voc)
            .into_iter()
            .flatten()
            .flat_map(|(id, versions)| versions.iter().map(move |x| (id.as_str(), x)));
        let own_codes: HashSet<(&str, &VocabularyVersion)> = in_concepts
            .chain(unassigned)
            .filter(|(id, x)| {
                voc_codes
                    .get(*id)
                    .and_then(|c| c.state_at(x))
                    .is_some_and(|m| m.enabled)
            })
            .collect();
        let concepts: BTreeMap<_, _> = mapping.data.concepts.iter().collect();
        let mut links: HashMap<&str, Vec<_>> = HashMap::new();
        for (id, concept) in concepts {
            for (code_id, groups) in concept.codes.get(voc).into_iter().flatten() {
                let versions = groups.iter().flat_map(|g| &g.versions).collect();
                links
                    .entry(code_id.as_str())
                    .or_default()
                    .push((id, concept, versions));
            }
        }
        let mut ancestors: HashMap<_, BTreeMap<&str, &str>> = HashMap::new();
        for (x, below) in mapping.descendants.get(voc).into_iter().flatten() {
            for (code_id, descendants) in below {
                if !own_codes.contains(&(code_id.as_str(), x)) {
                    continue;
                }
                let state = voc_codes.get(code_id.as_str()).and_then(|c| c.state_at(x));
                let tag = state
                    .and_then(|m| m.tag.as_ref())
                    .map_or("", |t| t.as_str());
                for d in descendants {
                    ancestors
                        .entry((d.code.as_str(), x))
                        .or_default()
                        .insert(code_id, tag);
                }
            }
        }
        Some(VocabularyRows {
            mapping,
            voc,
            tags,
            voc_codes,
            order: mapping.data.order(voc),
            own_codes,
            links,
            ancestors,
            written: HashSet::new(),
            exclude_disabled_descendants,
        })
    }

    fn included(&self, tag: &str) -> bool {
        self.tags.is_none_or(|tags| tags.iter().any(|t| t == tag))
    }

    /// The values of the columns `concepts` and `concept_ids`, e.g.
    /// `one (C1); unassigned` and `C1`
    fn concepts(&self, code_id: &str, versions: &[VocabularyVersion]) -> (String, String) {
        let linked: Vec<(&ConceptId, &Concept)> = self
            .links
            .get(code_id)
            .into_iter()
            .flatten()
            .filter(|(_, _, linked)| linked.iter().any(|x| versions.contains(x)))
            .map(|(id, concept, _)| (*id, *concept))
            .collect();
        let mut concepts: Vec<String> = linked
            .iter()
            .map(|(id, concept)| match &concept.name {
                Some(name) => format!("{name} ({id})"),
                None => id.to_string(),
            })
            .collect();
        let unassigned = self
            .mapping
            .data
            .unassigned
            .get(self.voc)
            .and_then(|codes| codes.get(code_id));
        if unassigned.is_some_and(|u| u.iter().any(|x| versions.contains(x))) {
            concepts.push("unassigned".into());
        }
        let ids: Vec<&str> = linked.iter().map(|(id, _)| id.as_str()).collect();
        (concepts.join("; "), ids.join("+"))
    }

    /// One row per enabled meaning of the code in its own versions, unless
    /// filtered by its tag, with the term of the latest version, each followed
    /// by the rows of its descendants. A descendant has the tags and codes of
    /// all its ancestors among the own codes.
    fn write(&mut self, out: &mut CsvWriter, code_id: &str) -> csv::Result<()> {
        let Some(code) = self.voc_codes.get(code_id) else {
            return Ok(());
        };
        for (state, meaning_versions) in code.meaning_versions().filter(|(s, _)| s.enabled) {
            let versions: Vec<VocabularyVersion> = self
                .order
                .iter()
                .filter(|x| meaning_versions.contains(x))
                .filter(|x| self.own_codes.contains(&(code_id, *x)))
                .cloned()
                .collect();
            let Some(latest) = versions.first() else {
                continue;
            };
            let term = code.term_text_at(latest).unwrap_or_default();
            let tag = state.tag.as_ref().map_or("", |t| t.as_str());
            if self.included(tag) {
                let (concepts, concept_ids) = self.concepts(code_id, &versions);
                out.write_record([
                    self.mapping.definition.as_deref().unwrap_or_default(),
                    self.voc,
                    code_id,
                    term,
                    &join_versions(&versions),
                    &concepts,
                    &concept_ids,
                    tag,
                    "",
                    self.mapping.system.as_deref().unwrap_or_default(),
                    &self.mapping.mapping_name,
                    self.mapping.type_.as_deref().unwrap_or_default(),
                    &self.mapping.variable_name(),
                ])?;
            }
            self.write_descendants(out, code_id, &versions)?;
        }
        Ok(())
    }

    fn write_descendants(
        &mut self,
        out: &mut CsvWriter,
        code_id: &str,
        versions: &[VocabularyVersion],
    ) -> csv::Result<()> {
        let definition = self.mapping.definition.as_deref().unwrap_or_default();
        let system = self.mapping.system.as_deref().unwrap_or_default();
        let type_ = self.mapping.type_.as_deref().unwrap_or_default();
        let variable_name = self.mapping.variable_name();
        let mut descendants: BTreeMap<&str, Vec<DescendantGroup>> = BTreeMap::new();
        let by_version = self.mapping.descendants.get(self.voc);
        for x in versions {
            let below = by_version
                .and_then(|d| d.get(x))
                .and_then(|d| d.get(code_id));
            for d in below.into_iter().flatten() {
                let in_mapping = self
                    .voc_codes
                    .get(d.code.as_str())
                    .and_then(|c| c.state_at(x))
                    .is_some_and(|m| m.enabled || self.exclude_disabled_descendants);
                if in_mapping || self.written.contains(&(d.code.clone(), x.clone())) {
                    continue;
                }
                let ancestors = &self.ancestors[&(d.code.as_str(), x)];
                let tag = combined_tag(ancestors.values().copied().collect());
                let codes: Vec<&str> = ancestors.keys().copied().collect();
                let origin = format!("Desc: {}", codes.join("+"));
                let groups = descendants.entry(&d.code).or_default();
                match groups
                    .iter_mut()
                    .find(|g| g.meaning == d.meaning && g.tag == tag && g.origin == origin)
                {
                    Some(group) => group.versions.push(x.clone()),
                    None => groups.push(DescendantGroup {
                        versions: vec![x.clone()],
                        meaning: d.meaning,
                        term: &d.term,
                        tag,
                        origin,
                    }),
                }
            }
        }
        for (desc_id, desc_groups) in descendants {
            for desc in desc_groups {
                if self.included(&desc.tag) {
                    out.write_record([
                        definition,
                        self.voc,
                        desc_id,
                        desc.term,
                        &join_versions(&desc.versions),
                        "-",
                        "-",
                        &desc.tag,
                        &desc.origin,
                        system,
                        &self.mapping.mapping_name,
                        type_,
                        &variable_name,
                    ])?;
                }
                for version in desc.versions {
                    self.written.insert((desc_id.to_string(), version));
                }
            }
        }
        Ok(())
    }
}

fn write_codelist(
    mappings: &[LoadedMapping],
    coding_systems: Option<&[String]>,
    tags: Option<&[String]>,
    exclude_disabled_descendants: bool,
) -> anyhow::Result<String> {
    let mut out = csv::Writer::from_writer(Vec::new());
    out.write_record([
        "event_definition",
        "coding_system",
        "code",
        "code_name",
        "code_versions",
        "concepts",
        "concept_ids",
        "tags",
        "origin",
        "system",
        "event_abbreviation",
        "type",
        "variable_name",
    ])?;
    for m in mappings {
        let vocs: BTreeSet<&VocabularyId> = m.data.vocabularies.keys().collect();
        for voc in vocs {
            if coding_systems.is_some_and(|cs| !cs.iter().any(|c| c == voc.as_str())) {
                continue; // Filtered by coding system
            }
            let Some(mut rows) = VocabularyRows::new(m, voc, tags, exclude_disabled_descendants)
            else {
                continue;
            };
            let code_ids: BTreeSet<&str> = rows.own_codes.iter().map(|(id, _)| *id).collect();
            for code_id in code_ids {
                rows.write(&mut out, code_id)?;
            }
        }
    }
    into_string(out)
}

fn write_metadata(mappings: &[LoadedMapping], base_url: &str) -> anyhow::Result<String> {
    let mut out = csv::Writer::from_writer(Vec::new());
    out.write_record([
        "system",
        "abbreviation",
        "type",
        "definition",
        "version",
        "descendant_codes",
        "coding_systems",
        "url",
    ])?;
    for m in mappings {
        let coding_systems: String = m
            .data
            .vocabularies
            .iter()
            .map(|(voc, vocab)| format!("{voc}@{}", join_versions(&vocab.version_ids())))
            .collect::<Vec<_>>()
            .join(" ");
        let url = format!("{}/mapping/{}", base_url, m.shortkey);
        out.write_record([
            m.system.as_deref().unwrap_or(""),
            &m.mapping_name,
            m.type_.as_deref().unwrap_or(""),
            m.definition.as_deref().unwrap_or(""),
            &m.version.to_string(),
            &m.data.meta.include_descendants.to_string(),
            &coding_systems,
            &url,
        ])?;
    }
    into_string(out)
}

fn write_coding_systems(mappings: &[LoadedMapping]) -> anyhow::Result<String> {
    let mut out = csv::Writer::from_writer(Vec::new());
    out.write_record(["coding_system", "coding_system_version"])?;
    let seen: BTreeSet<(String, String)> = mappings
        .iter()
        .flat_map(|m| m.data.vocabularies.iter())
        .flat_map(|(voc, vocab)| {
            vocab
                .versions
                .iter()
                .map(|v| (voc.to_string(), v.version.to_string()))
        })
        .collect();
    for (voc, version) in &seen {
        out.write_record([voc, version])?;
    }
    into_string(out)
}

fn into_string(out: CsvWriter) -> anyhow::Result<String> {
    Ok(String::from_utf8(
        out.into_inner().map_err(|e| e.into_error())?,
    )?)
}

#[cfg(test)]
mod tests {
    use comap_app::model::{
        CodeMeaning, CodeTerm, CodeVersions, Codes, Concept, ConceptLink, ConceptLinks, Concepts,
        DataMeta, MeaningState, Tag, VersionV2, Vocabularies, Vocabulary, VocabularyOrigin,
        VocabularyVersionOrigin,
    };
    use comap_shared::ConceptId;

    use comap_codes::db::lookup::DescendantCode;

    use super::*;

    const VOC: &str = "ICD10";

    fn vv(versions: &[&str]) -> Vec<VocabularyVersion> {
        versions
            .iter()
            .map(|v| VocabularyVersion(v.to_string()))
            .collect()
    }

    fn code_links(codes: &[(&str, &[&str])]) -> CodeVersions {
        CodeVersions(BTreeMap::from([(
            VocabularyId(VOC.into()),
            codes
                .iter()
                .map(|(id, versions)| (CodeId(id.to_string()), vv(versions)))
                .collect(),
        )]))
    }

    fn code_meaning(versions: &[&str], term: &str, tag: Option<&str>) -> CodeMeaning {
        CodeMeaning {
            state: MeaningState {
                enabled: true,
                tag: tag.map(|t| Tag(t.into())),
            },
            terms: vec![CodeTerm::new(term.into(), vv(versions))],
        }
    }

    /// A code with several meanings or terms is given once per term
    /// All of one meaning
    fn mapping_code(id: &str, meanings: Vec<CodeMeaning>) -> (CodeId, Code) {
        mapping_code_keyed(id, meanings.into_iter().map(|m| (0, m)).collect())
    }

    /// The meanings with the same key are one
    fn mapping_code_keyed(id: &str, meanings: Vec<(u32, CodeMeaning)>) -> (CodeId, Code) {
        let code = Code::grouped(meanings, &vv(&["2024", "2019", "1998"]));
        (CodeId(id.into()), code)
    }

    fn simple_code(id: &str, versions: &[&str], tag: Option<&str>) -> (CodeId, Code) {
        mapping_code(id, vec![code_meaning(versions, &format!("term {id}"), tag)])
    }

    fn loaded_mapping(
        versions: &[&str],
        concept: CodeVersions,
        unassigned: CodeVersions,
        codes: Vec<(CodeId, Code)>,
        descendants: &[(&str, &[&str])],
    ) -> LoadedMapping {
        let versions = versions
            .iter()
            .map(|v| VocabularyVersionOrigin {
                version: VocabularyVersion(v.to_string()),
                origin: VocabularyOrigin::NonUmls { revision: 1 },
            })
            .collect();
        let data = Mapping {
            format_version: VersionV2::V2,
            meta: DataMeta {
                allowed_tags: vec![],
                ignore_term_types: vec![],
                ignore_semantic_types: vec![],
                include_descendants: true,
            },
            vocabularies: Vocabularies(BTreeMap::from([(
                VocabularyId(VOC.into()),
                Vocabulary {
                    description: None,
                    custom: false,
                    versions,
                },
            )])),
            codes: Codes(BTreeMap::from([(
                VocabularyId(VOC.into()),
                codes.into_iter().collect(),
            )])),
            concepts: Concepts(BTreeMap::from([(
                ConceptId("C1".into()),
                Concept {
                    name: Some("one".into()),
                    codes: ConceptLinks(
                        concept
                            .0
                            .into_iter()
                            .map(|(voc_id, codes)| {
                                let codes = codes
                                    .into_iter()
                                    .map(|(code_id, versions)| {
                                        let link = ConceptLink {
                                            versions,
                                            term: None,
                                            term_type: None,
                                            retired: false,
                                        };
                                        (code_id, vec![link])
                                    })
                                    .collect();
                                (voc_id, codes)
                            })
                            .collect(),
                    ),
                },
            )])),
            unassigned,
        };
        data.check().unwrap();
        let descendants: VersionDescendants = descendants
            .iter()
            .map(|(code, descs)| {
                let descs = descs
                    .iter()
                    .map(|d| DescendantCode {
                        code: d.to_string(),
                        term: format!("term {d}"),
                        meaning: 0,
                        status: comap_codes::CodeStatus::Active,
                        term_type: None,
                    })
                    .collect();
                (code.to_string(), descs)
            })
            .collect();
        let descendants = HashMap::from([(VocabularyVersion("2024".into()), descendants)]);
        LoadedMapping {
            shortkey: "m".into(),
            mapping_name: "M".into(),
            system: None,
            type_: None,
            definition: None,
            version: 1,
            data,
            descendants: HashMap::from([(VOC.into(), descendants)]),
        }
    }

    /// C1 has A00 (tag narrow), A01 and A01.1 are without concept (tag possible)
    fn loaded(descendants: &[(&str, &[&str])]) -> LoadedMapping {
        loaded_mapping(
            &["2024"],
            code_links(&[("A00", &["2024"])]),
            code_links(&[("A01", &["2024"]), ("A01.1", &["2024"])]),
            vec![
                simple_code("A00", &["2024"], Some("narrow")),
                simple_code("A01", &["2024"], Some("possible")),
                simple_code("A01.1", &["2024"], Some("possible")),
            ],
            descendants,
        )
    }

    fn rows(csv: &str) -> Vec<Vec<String>> {
        csv::Reader::from_reader(csv.as_bytes())
            .records()
            .map(|r| r.unwrap().iter().map(String::from).collect())
            .collect()
    }

    fn code_rows<'a>(rows: &'a [Vec<String>], code: &str) -> Vec<&'a [String]> {
        rows.iter()
            .filter(|r| r[2] == code)
            .map(|r| r.as_slice())
            .collect()
    }

    fn row<'a>(rows: &'a [Vec<String>], code: &str) -> &'a [String] {
        let matching = code_rows(rows, code);
        assert_eq!(matching.len(), 1, "{code}: {rows:?}");
        matching[0]
    }

    #[test]
    fn without_concept() {
        let csv = write_codelist(&[loaded(&[])], None, None, false).unwrap();
        let rows = rows(&csv);
        assert_eq!(rows.len(), 3);
        assert_eq!(
            row(&rows, "A00")[4..8],
            ["2024", "one (C1)", "C1", "narrow"]
        );
        assert_eq!(row(&rows, "A01")[5..9], ["unassigned", "", "possible", ""]);

        let csv = write_codelist(&[loaded(&[])], None, Some(&["narrow".into()]), false).unwrap();
        assert_eq!(rows_codes(&csv), ["A00"]);
    }

    #[test]
    fn without_concept_below_concept_code() {
        let csv =
            write_codelist(&[loaded(&[("A00", &["A01", "A00.1"])])], None, None, false).unwrap();
        let rows = rows(&csv);
        assert_eq!(row(&rows, "A01")[5..9], ["unassigned", "", "possible", ""]);
        assert_eq!(row(&rows, "A00.1")[7..9], ["narrow", "Desc: A00"]);
    }

    #[test]
    fn descendants_of_without_concept() {
        let csv = write_codelist(
            &[loaded(&[("A01", &["A01.1", "A01.2"])])],
            None,
            None,
            false,
        )
        .unwrap();
        let rows = rows(&csv);
        assert_eq!(row(&rows, "A01.1")[8], "");
        assert_eq!(
            row(&rows, "A01.2")[5..9],
            ["-", "-", "possible", "Desc: A01"]
        );
    }

    #[test]
    fn descendant_of_several_codes() {
        let m = || loaded(&[("A00", &["A02"]), ("A01", &["A02", "A03"])]);
        let csv = write_codelist(&[m()], None, None, false).unwrap();
        let rows = rows(&csv);
        assert_eq!(
            row(&rows, "A02")[7..9],
            ["multiple:narrow+possible", "Desc: A00+A01"]
        );
        assert_eq!(row(&rows, "A03")[7..9], ["possible", "Desc: A01"]);

        let csv = write_codelist(&[m()], None, Some(&["narrow".into()]), false).unwrap();
        assert_eq!(rows_codes(&csv), ["A00"]);
        let csv = write_codelist(
            &[m()],
            None,
            Some(&["multiple:narrow+possible".into()]),
            false,
        )
        .unwrap();
        assert_eq!(rows_codes(&csv), ["A02"]);
    }

    #[test]
    fn combined_tags() {
        let tag = |tags: &[&'static str]| combined_tag(tags.iter().copied().collect());
        assert_eq!(tag(&["", ""]), "");
        assert_eq!(tag(&["", "narrow"]), "narrow");
        assert_eq!(tag(&["multiple:narrow+exclude"]), "multiple:narrow+exclude");
        assert_eq!(
            tag(&["multiple:narrow+exclude", "narrow", "possible"]),
            "multiple:exclude+narrow+possible"
        );
    }

    /// A00 has one term, B00 two, H54 is linked in 1998 only and has another
    /// meaning in 2019, A01 is in C1 in 2019 and without concept in 1998
    fn versioned() -> LoadedMapping {
        loaded_mapping(
            &["2019", "1998"],
            code_links(&[
                ("A00", &["2019", "1998"]),
                ("B00", &["2019", "1998"]),
                ("H54", &["1998"]),
                ("A01", &["2019"]),
            ]),
            code_links(&[("H54", &["2019"]), ("A01", &["1998"])]),
            vec![
                simple_code("A00", &["2019", "1998"], None),
                mapping_code(
                    "B00",
                    vec![
                        code_meaning(&["2019"], "new", None),
                        code_meaning(&["1998"], "old", None),
                    ],
                ),
                mapping_code_keyed(
                    "H54",
                    vec![
                        (1, code_meaning(&["2019"], "impairment", Some("narrow"))),
                        (0, code_meaning(&["1998"], "blindness", None)),
                    ],
                ),
                simple_code("A01", &["2019", "1998"], None),
            ],
            &[],
        )
    }

    #[test]
    fn versions() {
        let csv = write_codelist(&[versioned()], None, None, false).unwrap();
        let rows = rows(&csv);
        assert_eq!(
            row(&rows, "A00")[3..6],
            ["term A00", "2019+1998", "one (C1)"]
        );
        assert_eq!(row(&rows, "B00")[3..6], ["new", "2019+1998", "one (C1)"]);
        assert_eq!(
            code_rows(&rows, "H54")
                .iter()
                .map(|r| [&r[3..6], &r[7..8]].concat())
                .collect::<Vec<_>>(),
            [
                ["impairment", "2019", "unassigned", "narrow"],
                ["blindness", "1998", "one (C1)", ""],
            ]
        );
        assert_eq!(
            row(&rows, "A01")[4..7],
            ["2019+1998", "one (C1); unassigned", "C1"]
        );
    }

    fn below(descs: &[(&str, &str, i32)]) -> VersionDescendants {
        let descs = descs
            .iter()
            .map(|(code, term, meaning)| DescendantCode {
                code: code.to_string(),
                term: term.to_string(),
                meaning: *meaning,
                status: comap_codes::CodeStatus::Active,
                term_type: None,
            })
            .collect();
        HashMap::from([("A00".to_string(), descs)])
    }

    #[test]
    fn descendants_in_the_versions_below_the_code() {
        let mut mapping = versioned();
        mapping.descendants = HashMap::from([(
            VOC.into(),
            HashMap::from([
                (
                    VocabularyVersion("2019".into()),
                    below(&[("A00.1", "a", 0), ("A00.2", "b", 0)]),
                ),
                (
                    VocabularyVersion("1998".into()),
                    below(&[("A00.1", "a", 0)]),
                ),
            ]),
        )]);
        let csv = write_codelist(&[mapping], None, None, false).unwrap();
        let rows = rows(&csv);
        assert_eq!(row(&rows, "A00.1")[4], "2019+1998");
        assert_eq!(row(&rows, "A00.2")[4], "2019");
    }

    /// A00.1 changed its term, A00.2 its meaning, A00.3 is disabled in 2019,
    /// which omits it there only when disabled descendants are excluded
    #[test]
    fn descendants_by_meaning() {
        let mut mapping = versioned();
        let (id, code) = mapping_code(
            "A00.3",
            vec![CodeMeaning {
                state: MeaningState {
                    enabled: false,
                    tag: None,
                },
                ..code_meaning(&["2019"], "c", None)
            }],
        );
        mapping.data.codes.0.get_mut(VOC).unwrap().insert(id, code);
        mapping.descendants = HashMap::from([(
            VOC.into(),
            HashMap::from([
                (
                    VocabularyVersion("2019".into()),
                    below(&[("A00.1", "new", 0), ("A00.2", "b", 1), ("A00.3", "c", 0)]),
                ),
                (
                    VocabularyVersion("1998".into()),
                    below(&[("A00.1", "old", 0), ("A00.2", "b", 0), ("A00.3", "c", 0)]),
                ),
            ]),
        )]);
        let mappings = [mapping];
        let versions = |exclude_disabled: bool, code: &str| {
            let csv = write_codelist(&mappings, None, None, exclude_disabled).unwrap();
            code_rows(&rows(&csv), code)
                .iter()
                .map(|r| r[3..5].to_vec())
                .collect::<Vec<_>>()
        };
        assert_eq!(versions(false, "A00.1"), [["new", "2019+1998"]]);
        assert_eq!(versions(false, "A00.2"), [["b", "2019"], ["b", "1998"]]);
        assert_eq!(versions(false, "A00.3"), [["c", "2019+1998"]]);
        assert_eq!(versions(true, "A00.3"), [["c", "1998"]]);
    }

    #[test]
    fn terms_with_special_characters() {
        let terms = ["line\nbreak", "carriage\r\nreturn", "a, \"quoted\" term"];
        let mut mapping = versioned();
        mapping.descendants = HashMap::from([(
            VOC.into(),
            HashMap::from([(
                VocabularyVersion("2019".into()),
                below(&[
                    ("A00.1", terms[0], 0),
                    ("A00.2", terms[1], 0),
                    ("A00.3", terms[2], 0),
                ]),
            )]),
        )]);
        let csv = write_codelist(&[mapping], None, None, false).unwrap();
        assert!(csv.contains("\"line\nbreak\""), "{csv}");
        let rows = rows(&csv);
        assert!(rows.iter().all(|r| r.len() == 13), "{rows:?}");
        for (code, term) in ["A00.1", "A00.2", "A00.3"].into_iter().zip(terms) {
            assert_eq!(row(&rows, code)[3], term);
        }
    }

    #[test]
    fn coding_systems() {
        let csv = write_coding_systems(&[versioned()]).unwrap();
        assert_eq!(
            csv,
            "coding_system,coding_system_version\nICD10,1998\nICD10,2019\n"
        );
        let csv = write_metadata(&[versioned()], "http://x").unwrap();
        assert!(csv.contains(",ICD10@2019+1998,"), "{csv}");
    }

    fn rows_codes(csv: &str) -> Vec<String> {
        rows(csv).into_iter().map(|r| r[2].clone()).collect()
    }
}
