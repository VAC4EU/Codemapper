use std::collections::{BTreeMap, HashMap, HashSet};

use axum::extract::State;
use axum::response::Json;
use chrono::Local;
use comap_app::model::{
    Code, CodeMeaning, CodeTerm, CodeVersions, Codes, ConceptLink, ConceptLinks, Concepts,
    CustomMeaning, DEFAULT_CUSTOM_VERSION, DataMeta, Mapping, Tag, TermType, Vocabularies,
    VocabularyOrigin, VocabularyVersionOrigin, format_code_ids, mapping,
};
use comap_shared::{CodeId, ConceptId, VocabularyId, VocabularyVersion};
use serde::Serialize;

use super::AppState;
use super::lookup::Lookup;
use crate::sessions::User;
use comap_codes::db::lookup::CodeVersionCuis;

const IMPORT_AUTHOR: &str = "codemapper";

// ── response types ────────────────────────────────────────────────────────────

#[derive(Serialize, Clone, Default)]
struct ImportAction {
    user: Option<String>,
    timestamp: String,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct ImportMessage {
    id: i32,
    username: String,
    timestamp: String,
    content: String,
    is_read: bool,
}

#[derive(Serialize, Clone)]
struct ImportTopic {
    id: i32,
    heading: Option<String>,
    created: ImportAction,
    resolved: Option<ImportAction>,
    messages: Vec<ImportMessage>,
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
struct AllTopics {
    by_concept: HashMap<String, HashMap<i32, ImportTopic>>,
    by_code: HashMap<String, HashMap<String, HashMap<i32, ImportTopic>>>,
    general: HashMap<i32, ImportTopic>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ImportedMapping {
    warnings: Vec<String>,
    mapping: Mapping,
    all_topics: AllTopics,
}

#[derive(Serialize)]
pub(super) struct ImportResult {
    success: bool,
    imported: Option<ImportedMapping>,
    error: Option<String>,
}

fn ok(imported: ImportedMapping) -> ImportResult {
    ImportResult {
        success: true,
        imported: Some(imported),
        error: None,
    }
}

fn err(msg: impl Into<String>) -> ImportResult {
    ImportResult {
        success: false,
        imported: None,
        error: Some(msg.into()),
    }
}

// ── handler ───────────────────────────────────────────────────────────────────

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportCsvForm {
    #[serde(default)]
    csv_content: String,
    #[serde(default)]
    comment_columns: Vec<String>,
    #[serde(default)]
    format: Option<String>,
    #[serde(default)]
    _ignore_term_types: Vec<String>,
    #[serde(default)]
    filter_system: Option<String>,
    #[serde(default)]
    filter_event_abbreviation: Option<String>,
    #[serde(default)]
    filter_type: Option<String>,
}

pub async fn import_csv_handler(
    State(state): State<AppState>,
    _user: User,
    Json(form): Json<ImportCsvForm>,
) -> Json<ImportResult> {
    let format = form.format.as_deref().unwrap_or("");
    if !format.is_empty() && format != "csv_compat" {
        return Json(err(format!("unexpected format: {format}")));
    }
    let mut codes_conn = match state.codes.acquire().await {
        Ok(codes_conn) => codes_conn,
        Err(e) => return Json(err(crate::error_message(crate::log_error(e)))),
    };
    match do_import(&mut Lookup::new(&mut codes_conn), form).await {
        Ok(imported) => Json(ok(imported)),
        Err(e) => Json(err(crate::error_message(e))),
    }
}

// ── core logic ────────────────────────────────────────────────────────────────

/// vocabulary ID -> code ID -> T
type ByCode<T> = HashMap<String, HashMap<String, T>>;

fn entry<'a, T: Default>(m: &'a mut ByCode<T>, voc_id: &str, code_id: &str) -> &'a mut T {
    m.entry(voc_id.to_owned())
        .or_default()
        .entry(code_id.to_owned())
        .or_default()
}

async fn do_import(
    lookup: &mut Lookup<'_>,
    form: ImportCsvForm,
) -> anyhow::Result<ImportedMapping> {
    let import_date = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();

    let mut reader = csv::ReaderBuilder::new()
        .trim(csv::Trim::All)
        .from_reader(form.csv_content.as_bytes());
    let header: Vec<String> = reader.headers()?.iter().map(String::from).collect();
    let columns = Columns::new(&header, &form)?;
    let mut message_ix = 0;
    let rows = read_rows(&mut reader, &columns, &import_date, &mut message_ix)?;
    let voc_ids: Vec<VocabularyId> = rows.codes.keys().cloned().map(VocabularyId).collect();
    let db_codes = db_codes(lookup, &rows.codes).await?;
    let db_code_cuis: HashSet<String> = db_codes
        .values()
        .flat_map(HashMap::values)
        .flatten()
        .flat_map(|c| c.cuis.iter().cloned())
        .collect();
    let db_code_cuis: Vec<String> = db_code_cuis.into_iter().collect();
    let (mut concepts, mut codes) = concepts_codes(lookup, &db_code_cuis, &voc_ids).await?;
    let column_cuis: HashSet<String> = rows
        .concepts
        .values()
        .flat_map(HashMap::values)
        .flatten()
        .cloned()
        .collect();
    let column_cuis: Vec<String> = column_cuis.into_iter().collect();
    let column = concepts_codes(lookup, &column_cuis, &voc_ids).await?;

    let db_vocabularies = lookup.vocabularies(&voc_ids).await?;
    let voc_versions: BTreeMap<VocabularyId, Vec<VocabularyVersion>> = db_vocabularies
        .iter()
        .map(|(voc_id, voc)| (voc_id.clone(), voc.version_ids()))
        .collect();
    let vocabularies = vocabularies(db_vocabularies, &voc_ids);

    let (selected, concept_changes) = assign_concepts(&rows, &mut concepts, &mut codes, &column);
    let unassigned = add_codes(
        &rows,
        &db_codes,
        &selected,
        &voc_versions,
        &mut concepts,
        &mut codes,
    );
    set_states(&rows, &mut codes);

    let mut warnings = vec![];
    let mut custom: Vec<&str> = voc_ids
        .iter()
        .filter(|voc_id| !voc_versions.contains_key(*voc_id))
        .map(|voc_id| voc_id.0.as_str())
        .collect();
    custom.sort();
    if !custom.is_empty() {
        warnings.push(format!(
            "vocabularies not in the codes database, imported as custom: {}",
            custom.join(", ")
        ));
    }
    if !unassigned.is_empty() {
        warnings.push(format!(
            "codes without concept: {}",
            format_code_ids(&unassigned)
        ));
    }

    let all_topics = topics(
        &import_date,
        rows.imported_msgs,
        rows.dedup_msgs,
        concept_changes,
        message_ix,
    );

    Ok(ImportedMapping {
        warnings,
        mapping: Mapping {
            format_version: Default::default(),
            meta: default_meta(),
            vocabularies,
            codes,
            concepts,
            unassigned,
        },
        all_topics,
    })
}

// ── columns ───────────────────────────────────────────────────────────────────

struct CommentCols {
    author: usize,
    date: usize,
    content: usize,
}

/// Rows with an event abbreviation are only imported if it matches, and so on
/// for the system and type
struct Filter<'a> {
    event_abbr: (usize, &'a str),
    system: (usize, &'a str),
    type_: (usize, &'a str),
}

impl Filter<'_> {
    fn matches(&self, row: &[&str]) -> bool {
        let cell = |(ix, value): (usize, &str)| {
            let cell = row[ix].trim();
            (cell.is_empty(), cell == value)
        };
        let (no_event_abbr, event_abbr) = cell(self.event_abbr);
        let (no_system, system) = cell(self.system);
        let (no_type, type_) = cell(self.type_);
        no_event_abbr || (event_abbr && (no_system || (system && (no_type || type_))))
    }
}

struct Columns<'a> {
    concept: usize,
    voc: usize,
    code: usize,
    code_name: usize,
    tag: usize,
    comments: Vec<CommentCols>,
    filter: Option<Filter<'a>>,
    min_len: usize,
}

impl<'a> Columns<'a> {
    fn new(header: &[String], form: &'a ImportCsvForm) -> anyhow::Result<Self> {
        let idx = |name: &str| header.iter().position(|h| h == name);
        let required =
            |name: &str| idx(name).ok_or_else(|| anyhow::anyhow!("Missing column \"{name}\""));
        let concept = idx("concept_ids")
            .or_else(|| idx("concept"))
            .ok_or_else(|| anyhow::anyhow!("Missing column \"concept_ids\" or \"concept\""))?;
        let voc = required("coding_system")?;
        let code = required("code")?;
        let code_name = required("code_name")?;
        let tag = required("tags")?;
        let comments = comment_columns(&idx, &form.comment_columns)?;
        let filter = (|| {
            let value = |v: &'a Option<String>| v.as_deref().filter(|s| !s.is_empty());
            Some(Filter {
                event_abbr: (
                    idx("event_abbreviation")?,
                    value(&form.filter_event_abbreviation)?,
                ),
                system: (idx("system")?, value(&form.filter_system)?),
                type_: (idx("type")?, value(&form.filter_type)?),
            })
        })();
        let max = [concept, voc, code, code_name, tag]
            .into_iter()
            .chain(comments.iter().flat_map(|c| [c.author, c.date, c.content]))
            .max()
            .unwrap_or(0);
        Ok(Columns {
            concept,
            voc,
            code,
            code_name,
            tag,
            comments,
            filter,
            min_len: max + 1,
        })
    }
}

/// The columns named in `specs`, or else all `review{n}_*` columns
fn comment_columns(
    idx: &impl Fn(&str) -> Option<usize>,
    specs: &[String],
) -> anyhow::Result<Vec<CommentCols>> {
    let mut cols = vec![];
    if specs.iter().all(|s| s.trim().is_empty()) {
        for n in 1.. {
            let (Some(author), Some(date), Some(content)) = (
                idx(&format!("review{n}_author")),
                idx(&format!("review{n}_timestamp")),
                idx(&format!("review{n}_content")),
            ) else {
                break;
            };
            cols.push(CommentCols {
                author,
                date,
                content,
            });
        }
    } else {
        for spec in specs.iter().map(|s| s.trim()).filter(|s| !s.is_empty()) {
            let parts: Vec<&str> = spec.splitn(3, [',', '\t'].as_ref()).collect();
            let [author, date, content] = parts[..] else {
                anyhow::bail!(
                    "Comment columns must be three column names separated by commas or tabs"
                );
            };
            let ix =
                |name| idx(name).ok_or_else(|| anyhow::anyhow!("Invalid comment columns {spec}"));
            cols.push(CommentCols {
                author: ix(author)?,
                date: ix(date)?,
                content: ix(content)?,
            });
        }
    }
    Ok(cols)
}

// ── rows ──────────────────────────────────────────────────────────────────────

#[derive(Default)]
struct Rows {
    /// vocabulary ID -> code IDs
    codes: HashMap<String, HashSet<String>>,
    names: ByCode<String>,
    tags: ByCode<HashSet<String>>,
    /// The CUIs of the concept column
    concepts: ByCode<HashSet<String>>,
    imported_msgs: ByCode<Vec<ImportMessage>>,
    dedup_msgs: ByCode<HashSet<String>>,
}

fn read_rows(
    reader: &mut csv::Reader<&[u8]>,
    columns: &Columns,
    import_date: &str,
    message_ix: &mut i32,
) -> anyhow::Result<Rows> {
    let mut rows = Rows::default();
    for (row_ix, record) in reader.records().enumerate() {
        let record = record?;
        let row: Vec<&str> = record.iter().collect();
        let line = row_ix + 2;
        if row.len() < columns.min_len {
            anyhow::bail!(
                "row {line}: expected at least {} cells, got {}",
                columns.min_len,
                row.len()
            );
        }
        if columns.filter.as_ref().is_some_and(|f| !f.matches(&row)) {
            continue;
        }
        let voc_id = row[columns.voc].trim();
        let code_id = row[columns.code].trim();
        if voc_id.is_empty() {
            anyhow::bail!("row {line}: missing coding system");
        }
        if code_id.is_empty() {
            anyhow::bail!("row {line}: missing code");
        }

        rows.codes
            .entry(voc_id.to_owned())
            .or_default()
            .insert(code_id.to_owned());
        let code_name = row[columns.code_name].trim();
        if !code_name.is_empty() {
            *entry(&mut rows.names, voc_id, code_id) = code_name.to_owned();
        }
        let tag = row[columns.tag].trim();
        if !tag.is_empty() {
            entry(&mut rows.tags, voc_id, code_id).insert(tag.to_owned());
        }
        for cui in row[columns.concept]
            .split('+')
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            entry(&mut rows.concepts, voc_id, code_id).insert(cui.to_owned());
        }

        for cc in &columns.comments {
            let author = row[cc.author].trim();
            let date = row[cc.date].trim();
            let content = row[cc.content].trim();
            if author.is_empty() && date.is_empty() && content.is_empty() {
                continue;
            }
            let date = if date.is_empty() {
                String::new()
            } else {
                format!(" on {date}")
            };
            let content = format!("{author}{date}: {content}");
            let msg = message(message_ix, import_date, content, true);
            entry(&mut rows.imported_msgs, voc_id, code_id).push(msg);
        }
    }
    Ok(rows)
}

