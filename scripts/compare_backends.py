"""Compare the latest revisions of the mappings in the old and the new backend.

    CODEMAPPER_USER=… CODEMAPPER_PASSWORD=… python3 scripts/compare_backends.py [PROJECT…]

The code lists CSVs, with descendants only in DEFAULT_DESCENDANTS like the
download dialog except IGNORED_DESCENDANTS, and the revisions are cached in
OUT/{old,new}/PROJECT/SHORTKEY.{csv,json}. Codes are identified by vocabulary
series and code. The code lists are compared with the direct codes only
("direct") and with their descendants ("expanded"). The changed codes are
written to OUT/changes.csv, their number per mapping to OUT/measures.csv, and
per folder and coding system, and per folder in all coding systems ("all"), the
number of codes, of unique codes across the mappings, and of mappings to
OUT/summary.csv:

- codes_lost: codes of the old code list that are not in the new one, except
  the UMLS placeholder NOCODE, which the remap drops
- codes_added: codes of the new code list that are not in the old one
- tags_changed: codes in both code lists with different tags
- custom_added, custom_lost: codes in both code lists that are custom
  in the revision of only the new or the old mapping, not per view, because
  the old backend cannot list a custom code as a descendant
"""

import argparse, collections, re, concurrent.futures, csv, http.cookiejar, json, os, sys
import urllib.error, urllib.parse, urllib.request
from collections.abc import Callable
from typing import Any, NamedTuple

csv.field_size_limit(10**9)

OLD = "http://localhost:8080/CodeMapper/rest"
NEW = "http://localhost:3000"
TIMEOUT = 600
NO_CODE = "NOCODE"

# frontend/src/app/mapping/download-dialog/download-dialog.component.ts
DEFAULT_DESCENDANTS = [
    "ICD10", "ICD10CM", "ICD10DA", "ICD9CM", "MTHICD9", "ICD9PROC", "ICD9PCS", "ATC", "RCD", "RCD2",
]

PROJECTS = ["Main_VAC4EU_Codelist_Library", "Pregnancy Algorithm Codelists"]

# Versions of the descendants that are ignored, all if None, because the old
# backend has none
IGNORED_DESCENDANTS: dict[str, set[str] | None] = {"RCD2": None, "ICD10": {"2019"}}

# Vocabularies of the old backend that are a version of a series in the new one
OLD_VERSIONS: dict[str, tuple[str, str | None]] = {
    "ICD10_2019": ("ICD10", "2019"),
    "ICDO3": ("ICDO3", None),
}

def series(voc: str) -> str:
    return OLD_VERSIONS[voc][0] if voc in OLD_VERSIONS else normalize_vocabulary(voc)


def normalize_vocabulary(voc: str) -> str:
    """normalize_vocabulary in crates/comap-app/src/migration/from_v1.rs"""
    name = re.sub(r"[^A-Z0-9.]+", "_", re.sub(r"^[^A-Za-z0-9]+", "", voc).upper())
    return name.rstrip("_")


class Code(NamedTuple):
    coding_system: str
    code: str


class CodeList(NamedTuple):
    """Tags by code"""

    direct: dict[Code, set[str]]
    descendants: dict[Code, set[str]]


class Diff(NamedTuple):
    code: Code
    old: str
    new: str


class Change(NamedTuple):
    measure: str
    diff: Diff


VIEWS = ["direct", "expanded"]

