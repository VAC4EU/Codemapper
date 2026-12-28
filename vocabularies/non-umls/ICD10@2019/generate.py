#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.12"
# dependencies = ["non-umls", "polars", "fastexcel"]
#
# [tool.uv.sources]
# non-umls = { path = "../non_umls", editable = true }
# ///

"""The WHO ICD-10 ClaML release and the WHO map to MedDRA"""

import re
import shutil
import sys
import urllib.request
import xml.etree.ElementTree as ElementTree
import zipfile
from collections import defaultdict
from pathlib import Path

import fastexcel
import polars as pl

from non_umls import (
    Alignment,
    AssignTargets,
    Manual,
    build_hierarchy,
    prefix_parents,
    run,
    start_targets,
)

ICD10_VERSION = "2019"
MDR_VERSION = "27.0"

HERE = Path(__file__).parent
RESOURCES = HERE / "resources"

# The ClaML release, unlike the metadata one, carries the COVID-19 emergency
# codes U08-U49 that were added to the 2019 version.
CLAML_ZIP = f"icd10{ICD10_VERSION}en.xml.zip"
CLAML_URL = f"https://icdcdn.who.int/icd10/claml/{CLAML_ZIP}"
CLAML_RAW = f"icd10{ICD10_VERSION}en.xml"

MAPPING_RAW = f"icd-10-to-meddra-{MDR_VERSION}-map---june-2024-codes-only.xlsx"
MAPPING_URL = (
    "https://cdn.who.int/media/docs/default-source/classification/icd/icd-10/" + MAPPING_RAW
)

MAPPING_COLUMNS = [
    ("code", "ICD-10 Code 2019 International Core Version"),
    ("target_code", f"Mapped MedDRA LLT Code\nv{MDR_VERSION}"),
    ("relation", "Map Attribute"),
]

MAPPING_RELATIONS = {
    "Equivalent": "exact",
    "Loss of Information": "narrower",
    "Unmapped": None,
}

CODE = re.compile(r"^[A-Z][0-9]{2}(\.[0-9]{1,2})?$")


def fetch(url: str, target: Path) -> None:
    """Downloads once, so re-running the conversion does not re-fetch."""
    if target.exists():
        return
    target.parent.mkdir(parents=True, exist_ok=True)
    print(f"downloading {target.name}", file=sys.stderr)
    # The WHO CDN refuses the default urllib user agent.
    request = urllib.request.Request(url, headers={"User-Agent": "comap"})
    with urllib.request.urlopen(request) as response, target.open("wb") as out:
        shutil.copyfileobj(response, out)


def extract(archive: Path, member: str, target: Path) -> None:
    if target.exists():
        return
    with zipfile.ZipFile(archive) as zip_file:
        target.write_bytes(zip_file.read(member))


def text(element: ElementTree.Element) -> str:
    # References are the dagger/asterisk cross-references printed alongside a
    # title, not part of it.
    parts = [element.text or ""]
    for child in element:
        if child.tag != "Reference":
            parts.append(text(child))
        parts.append(child.tail or "")
    return " ".join("".join(parts).split())


def label(element: ElementTree.Element, *kinds: str) -> str:
    rubrics = {rubric.get("kind"): rubric for rubric in element.findall("Rubric")}
    for kind in kinds:
        if kind in rubrics:
            return text(rubrics[kind].find("Label"))
    raise LookupError(f"{element.get('code')} has none of {kinds}")


def read_codes(path: Path) -> pl.DataFrame:
    root = ElementTree.parse(path).getroot()

    modifiers = defaultdict(list)
    for modifier_class in root.iter("ModifierClass"):
        modifiers[modifier_class.get("modifier")].append(
            (modifier_class.get("code"), label(modifier_class, "preferred"))
        )

    rows = []
    for class_ in root.iter("Class"):
        if class_.get("kind") != "category":
            continue
        code = class_.get("code")
        rows.append((code, label(class_, "preferredLong", "preferred")))
        title = label(class_, "preferred")
        for modified_by in class_.findall("ModifiedBy"):
            for suffix, subtitle in modifiers[modified_by.get("code")]:
                # A modifier declared on a three-character category with
                # undotted subdivisions is a fifth character for that
                # category's subcategories, which the tabular list leaves
                # unenumerated.
                if CODE.match(code + suffix):
                    rows.append((code + suffix, f"{title}: {subtitle}"))

    return pl.DataFrame(rows, schema=["code", "term"], orient="row")


def read_mapping(path: Path) -> pl.DataFrame:
    # Read through fastexcel rather than `pl.read_excel`, which wraps the same
    # engine but reaches it via its own deprecated `from_arrow` and warns about
    # it (polars 1.43).
    df = fastexcel.read_excel(path).load_sheet(0, header_row=1).to_polars()
    columns = [df.get_column(name).alias(column) for (column, name) in MAPPING_COLUMNS]
    return pl.DataFrame(columns).with_columns(
        pl.col("relation").replace(MAPPING_RELATIONS),
    )


def codes() -> pl.DataFrame:
    fetch(CLAML_URL, RESOURCES / CLAML_ZIP)
    fetch(MAPPING_URL, RESOURCES / MAPPING_RAW)
    extract(RESOURCES / CLAML_ZIP, CLAML_RAW, RESOURCES / CLAML_RAW)
    return read_codes(RESOURCES / CLAML_RAW)


def align(codes: pl.DataFrame, manual: Manual, assign_targets: AssignTargets) -> Alignment:
    # The map has some codes that the ClaML release does not have
    mapping = read_mapping(RESOURCES / MAPPING_RAW).join(codes, on="code", how="semi")
    roots = codes.filter(pl.col("code").str.contains(r"^[A-Z][0-9]{2}$"))["code"]
    parents = prefix_parents(codes)
    hierarchy = build_hierarchy(roots, parents)

    targets = (
        start_targets(codes, manual)
        .match_codes(
            assign_targets[f"MDR@{MDR_VERSION}"].codes,
            on="target_code",
            table=mapping,
            relation=pl.col("relation"),
            step=f"WHO ICD-10 to MedDRA {MDR_VERSION} map",
        )
        .keep(mapping.filter(pl.col("relation").is_null()), step="Unmapped in the WHO map")
        .keep(codes.filter(pl.col("code").str.starts_with("V")), step="Traffic accidents")
        .ignore(
            codes.filter(pl.col("term").str.starts_with("Emergency use of")),
            step="Emergency use",
        )
        .inherit(parents, step="Nearest ancestor")
        .table()
    )

    return Alignment(hierarchy=hierarchy, targets=targets)


if __name__ == "__main__":
    run(codes, align)
