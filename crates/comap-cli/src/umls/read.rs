use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io::{BufReader, Read},
    path::Path,
};

use flate2::read::GzDecoder;

use anyhow::Context as _;

use super::read_tty_classes;

use super::{CodeInfo, RelUmls, Suppress, Term, UmlsData};
use strum::VariantNames as _;

/// Read UMLS data from a directory containing extracted RRF files (the `META/` subdirectory).
/// Returns `(Info, code_infos, relations)` with the same semantics as the DB-based API.
pub fn read_from_dir(
    umls_dir: &Path,
    release: &str,
    sab: &str,
    version: &str,
) -> anyhow::Result<UmlsData> {
    let mrsab = open_rrf(umls_dir, "MRSAB.RRF")?;
    check_sab_info(mrsab, release, sab, version)?;
    let mrrank = open_rrf(umls_dir, "MRRANK.RRF")?;
    let ranks = read_mrrank(mrrank, sab)?;
    let mrconso = open_rrf(umls_dir, "MRCONSO.RRF")?;
    let codes = read_codes(mrconso, sab, &ranks)?;
    let mrrel = open_rrf(umls_dir, "MRREL.RRF")?;
    let relations = read_relations(mrrel, sab, &codes.aui_to_code)?;
    let mrhier = open_rrf(umls_dir, "MRHIER.RRF")?;
    let parent_childs = read_mrhier(mrhier, sab, &codes.aui_to_code)?;
    let mrsty = open_rrf(umls_dir, "MRSTY.RRF")?;
    let cuis = codes
        .code_infos
        .values()
        .flat_map(|v| v.cuis())
        .map(String::from)
        .collect::<HashSet<_>>();
    let semantic_types = read_mrsty(mrsty, &cuis)?;
    Ok(UmlsData {
        code_infos: codes.code_infos,
        relations,
        parent_childs,
        semantic_types,
    })
}

fn rrf_reader<R: std::io::Read>(reader: R) -> csv::Reader<R> {
    csv::ReaderBuilder::new()
        .delimiter(b'|')
        .has_headers(false)
        .quoting(false)
        .from_reader(reader)
}

/// Open an RRF file distributed as split gzipped parts `<name>.RRF.*.gz`, concatenating the
/// decompressed parts in file-name order.
fn open_rrf(umls_dir: &Path, name: &str) -> anyhow::Result<Box<dyn Read>> {
    let prefix = format!("{name}.");
    let mut parts: Vec<_> = std::fs::read_dir(umls_dir)
        .with_context(|| format!("read dir {}", umls_dir.display()))?
        .map(|entry| entry.map(|e| e.path()))
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .filter(|path| {
            path.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(&prefix) && n.ends_with(".gz"))
        })
        .collect();
    parts.sort();
    anyhow::ensure!(
        !parts.is_empty(),
        "no gzipped parts {prefix}*.gz in {}",
        umls_dir.display()
    );
    let mut reader: Box<dyn Read> = Box::new(std::io::empty());
    for path in parts {
        let file = File::open(&path).with_context(|| format!("open {}", path.display()))?;
        reader = Box::new(reader.chain(GzDecoder::new(BufReader::new(file))));
    }
    Ok(reader)
}

pub struct VocabularyInfo {
    pub version: String,
    /// `SON`, the official name of the source, without the suffix `, SVER`
    pub description: String,
}

/// The version of a source: its `SVER`, or the release for sources without one
/// (like MTH), whose content is that of the release.
fn source_version(sver: &str, release: &str) -> String {
    if sver.is_empty() {
        release.to_string()
    } else {
        sver.to_string()
    }
}

pub fn read_vocabulary_info(
    umls_dir: &Path,
    release: &str,
    sab: &str,
) -> anyhow::Result<VocabularyInfo> {
    let mrsab = open_rrf(umls_dir, "MRSAB.RRF")?;
    // MRSAB.RRF: VCUI|RCUI|VSAB|RSAB|SON|SF|SVER|...|CURVER|...
    // positions:   0    1    2    3   4   5   6        21
    let mut rdr = rrf_reader(mrsab);
    for result in rdr.records() {
        let r = result.context("read MRSAB.RRF")?;
        if r.get(3) == Some(sab) && r.get(21) == Some("Y") {
            let version = source_version(r.get(6).context("MRSAB SVER missing")?, release);
            let son = r.get(4).context("MRSAB SON missing")?;
            let description = son
                .strip_suffix(&format!(", {version}"))
                .unwrap_or(son)
                .to_string();
            return Ok(VocabularyInfo {
                version,
                description,
            });
        }
    }
    anyhow::bail!("SAB '{sab}' not found in MRSAB.RRF (no current version)")
}