class Backend:
    def __init__(self, name: str, base: str, login_path: str, api: str, csv_path: str) -> None:
        self.name = name
        self.base = base
        self.login_path = login_path
        self.api = base + api
        self.csv_url = base + csv_path
        self.cookies = http.cookiejar.CookieJar()
        self.opener = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(self.cookies))

    def request(self, url: str, form: dict[str, Any] | None = None, as_json: bool = False) -> str:
        headers = {}
        if form is None:
            data = None
        elif as_json:
            data = json.dumps(form).encode()
            headers["Content-Type"] = "application/json"
        else:
            data = urllib.parse.urlencode(form, doseq=True).encode()
        with self.opener.open(urllib.request.Request(url, data=data, headers=headers), timeout=TIMEOUT) as res:
            body: bytes = res.read()
            return body.decode()

    def get(self, path: str) -> Any:
        return json.loads(self.request(f"{self.api}/{path}"))

    def login(self, username: str, password: str) -> None:
        result = json.loads(self.request(self.base + self.login_path, {"username": username, "password": password}))
        if not result["success"]:
            sys.exit(f"{self.name}: login failed: {result.get('error')}")
        for cookie in self.cookies:
            cookie.secure = False  # the new backend's session cookie is Secure, also over http

    def mappings(self, project: str) -> dict[str, tuple[str, int]]:
        """Shortkey -> (variable name, latest version)"""
        project = urllib.parse.quote(project, safe="")
        revisions = self.get(f"projects/{project}/latest-mapping-revisions")
        result: dict[str, tuple[str, int]] = {}
        for m in self.get(f"projects/{project}/mappings"):
            if m["mappingShortkey"] in revisions:
                meta = m.get("meta") or {}
                name = "_".join(v for v in (meta.get("system"), m["mappingName"], meta.get("type")) if v)
                result[m["mappingShortkey"]] = name, revisions[m["mappingShortkey"]]["version"]
        return result

    def codelist(self, project: str, shortkey: str) -> str:
        if self.name == "old":
            form: dict[str, Any] = {
                "project": project,
                "mappings": shortkey,
                "content": "codelist",
                "filename": shortkey,
                "filterDescendants": "true",
                "descendantCodingSystems": DEFAULT_DESCENDANTS,
            }
            return self.request(self.csv_url, form)
        form = {
            "project": project,
            "mappings": [shortkey],
            "content": "codelist",
            "filename": shortkey,
            "filterDescendants": True,
            "descendantCodingSystems": DEFAULT_DESCENDANTS,
        }
        return self.request(self.csv_url, form, as_json=True)

    def revision(self, shortkey: str, version: int) -> str:
        if self.name == "old":
            return self.request(f"{self.api}/mapping/{shortkey}/latest-revision")
        # latest-revision returns the raw revision, which is not migrated
        return self.request(f"{self.api}/mappings/{shortkey}/revision/{version}")


def download(fetch: Callable[[], str], path: str, force: bool) -> str | None:
    """The error, if any"""
    if os.path.exists(path) and not force:
        return None
    try:
        content = fetch()
        error = None if content else "empty response"  # the old backend answers 200 on errors
    except urllib.error.HTTPError as e:
        error = f"HTTP {e.code} {e.read().decode()[:200]}".strip()
    except OSError as e:
        error = str(e) or type(e).__name__
    if error:
        if os.path.exists(path):
            os.remove(path)
        return error
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as f:
        f.write(content)
    return None


def ignored_descendant(row: dict[str, str]) -> bool:
    voc = series(row["coding_system"])
    if voc not in IGNORED_DESCENDANTS:
        return False
    ignored = IGNORED_DESCENDANTS[voc]
    if ignored is None:
        return True
    if "code_versions" in row:
        versions = row["code_versions"].split("+")
    else:
        _, version = OLD_VERSIONS.get(row["coding_system"], (voc, None))
        versions = [version] if version else []
    return bool(versions) and all(v in ignored for v in versions)


def read_codelist(path: str) -> CodeList:
    direct: dict[Code, set[str]] = collections.defaultdict(set)
    descendants: dict[Code, set[str]] = collections.defaultdict(set)
    with open(path, newline="") as f:
        for r in csv.DictReader(f):
            if None in r or None in r.values():
                print(f"malformed row: {path}:{r}", file=sys.stderr)
                continue
            voc = series(r["coding_system"])
            if r["origin"].startswith("Desc:"):
                if voc not in DEFAULT_DESCENDANTS or ignored_descendant(r):
                    continue
                tags = descendants[Code(voc, r["code"])]
            else:
                tags = direct[Code(voc, r["code"])]
            tags.update(t for t in r["tags"].replace("multiple:", "").split("+") if t and t != "none")
    return CodeList(direct, descendants)


# merge direct and descendants tags
def expand(codelist: CodeList) -> dict[Code, set[str]]:
    result = {k: set(tags) for k, tags in codelist.descendants.items()}
    for k, tags in codelist.direct.items():
        result.setdefault(k, set()).update(tags)
    return result


