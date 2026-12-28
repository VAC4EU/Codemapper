#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.12"
# dependencies = ["non-umls", "polars", "fastexcel"]
#
# [tool.uv.sources]
# non-umls = { path = "../non_umls", editable = true }
# ///

"""The IARC ICD-O-3.2 morphology spreadsheet"""

from pathlib import Path

import fastexcel
import polars as pl

from non_umls import Alignment, AssignTargets, Manual, build_hierarchy, run, start_targets

VERSION = "3.2"

HERE = Path(__file__).parent
SOURCE = HERE / ".." / ".." / ".." / "data" / f"Copy-of-ICD-O-{VERSION}_MFin_17042019_web.xls"


def code_references() -> pl.Expr:
    # `Code reference` points at the ICD-10 topography:
    # "(C50._, C51.9)" -> "C50,C51.9"
    return (
        pl.col("Code reference")
        .str.strip_chars("() ")
        .str.split(", ")
        .list.eval(pl.element().str.replace(r"\._$", ""))
        .list.join(",")
    )


def read_codes(path: Path) -> pl.DataFrame:
    # The spreadsheet lists one "Preferred" row per code plus "Synonym"/"Related"
    # rows and level headers ("1", "2", "3"); we keep the preferred rows.
    #
    # Read through fastexcel rather than `pl.read_excel`, which wraps the same
    # engine but reaches it via its own deprecated `from_arrow` and warns about
    # it (polars 1.43).
    df = fastexcel.read_excel(path).load_sheet(0, header_row=1).to_polars()
    return (
        df.filter(pl.col("Level") == "Preferred")
        .select(
            pl.col("ICDO3.2").alias("code"),
            pl.col("Term").alias("term"),
            pl.col("obs").fill_null("").alias("obs"),
            code_references().alias("code_references"),
        )
        .unique("code", keep="first", maintain_order=True)
    )


# In order of priority
TARGETS = [
    "SNOMEDCT_US@2025_09_01",
    "ICD10CM@2026",
    "ICD10@2019",
    "ICPC2P@2005",
    "ICD10AE@1998",
    "ICD9CM@2014",
    "MDR@27.0",
    "SNM@2",
    "MTHICD9@2014",
]


def codes() -> pl.DataFrame:
    return read_codes(SOURCE)


def align(codes: pl.DataFrame, manual: Manual, assign_targets: AssignTargets) -> Alignment:
    targets = start_targets(codes, manual)
    for vocabulary in TARGETS:
        targets = targets.match_terms(
            assign_targets[vocabulary].terms, step=f"Same term in {vocabulary}"
        )
    return Alignment(hierarchy=build_hierarchy(codes["code"]), targets=targets.table())


if __name__ == "__main__":
    run(codes, align)