pub struct SourceInfo {
    pub version: String,
    /// the release that first included this version
    pub imeta: String,
}

/// The current version of every source in the installed subset, by `RSAB`.
pub fn read_current_sources(
    umls_dir: &Path,
    release: &str,
) -> anyhow::Result<HashMap<String, SourceInfo>> {
    current_sources(open_rrf(umls_dir, "MRSAB.RRF")?, release)
}

fn current_sources<R: std::io::Read>(
    mrsab: R,
    release: &str,
) -> anyhow::Result<HashMap<String, SourceInfo>> {
    // MRSAB.RRF: VCUI|RCUI|VSAB|RSAB|SON|SF|SVER|VSTART|VEND|IMETA|...|CURVER|SABIN|...
    // positions:   0    1    2    3   4   5   6     7     8     9        21     22
    let mut sources = HashMap::new();
    for result in rrf_reader(mrsab).records() {
        let r = result.context("read MRSAB.RRF")?;
        if r.get(21) != Some("Y") || r.get(22) != Some("Y") {
            continue;
        }
        let rsab = r.get(3).context("MRSAB RSAB missing")?.to_string();
        let version = source_version(r.get(6).context("MRSAB SVER missing")?, release);
        let imeta = r.get(9).context("MRSAB IMETA missing")?.to_string();
        sources.insert(rsab, SourceInfo { version, imeta });
    }
    Ok(sources)
}

fn check_sab_info<R: std::io::Read>(
    reader: R,
    release: &str,
    sab: &str,
    version: &str,
) -> anyhow::Result<()> {
    // MRSAB.RRF: VCUI|RCUI|VSAB|RSAB|SON|SF|SVER|...|CURVER|...
    // positions:   0    1    2    3   4   5   6        21
    let mut rdr = rrf_reader(reader);
    for result in rdr.records() {
        let r = result.context("read MRSAB.RRF")?;
        if r.get(3) == Some(sab) && r.get(21) == Some("Y") {
            let version1 = source_version(r.get(6).context("MRSAB SVER missing")?, release);
            anyhow::ensure!(
                version1 == version,
                "trying to import {sab}@{version} but version in UMLS dir is {version1}",
            );
            return Ok(());
        }
    }
    anyhow::bail!("SAB '{sab}' not found in MRSAB.RRF (no current version)")
}

fn read_mrsty<R: std::io::Read>(
    reader: R,
    cuis: &HashSet<String>,
) -> anyhow::Result<HashMap<String, Vec<String>>> {
    let mut rdr = rrf_reader(reader);
    let mut res = HashMap::<String, HashSet<String>>::new();
    for result in rdr.records() {
        let r = result.context("read code row")?;
        let cui = r.get(0).context("CUI missing")?.to_string();
        if !cuis.contains(&cui) {
            continue;
        }
        let sty = r.get(1).context("STY missing")?.to_string();
        res.entry(cui).or_default().insert(sty);
    }
    Ok(res
        .into_iter()
        .map(|(k, v)| (k, v.into_iter().collect()))
        .collect())
}

/// The rank of each TTY of `sab`
fn read_mrrank<R: std::io::Read>(reader: R, sab: &str) -> anyhow::Result<HashMap<String, i32>> {
    // MRRANK.RRF: RANK|SAB|TTY|SUPPRESS|
    // positions:   0    1   2   3
    let mut ranks = HashMap::new();
    for result in rrf_reader(reader).records() {
        let r = result.context("read MRRANK.RRF")?;
        if r.get(1) != Some(sab) {
            continue;
        }
        let rank = r.get(0).context("MRRANK RANK missing")?;
        let rank: i32 = rank
            .parse()
            .with_context(|| format!("MRRANK RANK {rank}"))?;
        let tty = r.get(2).context("MRRANK TTY missing")?.to_string();
        let old = ranks.insert(tty.clone(), rank);
        anyhow::ensure!(old.is_none(), "MRRANK ranks {sab} {tty} twice");
    }
    Ok(ranks)
}

#[derive(Debug, PartialEq)]
struct ReadCodes {
    code_infos: HashMap<String, CodeInfo>,
    aui_to_code: HashMap<String, String>,
}