// ── mapping ───────────────────────────────────────────────────────────────────

async fn db_codes(
    lookup: &mut Lookup<'_>,
    codes: &HashMap<String, HashSet<String>>,
) -> anyhow::Result<ByCode<Vec<CodeVersionCuis>>> {
    let mut found = ByCode::new();
    for (voc_id, codes) in codes {
        let codes: Vec<String> = codes.iter().cloned().collect();
        let voc_found = lookup
            .cuis_for_codes(&codes, &VocabularyId(voc_id.clone()))
            .await?;
        found.insert(voc_id.clone(), voc_found);
    }
    Ok(found)
}

/// The vocabularies of the codes database, the others custom
fn vocabularies(mut db_vocs: Vocabularies, voc_ids: &[VocabularyId]) -> Vocabularies {
    Vocabularies(
        voc_ids
            .iter()
            .map(|voc_id| {
                let voc = db_vocs.remove(voc_id).unwrap_or_else(custom_vocabulary);
                (voc_id.clone(), voc)
            })
            .collect(),
    )
}

fn custom_vocabulary() -> mapping::Vocabulary {
    mapping::Vocabulary {
        description: None,
        custom: true,
        versions: vec![VocabularyVersionOrigin {
            version: VocabularyVersion(DEFAULT_CUSTOM_VERSION.into()),
            origin: VocabularyOrigin::Custom,
        }],
    }
}

