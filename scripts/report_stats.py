"""Statistics on the JSON lines of `comap mappings migrate-format --output` and
`comap mappings remap --output`, written to OUTDIR as global.csv,
by_project.csv and by_mapping.csv. Project, name and status of the mappings
come from the app database, the status of the added codes from the codes
database. Deleted mappings are ignored.

    python3 scripts/report_stats.py --migration migrate-format.jsonl --remap remap.jsonl OUTDIR

Each row counts one kind of change in one report, for one vocabulary or none:

- report: migration or remap
- kind: SUBJECT:CHANGE, where SUBJECT is the part of the mapping that changed
  (mapping, meta, vocabulary, version, concept, code), see report_stats.md
- mappings: mappings with the kind (global and by project only)
- entries: entries in the reports
- codes, versions: codes and code versions of the entries, where they have them
"""

import argparse, csv, io, json, os, subprocess, sys
from collections import defaultdict
from pathlib import Path

MIGRATION_KINDS = {
    "defaultMeta": "meta:default",
    "fallbackUmlsVersion": "version:umlsFallback",
    "noVocabularyVersion": "version:missing",
    "vocabularyRenamed": "vocabulary:renamed",
    "vocabulariesMerged": "vocabulary:merged",
    "vocabularyDropped": "vocabulary:dropped",
    "conceptDropped": "concept:dropped",
    "conceptFirstTag": "concept:firstTag",
    "conceptTagMoved": "concept:tagToCodes",
    "customConceptDissolved": "concept:customDissolved",
    "codeDropped": "code:dropped",
    "codeFirstTag": "code:firstTag",
    "tagsCombined": "code:tagsCombined",
    "customTermUnified": "code:customTermUnified",
    "customVersionsLinked": "code:customVersionsLinked",
    "codesWithoutConcept": "code:withoutConcept",
    "unknownLinksDropped": "code:unknownLinksDropped",
}
REMAP_CODE_LISTS = ["normalized", "added", "removed", "customized", "moved", "stateChanged", "meaningChanged", "ambiguous"]
STAT_COLUMNS = ["entries", "codes", "versions"]
UNKNOWN_PROJECT = "?"


def psql(db, script):
    """The rows that `script` selects last"""
    result = subprocess.run(["psql", db, "-qtX", "--csv", "-v", "ON_ERROR_STOP=1"],
                            input=script.encode(), capture_output=True)
    if result.returncode != 0:
        sys.exit(f"psql {db}: {result.stderr.decode().strip()}")
    return list(csv.reader(io.StringIO(result.stdout.decode(), newline="")))


def mapping_infos(db):
    rows = psql(db, "SELECT cd.shortkey, p.name, cd.name, coalesce(cd.status, '') "
                    "FROM case_definitions cd JOIN projects p ON p.id = cd.project_id;\n")
    return {
        shortkey: {"project": project, "mapping": name, "status": status}
        for shortkey, project, name, status in rows
    }


def added_code_statuses(db, remap_path):
    """Status of the added codes by (vocabulary, version, code), from the codes
    database; codes not in the database are missing"""
    added = set()
    with open(remap_path) as f:
        for text in f:
            report = json.loads(text).get("remap") or {}
            for code in report.get("added", []):
                added.add((code["vocId"], code["versions"][0], code["codeId"]))
    added_json = json.dumps([{"series": s, "version": v, "code": c} for s, v, c in sorted(added)])
    if "$added$" in added_json:
        sys.exit("an added code contains $added$")
    script = (
        "SELECT a.series, a.version, a.code, s.status "
        f"FROM json_to_recordset($added${added_json}$added$) AS a(series TEXT, version TEXT, code TEXT) "
        "JOIN vocabularies_series vs ON vs.name = a.series AND vs.version = a.version "
        "JOIN codes c ON c.vocabulary_id = vs.vocabulary_id AND c.code = a.code "
        "JOIN codes_status s USING (code_id);\n"
    )
    return {(series, version, code): status for series, version, code, status in psql(db, script)}


def code_versions_stats(code_versions):
    """(vocabulary, codes, versions) for each vocabulary of a CodeVersions"""
    for voc_id, codes in code_versions.items():
        yield voc_id, len(codes), sum(len(versions) for versions in codes.values())


def migration_kind(kind):
    if kind not in MIGRATION_KINDS:
        print(f"migration kind {kind} not in MIGRATION_KINDS", file=sys.stderr)
        MIGRATION_KINDS[kind] = kind
    return MIGRATION_KINDS[kind]


def migration_rows(change):
    """(kind, vocabulary, codes, versions) of a migration change"""
    kind = migration_kind(change["kind"])
    if "codes" in change and isinstance(change["codes"], dict):
        for voc_id, codes, versions in code_versions_stats(change["codes"]):
            yield kind, voc_id, codes, versions
    elif kind == "vocabulary:dropped":
        yield kind, change["vocId"], change["codes"], None
    elif kind == "concept:customDissolved":
        yield kind, "", change["count"], None
    elif kind == "vocabulary:merged":
        yield kind, change["series"], None, None
    elif "codeId" in change:
        yield kind, change["vocId"], 1, len(change.get("versions", [])) or None
    else:
        yield kind, change.get("vocId", ""), None, None


def format_origin(origin):
    if origin["origin"] == "umls":
        return origin["release"]
    if origin["origin"] == "non-umls":
        return f"revision {origin['revision']}"
    return origin["origin"]