fn read_codes<R: std::io::Read>(
    reader: R,
    sab: &str,
    ranks: &HashMap<String, i32>,
) -> anyhow::Result<ReadCodes> {
    // MRCONSO.RRF: CUI|LAT|TS|LUI|STT|SUI|ISPREF|AUI|SAUI|SCUI|SDUI|SAB|TTY|CODE|STR|SRL|SUPPRESS|CVF|
    // positions:   0   1   2  3   4   5   6      7   8    9    10   11  12  13   14  15  16       17
    let tty_classes = read_tty_classes()?;
    let mut code_infos: HashMap<String, CodeInfo> = HashMap::new();
    let mut aui_to_code: HashMap<String, String> = HashMap::new();
    let mut rdr = rrf_reader(reader);
    let mut rows = 0;
    let mut unknown_suppress = 0;
    let mut unranked = 0;
    let mut no_code = 0;

    for result in rdr.records() {
        rows += 1;
        let r = result.context("read code row")?;
        if r.get(11) != Some(sab) {
            continue;
        }
        let cui = r.get(0).context("CUI missing")?.to_string();
        let aui = r.get(7).context("AUI missing")?.to_string();
        let tty = r.get(12).context("TTY missing")?.to_string();
        let code = r.get(13).context("CODE missing")?.to_string();
        // The atom has no code in the source
        if code == "NOCODE" {
            no_code += 1;
            continue;
        }
        let str = r.get(14).context("STR missing")?.to_string();
        let suppress = r.get(16).context("SUPPRESS missing")?;
        let Some(suppress) = Suppress::from_rrf(suppress) else {
            tracing::debug!(cui, aui, suppress, "unknown suppress");
            unknown_suppress += 1;
            continue;
        };
        let tty_class = tty_classes.get(&tty).cloned();
        let rank = match ranks.get(&tty) {
            Some(rank) => *rank,
            None => {
                unranked += 1;
                0
            }
        };
        // Suppressible atoms, too: MRHIER may give a code's hierarchy only
        // through one (e.g. the PS atom of ICD10 Y61.1)
        let old_code = aui_to_code.insert(aui, code.clone());
        anyhow::ensure!(
            old_code.as_deref().is_none_or(|old_code| old_code != code),
            "overwrite AUI assignment from {old_code:?} to {code}",
        );
        let info = code_infos.entry(code).or_default();
        info.terms.insert(Term {
            str,
            tty,
            tty_class,
            suppress,
            rank,
            cui,
        });
    }
    if unranked > 0 {
        tracing::warn!(sab, unranked, "atoms with a TTY that MRRANK does not rank");
    }
    tracing::debug!(
        sab,
        unknown_suppress,
        no_code,
        count = code_infos.len(),
        rows,
        "read codes from dir"
    );
    Ok(ReadCodes {
        code_infos,
        aui_to_code,
    })
}

fn read_relations<R: std::io::Read>(
    reader: R,
    sab: &str,
    aui_to_code: &HashMap<String, String>,
) -> anyhow::Result<Vec<(String, String, RelUmls)>> {
    // MRREL.RRF: CUI1|AUI1|STYPE1|REL|CUI2|AUI2|STYPE2|RELA|RUI|SRUI|SAB|SL|RG|DIR|SUPPRESS|CVF|
    // positions:  0    1    2      3   4    5    6      7    8   9    10  11 12 13  14        15
    let valid_rels: HashSet<&str> = RelUmls::VARIANTS.iter().copied().collect();
    let mut relations = Vec::new();
    let mut rdr = rrf_reader(reader);
    let mut skipped_unknown_auis = 0;
    for result in rdr.records() {
        let r = result.context("read relation row")?;
        let rel = r.get(3).unwrap_or("");
        if r.get(10) != Some(sab) || !valid_rels.contains(rel) {
            continue;
        }
        // Retired relationships stay out, like from MRHIER
        if r.get(14) == Some("O") {
            continue;
        }
        let aui1 = r.get(1).unwrap_or("");
        let aui2 = r.get(5).unwrap_or("");
        let Some(code1) = aui_to_code.get(aui1) else {
            skipped_unknown_auis += 1;
            continue;
        };
        let Some(code2) = aui_to_code.get(aui2) else {
            skipped_unknown_auis += 1;
            continue;
        };
        let Ok(rel_umls) = rel.parse::<RelUmls>() else {
            continue;
        };
        relations.push((code1.clone(), code2.clone(), rel_umls));
    }
    tracing::debug!(
        sab,
        skipped_unknown_auis,
        count = relations.len(),
        "read relations from dir"
    );
    Ok(relations)
}