/// The concepts with their codes in the versions that link them, and the
/// concepts without codes in the vocabularies
async fn concepts_codes(
    lookup: &mut Lookup<'_>,
    cuis: &[String],
    voc_ids: &[VocabularyId],
) -> anyhow::Result<(Concepts, Codes)> {
    let result = lookup.concepts_codes(cuis, voc_ids, None).await?;
    let mut concepts = result.concepts;
    let without_codes: Vec<String> = cuis
        .iter()
        .filter(|cui| !concepts.contains_key(cui.as_str()))
        .cloned()
        .collect();
    for (cui, name) in lookup.concept_names(&without_codes).await? {
        let concept = mapping::Concept {
            name: Some(name),
            codes: ConceptLinks::default(),
        };
        concepts.insert(ConceptId(cui), concept);
    }
    let codes = result
        .codes
        .into_iter()
        .map(|(voc_id, codes)| {
            let codes = codes.into_iter().map(|(id, c)| (id, c.code)).collect();
            (voc_id, codes)
        })
        .collect();
    Ok((concepts, Codes(codes)))
}

/// The concept of each code of the CSV: one that the codes database links it
/// to, or else one of the concept column, which is added with its codes. Also
/// the messages about codes whose concept is not in the concept column.
fn assign_concepts(
    rows: &Rows,
    concepts: &mut Concepts,
    codes: &mut Codes,
    (column_concepts, column_codes): &(Concepts, Codes),
) -> (ByCode<String>, ByCode<Vec<String>>) {
    let mut linked: ByCode<HashSet<String>> = ByCode::new();
    for (concept_id, concept) in concepts.iter() {
        for (voc_id, voc_codes) in concept.codes.iter() {
            for code_id in voc_codes.keys() {
                entry(&mut linked, voc_id, code_id).insert(concept_id.0.clone());
            }
        }
    }

    let mut selected = ByCode::new();
    let mut changes: ByCode<Vec<String>> = ByCode::new();
    for (voc_id, voc_codes) in &rows.codes {
        for code_id in voc_codes {
            let column_cuis = rows.concepts.get(voc_id).and_then(|m| m.get(code_id));
            let linked_cui = linked
                .get(voc_id)
                .and_then(|m| m.get(code_id))
                .and_then(|s| s.iter().next());
            let assigned = if let Some(cui) = linked_cui {
                Some(cui.clone())
            } else if let Some(cui) = column_cuis.and_then(|s| s.iter().next())
                && let Some(concept) = column_concepts.get(cui.as_str())
            {
                for (voc_id1, voc_codes1) in concept.codes.iter() {
                    for code_id1 in voc_codes1.keys() {
                        if let Some(code) = column_codes
                            .get(voc_id1.as_str())
                            .and_then(|m| m.get(code_id1.as_str()))
                        {
                            codes
                                .entry(voc_id1.clone())
                                .or_default()
                                .entry(code_id1.clone())
                                .or_insert_with(|| code.clone());
                        }
                    }
                }
                concepts
                    .entry(ConceptId(cui.clone()))
                    .or_insert_with(|| concept.clone());
                Some(cui.clone())
            } else {
                None
            };

            if let Some(cui) = &assigned {
                *entry(&mut selected, voc_id, code_id) = cui.clone();
            }
            if let Some(column_cuis) = column_cuis
                && assigned
                    .as_ref()
                    .is_none_or(|cui| !column_cuis.contains(cui))
            {
                let column_cuis: Vec<&str> = column_cuis.iter().map(String::as_str).collect();
                entry(&mut changes, voc_id, code_id).push(format!(
                    "changed concept from {} to {}",
                    column_cuis.join(", "),
                    assigned.as_deref().unwrap_or("no concept"),
                ));
            }
        }
    }
    (selected, changes)
}