def read_mapping(path: str, old: bool) -> Any:
    with open(path) as f:
        data = json.load(f)
    return json.loads(data["mappingJson"]) if old else data["mapping"]


def custom_codes(mapping: Any, old: bool) -> set[Code]:
    return {
        Code(series(voc), id)
        for voc, codes in mapping["codes"].items()
        for id, code in codes.items()
        if (code["custom"] if old else code.get("custom") is not None)
    }


def join(values: set[str]) -> str:
    return "+".join(sorted(values))


class Comparison:
    def __init__(
        self,
        old_tags: dict[Code, set[str]],
        new_tags: dict[Code, set[str]],
        old_custom: set[Code],
        new_custom: set[Code],
    ) -> None:
        self.old_tags, self.new_tags = old_tags, new_tags
        self.old_custom, self.new_custom = old_custom, new_custom
        self.in_both = old_tags.keys() & new_tags.keys()

    def codes_lost(self) -> list[Diff]:
        return [
            Diff(k, join(self.old_tags[k]), "")
            for k in sorted(self.old_tags.keys() - self.new_tags.keys())
            if k.code != NO_CODE
        ]

    def codes_added(self) -> list[Diff]:
        return [
            Diff(k, "", join(self.new_tags[k]))
            for k in sorted(self.new_tags.keys() - self.old_tags.keys())
        ]

    def tags_changed(self) -> list[Diff]:
        return [
            Diff(k, join(self.old_tags[k]), join(self.new_tags[k]))
            for k in sorted(self.in_both)
            if self.old_tags[k] != self.new_tags[k]
        ]

    def custom_added(self) -> list[Diff]:
        return [
            Diff(k, "", "")
            for k in sorted(self.in_both & self.new_custom - self.old_custom)
        ]

    def custom_lost(self) -> list[Diff]:
        return [
            Diff(k, "", "")
            for k in sorted(self.in_both & self.old_custom - self.new_custom)
        ]


type Measure = Callable[[Comparison], list[Diff]]

# Reported per view
VIEW_MEASURES: list[Measure] = [Comparison.codes_lost, Comparison.codes_added, Comparison.tags_changed]

# Reported once, the same in both views
CUSTOM_MEASURES: list[Measure] = [Comparison.custom_added, Comparison.custom_lost]

MEASURE_NAMES = [
    *(f"{m.__name__}_{view}" for m in VIEW_MEASURES for view in VIEWS),
    *(m.__name__ for m in CUSTOM_MEASURES),
]


def compare(old_csv: str, new_csv: str, old_json: str, new_json: str) -> list[Change]:
    old_list, new_list = read_codelist(old_csv), read_codelist(new_csv)
    old_custom = custom_codes(read_mapping(old_json, True), True)
    new_custom = custom_codes(read_mapping(new_json, False), False)
    direct = Comparison(old_list.direct, new_list.direct, old_custom, new_custom)
    expanded = Comparison(expand(old_list), expand(new_list), old_custom, new_custom)
    return [
        *(
            Change(f"{m.__name__}_{view}", diff)
            for m in VIEW_MEASURES
            for view, c in zip(VIEWS, (direct, expanded), strict=True)
            for diff in m(c)
        ),
        *(Change(m.__name__, diff) for m in CUSTOM_MEASURES for diff in m(expanded)),
    ]


ALL = "all"