fn read_mrhier<R: std::io::Read>(
    reader: R,
    sab: &str,
    aui_to_code: &HashMap<String, String>,
) -> anyhow::Result<Vec<(String, String)>> {
    // MRHIER.RRF: CUI|AUI|CXN|PAUI|SAB|RELA|PTR|HCD|CVF|
    // positions:  0   1   2   3    4   5    6   7   8
    //
    // The release files (unlike MetamorphoSys output) give only an atom's
    // first context in full. Each further context follows as a row with empty
    // CUI, AUI and SAB, and a PTR whose leading `..` stands for the first two
    // AUIs of the full row's PTR.
    struct Context {
        aui: String,
        in_sab: bool,
        ptr_prefix: String,
    }
    let mut res = Vec::new();
    let mut rdr = rrf_reader(reader);
    let mut skipped_unknown_auis = 0;
    let mut context: Option<Context> = None;
    for (i, result) in rdr.records().enumerate() {
        let r = result.context("read MRHIER row")?;
        let row_ptr = r.get(6).expect("MRHIER has PTR");
        let (aui, ptr) = if let Some(rest) = row_ptr.strip_prefix("..")
            && r.get(1) == Some("")
        {
            let context = context
                .as_ref()
                .with_context(|| format!("MRHIER continuation without context (line {i})"))?;
            if !context.in_sab {
                continue;
            }
            (
                context.aui.as_str(),
                format!("{}{rest}", context.ptr_prefix),
            )
        } else {
            let aui = r.get(1).expect("MRHIER has AUI");
            let ptr_prefix = row_ptr.splitn(3, '.').take(2).collect::<Vec<_>>().join(".");
            let in_sab = r.get(4) == Some(sab);
            let context = context.insert(Context {
                aui: aui.to_string(),
                in_sab,
                ptr_prefix: format!("{ptr_prefix}."),
            });
            if !in_sab {
                continue;
            }
            (context.aui.as_str(), row_ptr.to_string())
        };
        let ptr = ptr.trim_end_matches('.');
        if ptr.is_empty() {
            continue;
        }
        let Some(paui) = ptr.rsplit('.').next() else {
            continue;
        };
        assert!(!paui.is_empty(), "last PAUI is empty (line {i})");
        let (Some(parent_code), Some(child_code)) = (aui_to_code.get(paui), aui_to_code.get(aui))
        else {
            skipped_unknown_auis += 1;
            continue;
        };
        res.push((parent_code.clone(), child_code.clone()));
    }
    tracing::debug!(
        sab,
        skipped_unknown_auis,
        count = res.len(),
        "read parent-child from MRHIER"
    );
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;

    // CUI|LAT|TS|LUI|STT|SUI|ISPREF|AUI|SAUI|SCUI|SDUI|SAB|TTY|CODE|STR|SRL|SUPPRESS|CVF|
    const MRCONSO: &str = "\
C0023968|ENG|P|L0023968|PF|S0058210|N|A17773610|||B74.3|ICD10CM|PT|B74.3|Loiasis|4|N||\n\
C0023968|ENG|P|L0023968|PF|S0058210|N|A20106222|||B74.3|ICD10CM|AB|B74.3|LoiasisXXX|4|Y||\n\
C0023968|ENG|S|L0369028|PF|S0484586|N|A17862934|||B74.3|ICD10CM|ET|B74.3|Eyeworm disease of Africa|4|N||\n\
C0023968|ENG|S|L0398113|VO|S0677445|N|A17799144|||B74.3|ICD10CM|ET|B74.3|Loa loa infection|4|N||\n\
C0241822|ENG|P|L0288632|PF|S0361967|N|A17786409|||B74.3|ICD10CM|ET|B74.3|Calabar swelling|4|N||\n";

    // RANK|SAB|TTY|SUPPRESS|
    const MRRANK: &str = "\
0003|ICD10CM|PT|N|\n\
0002|ICD10CM|ET|N|\n\
0001|ICD10CM|AB|Y|\n\
0400|SNOMEDCT_US|PT|N|\n";

    #[test]
    fn test_current_sources() {
        // VCUI|RCUI|VSAB|RSAB|SON|SF|SVER|VSTART|VEND|IMETA|RMETA|SLC|SCC|SRL|TFR|CFR|CXTY|TTYL|ATNL|LAT|CENC|CURVER|SABIN|SSN|SCIT|
        let mrsab = "\
C1|C0|MDR27_0|MDR|son|MDR|27.0|||2024AA|2025AA|||||||||ENG|UTF-8|N|Y|ssn|scit|\n\
C2|C0|MDR28_0|MDR|son|MDR|28.0|||2025AA||||||||||ENG|UTF-8|Y|Y|ssn|scit|\n\
C3|C0|CPT2025|CPT|son|CPT|2025|||2025AA||||||||||ENG|UTF-8|Y|N|ssn|scit|\n\
C4|C0|MTH|MTH|son|MTH||||1990AA||||||||||ENG|UTF-8|Y|Y|ssn|scit|\n";
        let sources = current_sources(mrsab.as_bytes(), "2025AB").unwrap();
        assert_eq!(sources.len(), 2);
        assert_eq!(sources["MTH"].version, "2025AB");
        assert_eq!(sources["MDR"].version, "28.0");
        assert_eq!(sources["MDR"].imeta, "2025AA");
    }

    #[test]
    fn test_read_codes_basic() {
        let ranks = read_mrrank(MRRANK.as_bytes(), "ICD10CM").unwrap();
        let codes = read_codes(MRCONSO.as_bytes(), "ICD10CM", &ranks).unwrap();
        assert_eq!(
            codes.code_infos,
            HashMap::from([(
                "B74.3".into(),
                CodeInfo {
                    terms: HashSet::from([
                        Term {
                            str: "Loiasis".into(),
                            tty: "PT".into(),
                            tty_class: Some("preferred".into()),
                            suppress: Suppress::None,
                            rank: 3,
                            cui: "C0023968".into(),
                        },
                        Term {
                            str: "LoiasisXXX".into(),
                            tty: "AB".into(),
                            tty_class: Some("abbreviation".into()),
                            suppress: Suppress::Suppressible,
                            rank: 1,
                            cui: "C0023968".into(),
                        },
                        Term {
                            str: "Eyeworm disease of Africa".into(),
                            tty: "ET".into(),
                            tty_class: Some("entry_term".into()),
                            suppress: Suppress::None,
                            rank: 2,
                            cui: "C0023968".into(),
                        },
                        Term {
                            str: "Calabar swelling".into(),
                            tty: "ET".into(),
                            tty_class: Some("entry_term".into()),
                            suppress: Suppress::None,
                            rank: 2,
                            cui: "C0241822".into(),
                        },
                        Term {
                            str: "Loa loa infection".into(),
                            tty: "ET".into(),
                            tty_class: Some("entry_term".into()),
                            suppress: Suppress::None,
                            rank: 2,
                            cui: "C0023968".into(),
                        },
                    ]),
                }
            )])
        );
    }

    /// A suppressible atom is kept whole — its string, its concept, a code of
    /// its own, and its relationships.
    #[test]
    fn suppressible_atoms_are_kept() {
        const CONSO: &str = "\
C1|ENG|P|L1|PF|S1|N|A1|||A|SAB|PT|A|live|4|N||\n\
C2|ENG|P|L2|PF|S2|N|A2|||A|SAB|AB|A|suppressed|4|Y||\n\
C3|ENG|P|L3|PF|S3|N|A3|||B|SAB|AB|B|only suppressed|4|Y||\n";

        let codes = read_codes(CONSO.as_bytes(), "SAB", &HashMap::new()).unwrap();
        let a = &codes.code_infos["A"];
        assert_eq!(a.cuis(), HashSet::from(["C1", "C2"]));
        let suppressed = a.terms.iter().find(|t| t.str == "suppressed").unwrap();
        assert_eq!(suppressed.suppress, Suppress::Suppressible);
        assert_eq!(codes.code_infos["B"].cuis(), HashSet::from(["C3"]));
        assert_eq!(
            codes.aui_to_code,
            HashMap::from([
                ("A1".into(), "A".into()),
                ("A2".into(), "A".into()),
                ("A3".into(), "B".into()),
            ])
        );
    }

    #[test]
    fn atoms_without_code_are_dropped() {
        const CONSO: &str = "\
C1|ENG|P|L1|PF|S1|N|A1|||A|SAB|PT|A|live|4|N||\n\
C2|ENG|P|L2|PF|S2|N|A2||||SAB|PT|NOCODE|no code|4|N||\n";
        const REL: &str = "C2|A2|SCUI|CHD|C1|A1|SCUI|isa|R1||SAB||0|N|N||\n";

        let codes = read_codes(CONSO.as_bytes(), "SAB", &HashMap::new()).unwrap();
        assert_eq!(codes.code_infos.keys().collect::<Vec<_>>(), vec!["A"]);
        let relations = read_relations(REL.as_bytes(), "SAB", &codes.aui_to_code).unwrap();
        assert_eq!(relations, vec![]);
    }

    #[test]
    fn obsolete_relations_are_dropped() {
        const CONSO: &str = "\
C1|ENG|P|L1|PF|S1|N|A_OLD|||OLD|SAB|OAP|OLD|retired|4|O||\n\
C2|ENG|P|L2|PF|S2|N|A_A|||A|SAB|PT|A|live a|4|N||\n\
C3|ENG|P|L3|PF|S3|N|A_B|||B|SAB|PT|B|live b|4|N||\n";
        const REL: &str = "\
C1|A_OLD|SCUI|CHD|C2|A_A|SCUI|isa|R1||SAB||0|N|O||\n\
C2|A_A|SCUI|CHD|C3|A_B|SCUI|isa|R2||SAB||0|N|O||\n\
C2|A_A|SCUI|CHD|C3|A_B|SCUI|isa|R3||SAB||0|N|N||\n";

        let codes = read_codes(CONSO.as_bytes(), "SAB", &HashMap::new()).unwrap();
        let relations = read_relations(REL.as_bytes(), "SAB", &codes.aui_to_code).unwrap();
        assert_eq!(
            relations,
            vec![("A".to_string(), "B".to_string(), RelUmls::CHD)],
        );
    }

    #[test]
    fn mrhier_continuation_rows_give_further_parents() {
        const CONSO: &str = "\
C1|ENG|P|L1|PF|S1|N|A_ROOT|||ROOT|SAB|PT|ROOT|root|4|N||\n\
C2|ENG|P|L2|PF|S2|N|A_TOP|||TOP|SAB|PT|TOP|top|4|N||\n\
C3|ENG|P|L3|PF|S3|N|A_P1|||P1|SAB|PT|P1|parent 1|4|N||\n\
C4|ENG|P|L4|PF|S4|N|A_P2|||P2|SAB|PT|P2|parent 2|4|N||\n\
C5|ENG|P|L5|PF|S5|N|A_CHILD|||CHILD|SAB|PT|CHILD|child|4|N||\n";
        const HIER: &str = "\
C5|A_CHILD|1||SAB|isa|A_ROOT.A_TOP.A_P1|||\n\
||2||||..A_P2|||\n\
||3||||..|||\n\
C9|A_OTHER|1||OTHER|isa|X1.X2.X3|||\n\
||2||||..X4|||\n";
        let codes = read_codes(CONSO.as_bytes(), "SAB", &HashMap::new()).unwrap();
        let parent_childs = read_mrhier(HIER.as_bytes(), "SAB", &codes.aui_to_code).unwrap();
        assert_eq!(
            parent_childs,
            vec![
                ("P1".to_string(), "CHILD".to_string()),
                ("P2".to_string(), "CHILD".to_string()),
                ("TOP".to_string(), "CHILD".to_string()),
            ],
        );
    }

    /// Each atom carries its own SUPPRESS.
    #[test]
    fn suppress_is_recorded_per_atom() {
        const ROWS: &str = "\
C1|ENG|P|L1|PF|S1|N|A1|||X1|SAB|OAP|X1|retired name|4|O||\n\
C1|ENG|P|L2|PF|S2|N|A2|||X1|SAB|OAS|X1|retired synonym|4|O||\n\
C2|ENG|P|L3|PF|S3|N|A3|||X2|SAB|PT|X2|live name|4|N||\n\
C2|ENG|P|L4|PF|S4|N|A4|||X2|SAB|AB|X2|dropped|4|Y||\n";
        let codes = read_codes(ROWS.as_bytes(), "SAB", &HashMap::new()).unwrap();

        let retired = &codes.code_infos["X1"];
        assert!(
            retired
                .terms
                .iter()
                .all(|t| t.suppress == Suppress::Obsolete)
        );
        assert_eq!(retired.terms.len(), 2);

        let live = &codes.code_infos["X2"];
        let suppress: HashSet<_> = live.terms.iter().map(|t| t.suppress).collect();
        assert_eq!(
            suppress,
            HashSet::from([Suppress::None, Suppress::Suppressible]),
            "the Y atom is kept, marked",
        );
    }
}