/// Adds the codes of the CSV that are not in the mapping yet in their versions
/// of the codes database, or as custom codes in all versions if the codes
/// database has them in none, to their selected concept or else to the
/// unassigned codes, which are returned
fn add_codes(
    rows: &Rows,
    db_codes: &ByCode<Vec<CodeVersionCuis>>,
    selected: &ByCode<String>,
    voc_versions: &BTreeMap<VocabularyId, Vec<VocabularyVersion>>,
    concepts: &mut Concepts,
    codes: &mut Codes,
) -> CodeVersions {
    let mut unassigned = CodeVersions::default();
    for (voc_id, voc_codes) in &rows.codes {
        let order = &match voc_versions.get(voc_id.as_str()) {
            Some(versions) => versions.clone(),
            None => custom_vocabulary().version_ids(),
        };
        let voc_id = VocabularyId(voc_id.clone());
        for code_id in voc_codes {
            let db_versions: &[CodeVersionCuis] = db_codes
                .get(voc_id.as_str())
                .and_then(|m| m.get(code_id))
                .map_or(&[], Vec::as_slice);
            let mapping_voc = codes.entry(voc_id.clone()).or_default();
            let code_id = CodeId(code_id.clone());
            let mut new_code = Code::default();
            if !mapping_voc.contains_key(&code_id) {
                let meanings = db_versions.iter().map(|v| {
                    let term = CodeTerm {
                        versions: vec![v.version.clone()],
                        term: v.term.clone(),
                        status: v.status.into(),
                        term_type: v.term_type.map(TermType::from),
                    };
                    (v.meaning, CodeMeaning::new(term))
                });
                // the versions with the same meaning of the codes database as one
                new_code = Code::grouped(meanings, order);
            }
            if db_versions.is_empty() {
                let term = rows
                    .names
                    .get(voc_id.as_str())
                    .and_then(|m| m.get(code_id.as_str()))
                    .cloned()
                    .unwrap_or_else(|| "(missing name)".into());
                new_code.custom = Some(CustomMeaning::new(term, order.clone()));
            }
            let new_versions: Vec<VocabularyVersion> = new_code.versions().cloned().collect();
            if new_versions.is_empty() {
                continue;
            }
            let code = mapping_voc.entry(code_id.clone()).or_default();
            for meaning in new_code.meanings {
                code.add(meaning, order);
            }
            if let Some(custom) = new_code.custom {
                code.add_custom(custom, order);
            }
            let concept = selected
                .get(voc_id.as_str())
                .and_then(|m| m.get(code_id.as_str()))
                .and_then(|cui| concepts.get_mut(cui.as_str()));
            match concept {
                Some(concept) => {
                    // the codes database is not asked how the code is in the concept
                    let link = ConceptLink {
                        versions: new_versions,
                        term: None,
                        term_type: None,
                        retired: false,
                    };
                    concept.codes.add(&voc_id, &code_id, link, order);
                }
                None => unassigned.add(&voc_id, &code_id, new_versions, order),
            }
        }
    }
    unassigned
}