def version_updates(updates):
    """The updates of the versions, an added and a dropped version of the same
    vocabulary as one changed version"""
    added, dropped = defaultdict(int), defaultdict(int)
    for update in updates:
        if update["kind"] == "added":
            added[update["vocId"]] += 1
        elif update["kind"] == "dropped":
            dropped[update["vocId"]] += 1
        elif update["kind"] == "origin":
            yield f"origin:{format_origin(update['from'])}", update["vocId"]
        else:
            yield update["kind"], update["vocId"]
    for voc_id in sorted(added.keys() | dropped.keys()):
        changed = min(added[voc_id], dropped[voc_id])
        yield from [("changed", voc_id)] * changed
        yield from [("added", voc_id)] * (added[voc_id] - changed)
        yield from [("dropped", voc_id)] * (dropped[voc_id] - changed)


def remap_rows(report, statuses):
    for update in report["updates"]:
        if "version" not in update:
            yield f"vocabulary:{update['kind']}", update["vocId"], None, None
    for kind, voc_id in version_updates(u for u in report["updates"] if "version" in u):
        yield f"version:{kind}", voc_id, None, None
    for kind in REMAP_CODE_LISTS:
        for code in report.get(kind, []):
            if kind == "added":
                status = statuses.get((code["vocId"], code["versions"][0], code["codeId"]), "missing")
                subject_kind = f"code:added:{status}"
            else:
                subject_kind = f"code:{kind}"
            yield subject_kind, code["vocId"], 1, len(code["versions"])


def outcome(line):
    if line.get("error"):
        return "mapping:failed"
    if line.get("savedVersion") is not None:
        return "mapping:saved"
    return "mapping:not saved"


def read_reports(path, report, statuses):
    """(shortkey, report, kind, vocabulary, codes, versions) for each change"""
    with open(path) as f:
        for text in f:
            line = json.loads(text)
            shortkey = line["shortkey"]
            yield shortkey, report, outcome(line), "", None, None
            if report == "migration":
                rows = (row for change in line.get("migration") or [] for row in migration_rows(change))
            else:
                rows = remap_rows(line["remap"], statuses) if line.get("remap") else ()
            for row in rows:
                yield (shortkey, report, *row)


def add(stats, key, codes, versions):
    s = stats[key]
    s["entries"] += 1
    if codes is not None:
        s["codes"] = (s["codes"] or 0) + codes
    if versions is not None:
        s["versions"] = (s["versions"] or 0) + versions


def new_stats():
    return defaultdict(lambda: {"entries": 0, "codes": None, "versions": None})


def write(path, header, rows):
    with open(path, "w", newline="") as f:
        writer = csv.writer(f)
        writer.writerow(header)
        writer.writerows(rows)


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--migration", type=Path)
    parser.add_argument("--remap", type=Path)
    parser.add_argument("--db", default=os.environ.get("APP_DATABASE_URL", "comap-app"))
    parser.add_argument("--codes-db", default=os.environ.get("COMAP_DATABASE_URL", "comap-codes"))
    parser.add_argument("outdir", type=Path)
    args = parser.parse_args()
    if not args.migration and not args.remap:
        parser.error("give --migration, --remap or both")

    infos = mapping_infos(args.db)
    statuses = added_code_statuses(args.codes_db, args.remap) if args.remap else {}
    by_mapping, deleted = new_stats(), set()
    for path, report in ((args.migration, "migration"), (args.remap, "remap")):
        if path:
            for shortkey, report, kind, voc_id, codes, versions in read_reports(path, report, statuses):
                if infos.get(shortkey, {}).get("status") == "DELETED":
                    deleted.add(shortkey)
                else:
                    add(by_mapping, (shortkey, report, kind, voc_id), codes, versions)
    if deleted:
        print(f"ignored {len(deleted)} deleted mappings", file=sys.stderr)

    missing = {key[0] for key in by_mapping} - infos.keys()
    if missing:
        print(f"{len(missing)} mappings not in {args.db}, project {UNKNOWN_PROJECT}", file=sys.stderr)

    by_project, project_mappings = new_stats(), defaultdict(set)
    global_, global_mappings = new_stats(), defaultdict(set)
    for (shortkey, report, kind, voc_id), s in by_mapping.items():
        project = infos.get(shortkey, {}).get("project", UNKNOWN_PROJECT)
        for stats, mappings, key in (
            (by_project, project_mappings, (project, report, kind, voc_id)),
            (global_, global_mappings, (report, kind, voc_id)),
        ):
            t = stats[key]
            t["entries"] += s["entries"]
            for column in ("codes", "versions"):
                if s[column] is not None:
                    t[column] = (t[column] or 0) + s[column]
            mappings[key].add(shortkey)

    def values(s):
        return ["" if s[c] is None else s[c] for c in STAT_COLUMNS]

    args.outdir.mkdir(parents=True, exist_ok=True)
    columns = ["report", "kind", "vocabulary"]
    write(args.outdir / "global.csv", columns + ["mappings"] + STAT_COLUMNS,
          ([*key, len(global_mappings[key]), *values(s)] for key, s in sorted(global_.items())))
    write(args.outdir / "by_project.csv", ["project"] + columns + ["mappings"] + STAT_COLUMNS,
          ([*key, len(project_mappings[key]), *values(s)] for key, s in sorted(by_project.items())))

    def mapping_key(item):
        (shortkey, *rest), _ = item
        info = infos.get(shortkey, {})
        return info.get("project", UNKNOWN_PROJECT), info.get("mapping", ""), shortkey, *rest

    write(args.outdir / "by_mapping.csv", ["project", "mapping", "shortkey"] + columns + STAT_COLUMNS,
          ([*mapping_key(item)[:3], *item[0][1:], *values(item[1])]
           for item in sorted(by_mapping.items(), key=mapping_key)))


if __name__ == "__main__":
    main()
