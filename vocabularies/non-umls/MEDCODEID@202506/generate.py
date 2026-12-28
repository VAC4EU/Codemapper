#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.12"
# dependencies = ["non-umls", "polars"]
#
# [tool.uv.sources]
# non-umls = { path = "../non_umls", editable = true }
# ///

"""The CPRD Aurum medical dictionary"""

import sys
from pathlib import Path

import polars as pl

from non_umls import (
    Alignment,
    AssignTargets,
    Manual,
    build_hierarchy,
    parents_from_targets,
    run,
    start_targets,
)

VERSION = "202506"

HERE = Path(__file__).parent
SOURCE = HERE / ".." / ".." / ".." / "data" / "CPRD" / f"CPRD_CodeBrowser_{VERSION}_Aurum" / "CPRDAurumMedical.txt"

COLUMNS = {
    'MedCodeId': 'code',
    'Term': 'term',
}


def read_dictionary() -> pl.DataFrame:
    if not SOURCE.exists():
        sys.exit(f"{SOURCE.name} is missing: the CPRD Aurum code browser {VERSION} "
                 f"is not public, download it to {SOURCE.parent}")
    return pl.read_csv(SOURCE, infer_schema=False, separator='\t', quote_char=None)


def codes() -> pl.DataFrame:
    return read_dictionary().rename(COLUMNS)


def align(codes: pl.DataFrame, manual: Manual, assign_targets: AssignTargets) -> Alignment:
    snomed = assign_targets["SNOMEDCT_US@2025_09_01"]

    targets = (
        start_targets(codes, manual)
        .match_codes(snomed.codes, on="SnomedCTConceptId", step="CPRD Aurum SNOMED mapping")
        # SCTID partition 10: namespaced extension concepts
        .keep(
            codes.filter(pl.col("SnomedCTConceptId").str.contains(r"10.$")),
            step="SNOMED extension concept, absent from SNOMEDCT_US",
        )
        .table()
    )
    parents = parents_from_targets(targets, snomed.parents)
    hierarchy = build_hierarchy(codes.join(parents, on="code", how="anti")["code"], parents)

    return Alignment(hierarchy=hierarchy, targets=targets)


if __name__ == "__main__":
    run(codes, align)