/// Enables the codes of the CSV and disables the others, with the tags of the
/// CSV
fn set_states(rows: &Rows, codes: &mut Codes) {
    for (voc_id, voc_codes) in codes.iter_mut() {
        for (code_id, code) in voc_codes.iter_mut() {
            let enabled = rows
                .codes
                .get(voc_id.as_str())
                .is_some_and(|s| s.contains(code_id.as_str()));
            let tags = rows
                .tags
                .get(voc_id.as_str())
                .and_then(|m| m.get(code_id.as_str()));
            let tag = tags.and_then(|tags| {
                let mut sorted: Vec<&str> = tags.iter().map(String::as_str).collect();
                sorted.sort();
                match sorted.as_slice() {
                    [] => None,
                    [tag] => Some(tag.to_string()),
                    _ => Some(format!("multiple:{}", sorted.join("+"))),
                }
            });
            let tag = tag.map(Tag);
            for state in code.states_mut() {
                state.enabled = enabled;
                state.tag = tag.clone();
            }
        }
    }
}

fn default_meta() -> DataMeta {
    DataMeta {
        allowed_tags: super::DEFAULT_ALLOWED_TAGS
            .iter()
            .map(|s| s.to_string())
            .collect(),
        ignore_term_types: vec![],
        ignore_semantic_types: super::DEFAULT_IGNORE_SEMANTIC_TYPES
            .iter()
            .map(|s| s.to_string())
            .collect(),
        include_descendants: false,
    }
}