def summary(
    changes: list[tuple[str, str, str, Change]], folders: list[str]
) -> list[tuple[str, str, str, int, int, int]]:
    # (folder, measure) -> (shortkey, code)
    codes: dict[tuple[str, str], list[tuple[str, Code]]] = collections.defaultdict(list)
    for folder, _, shortkey, change in changes:
        codes[folder, change.measure].append((shortkey, change.diff.code))
    rows = []
    for folder in folders:
        for measure in MEASURE_NAMES:
            c = codes[folder, measure]
            for voc in [ALL, *sorted({code.coding_system for _, code in c})]:
                cv = [(s, code) for s, code in c if voc in (ALL, code.coding_system)]
                unique = len({code for _, code in cv})
                rows.append((folder, measure, voc, len(cv), unique, len({s for s, _ in cv})))
    return rows


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("projects", nargs="*", default=PROJECTS)
    parser.add_argument("--old", default=OLD)
    parser.add_argument("--new", default=NEW)
    parser.add_argument("--out", default="scripts/compare_backends/")
    parser.add_argument("--force", action="store_true", help="download cached files again")
    parser.add_argument("--jobs", type=int, default=4)
    args = parser.parse_args()

    old = Backend("old", args.old, "/authentification/login", "/persistency", "/code-mapper/code-lists-csv")
    new = Backend("new", args.new, "/session", "", "/mappings/code-lists-csv")
    try:
        username, password = os.environ["CODEMAPPER_USER"], os.environ["CODEMAPPER_PASSWORD"]
    except KeyError:
        sys.exit("set CODEMAPPER_USER and CODEMAPPER_PASSWORD")
    for backend in old, new:
        backend.login(username, password)

    rows: list[dict[str, str | int]] = []
    # (folder, variable, shortkey, change)
    changes: list[tuple[str, str, str, Change]] = []
    projects = args.projects
    for project in projects:
        olds, news = old.mappings(project), new.mappings(project)
        print(f"# {project}: old={len(olds)} new={len(news)} mappings", file=sys.stderr)

        def path(b: Backend, s: str, ext: str) -> str:
            return os.path.join(args.out, b.name, project, f"{s}.{ext}")

        tasks = [
            (b, s, ext, versions[s][1])
            for s in olds.keys() & news.keys()
            for b, versions in ((old, olds), (new, news))
            for ext in ("csv", "json")
        ]

        def fetch(task: tuple[Backend, str, str, int]) -> str | None:
            b, s, ext, version = task
            if ext == "csv":
                return download(lambda: b.codelist(project, s), path(b, s, ext), args.force)
            return download(lambda: b.revision(s, version), path(b, s, ext), args.force)

        with concurrent.futures.ThreadPoolExecutor(args.jobs) as pool:
            results = pool.map(fetch, tasks)
            errors: dict[str, list[str]] = collections.defaultdict(list)
            for (b, s, ext, _), error in zip(tasks, results):
                if error:
                    errors[s].append(f"{b.name} {ext}: {error}")

        for s in sorted({**news, **olds}, key=lambda s: (news.get(s) or olds[s])[0]):
            name = (news.get(s) or olds[s])[0]
            row: dict[str, str | int] = {"folder": project, "variable": name, "shortkey": s}
            if s not in olds or s not in news:
                row["error"] = f"only in {'old' if s in olds else 'new'}"
            elif errors[s]:
                row["error"] = "; ".join(errors[s])
            else:
                mapping_changes = compare(
                    path(old, s, "csv"), path(new, s, "csv"), path(old, s, "json"), path(new, s, "json")
                )
                counts = collections.Counter(c.measure for c in mapping_changes)
                row.update({m: counts[m] for m in MEASURE_NAMES})
                changes += [(project, name, s, c) for c in mapping_changes]
            print(f"{project}/{name}: {', '.join(f'{k}={v}' for k, v in row.items() if k in MEASURE_NAMES or k == 'error')}", file=sys.stderr)
            rows.append(row)

    os.makedirs(args.out, exist_ok=True)
    with open(os.path.join(args.out, "measures.csv"), "w", newline="") as f:
        measures = csv.DictWriter(f, ["folder", "variable", "shortkey", *MEASURE_NAMES, "error"])
        measures.writeheader()
        measures.writerows(rows)
    with open(os.path.join(args.out, "changes.csv"), "w", newline="") as f:
        writer = csv.writer(f)
        writer.writerow(["folder", "variable", "shortkey", "change", "coding_system", "code", "old", "new"])
        writer.writerows(
            (folder, variable, shortkey, c.measure, *c.diff.code, c.diff.old, c.diff.new)
            for folder, variable, shortkey, c in changes
        )
    with open(os.path.join(args.out, "summary.csv"), "w", newline="") as f:
        writer = csv.writer(f)
        writer.writerow(["folder", "measure", "coding_system", "codes", "unique_codes", "mappings"])
        writer.writerows(summary(changes, projects))
    print(f"wrote {args.out}/measures.csv, changes.csv and summary.csv", file=sys.stderr)


if __name__ == "__main__":
    main()
