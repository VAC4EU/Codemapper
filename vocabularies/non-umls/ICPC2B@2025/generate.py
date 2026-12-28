#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.12"
# dependencies = ["non-umls", "polars", "fastexcel"]
#
# [tool.uv.sources]
# non-umls = { path = "../non_umls", editable = true }
# ///

"""The Norwegian ICPC-2B code register, with its map to ICD-10"""

import sys
from pathlib import Path

import fastexcel
import polars as pl

from non_umls import Alignment, AssignTargets, Manual, build_hierarchy, run, start_targets

VERSION = "2025"

HERE = Path(__file__).parent
SOURCE = HERE / ".." / ".." / ".." / "data" / f"Fil.5.{VERSION}.-.ICPC-2B.beriket.koderegister.Excel (2).xlsx"

COLUMNS = {
    "ICPC-2B kode": "code",
    "Kodetekst": "term",
    "ICPC-2 foreldrekode": "icpc2",
    "ICD-10 kode": "icd10",
    "Tilhørighet": "origin",
    "Synonymer": "synonyms",
}

# Tilhørighet: where the term comes from. A term taken from ICD-10 is the title
# of its ICD-10 code, a term of the thesaurus is classified under it, and an
# ICPC-2 title overlaps it either way.
RELATIONS = {
    "ICD-10": "exact",
    "TERM": "narrower",
    "ICPC-2": None,
}

def codes() -> pl.DataFrame:
    if not SOURCE.exists():
        sys.exit(f"{SOURCE.name} is missing: download the ICPC-2B code register "
                 f"{VERSION} from Helsedirektoratet to {SOURCE.parent}")
    df = fastexcel.read_excel(SOURCE).load_sheet(0).to_polars()
    return df.rename(lambda name: COLUMNS[name.strip()]).with_columns(pl.all().str.strip_chars())


def align(codes: pl.DataFrame, manual: Manual, assign_targets: AssignTargets) -> Alignment:
    icd10 = assign_targets["ICD10@2019"].codes
    icpc2 = assign_targets["ICPC2EENG@200203"].codes

    # The register names the ICPC-2 code, whose title is the .0000 code
    parents = codes.select("code", parent=pl.col("icpc2") + ".0000").filter(
        pl.col("code") != pl.col("parent")
    )
    roots = codes.filter(pl.col("code").str.ends_with(".0000"))
    hierarchy = build_hierarchy(roots["code"], parents)

    mapped = codes.with_columns(
        relation=pl.col("origin").replace_strict(RELATIONS),
        # The Norwegian subdivisions of an ICD-10 code (M79.09, I21.4a) reduced
        # to the WHO category they extend
        icd10_category=pl.col("icd10").str.extract(r"^([A-Z][0-9]{2}\.[0-9])[0-9a-z]+$"),
    )
    targets = (
        start_targets(codes, manual)
        .match_codes(
            icd10,
            on="icd10",
            table=mapped,
            relation=pl.col("relation"),
            step="ICPC-2B to ICD-10 map",
        )
        .match_codes(
            icd10,
            on="icd10_category",
            table=mapped,
            relation="narrower",
            step="ICPC-2B to ICD-10 map, reduced to the WHO category",
        )
        .match_codes(icpc2, on="icpc2", relation="narrower", step="ICPC-2 code of the term")
        .table()
    )

    return Alignment(hierarchy=hierarchy, targets=targets)


if __name__ == "__main__":
    run(codes, align)