// ── topics ────────────────────────────────────────────────────────────────────

fn import_action(import_date: &str) -> ImportAction {
    ImportAction {
        user: Some(IMPORT_AUTHOR.into()),
        timestamp: import_date.into(),
    }
}

fn message(ix: &mut i32, import_date: &str, content: String, is_read: bool) -> ImportMessage {
    let id = *ix;
    *ix += 1;
    ImportMessage {
        id,
        username: IMPORT_AUTHOR.into(),
        timestamp: import_date.into(),
        content,
        is_read,
    }
}

/// A topic per code for the imported reviews, one per code for the
/// deduplication messages, and the concept changes in a code's first topic or
/// a new one
fn topics(
    import_date: &str,
    imported: ByCode<Vec<ImportMessage>>,
    dedup: ByCode<HashSet<String>>,
    concept_changes: ByCode<Vec<String>>,
    mut message_ix: i32,
) -> AllTopics {
    let mut all = AllTopics::default();
    let mut topic_ix = 0;
    let mut topic = |heading: &str, resolved: bool, messages: Vec<ImportMessage>| {
        let id = topic_ix;
        topic_ix += 1;
        let resolved = if resolved {
            Some(import_action(import_date))
        } else {
            None
        };
        ImportTopic {
            id,
            heading: Some(heading.into()),
            created: import_action(import_date),
            resolved,
            messages,
        }
    };

    for (voc_id, by_code) in imported {
        for (code_id, msgs) in by_code {
            if !msgs.is_empty() {
                let t = topic("Imported review", false, msgs);
                entry(&mut all.by_code, &voc_id, &code_id).insert(t.id, t);
            }
        }
    }

    for (voc_id, by_code) in dedup {
        for (code_id, msgs) in by_code {
            if !msgs.is_empty() {
                let msgs = msgs
                    .into_iter()
                    .map(|content| message(&mut message_ix, import_date, content, true))
                    .collect();
                let t = topic("SharePoint import", true, msgs);
                entry(&mut all.by_code, &voc_id, &code_id).insert(t.id, t);
            }
        }
    }

    for (voc_id, by_code) in concept_changes {
        for (code_id, msgs) in by_code {
            let code_topics = entry(&mut all.by_code, &voc_id, &code_id);
            if code_topics.is_empty() {
                let t = topic("Codelist import", true, vec![]);
                code_topics.insert(t.id, t);
            }
            let t = code_topics
                .values_mut()
                .next()
                .expect("a topic of the code");
            t.messages.extend(
                msgs.into_iter()
                    .map(|content| message(&mut message_ix, import_date, content, false)),
            );
        }
    }

    all
}
