#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.12"
# dependencies = ["non-umls", "polars"]
#
# [tool.uv.sources]
# non-umls = { path = "../non_umls", editable = true }
# ///

"""The NHS data migration mapping tables. A code without a term in the NHS
tables takes the preferred term of the CPRD Aurum dictionary, or else that of
terms.csv."""

import sys
from pathlib import Path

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

VERSION = "20200401"

HERE = Path(__file__).parent
DATA = HERE / ".." / ".." / ".." / "data" / "nhs_datamigration" / "Mapping Tables" / "Updated"
CROSSWALK = DATA / "Clinically Assured" / f"rctctv3map_uk_{VERSION}000001.txt"
TERMS = DATA / "Not Clinically Assured" / f"rctermsctmap_uk_{VERSION}000001.txt"
CPRD = HERE / ".." / ".." / ".." / "data" / "CPRD" / "CPRD_CodeBrowser_202506_Aurum" / "CPRDAurumMedical.txt"
MANUAL_TERMS = HERE / "terms.csv"

# Codes without a term in any source
DROPPED = [
    # Sexual orientation, mapped to CTV3 XaWSA (not in RCD@1999) and the UK
    # SNOMED concept 729951000000104 (not in SNOMEDCT_US); neither the NHS
    # tables nor CPRD have a term
    "13m3.",
]


def read_tsv(path: Path) -> pl.DataFrame:
    # terms contain bare `"`, so quoting must be disabled.
    return pl.read_csv(path, separator="\t", quote_char=None, infer_schema=False)


def read_pairs(crosswalk: Path) -> pl.DataFrame:
    # `rctctv3map` is the crosswalk V2_CONCEPTID -> CTV3_CONCEPTID (Read v3 /
    # RCD). A V2 code may map to several CTV3 codes; clinically assured ones
    # first.
    return (
        read_tsv(crosswalk)
        .sort("IS_ASSURED", descending=True, maintain_order=True)
        .unique(["V2_CONCEPTID", "CTV3_CONCEPTID"], keep="first", maintain_order=True)
        .select(
            pl.col("V2_CONCEPTID").alias("code"),
            pl.col("CTV3_CONCEPTID").alias("ctv3"),
        )
        .filter(~pl.col("code").is_in(DROPPED))
    )


def read_codes(pairs: pl.DataFrame, terms: Path) -> pl.DataFrame:
    # `rctermsctmap` gives the V2 terms.
    term = (
        read_tsv(terms)
        .unique("ReadCode", keep="first", maintain_order=True)
        .select(
            pl.col("ReadCode").alias("code"),
            pl.col("Term").alias("term"),
        )
    )
    codes = (
        pairs.select("code")
        .unique(maintain_order=True)
        .join(term, on="code", how="left")
        .join(read_cprd_terms(), on="code", how="left")
        .join(read_manual_terms(), on="code", how="left")
        .select(
            "code",
            pl.col("code").str.strip_chars_end(".").alias("code_trimmed"),
            pl.coalesce("term", "cprd_term", "manual_term", pl.lit("")).alias("term"),
        )
    )
    termless = codes.filter(pl.col("term") == "")["code"].to_list()
    if termless:
        sys.exit(f"{len(termless)} codes without a term: {', '.join(termless)}; "
                 "add them to terms.csv or DROPPED")
    return codes


def read_cprd_terms() -> pl.DataFrame:
    # CleansedReadCode is the Read code with a term suffix, 00 for the
    # preferred term.
    if not CPRD.exists():
        sys.exit(f"{CPRD.name} is missing: the CPRD Aurum code browser "
                 f"is not public, download it to {CPRD.parent}")
    return (
        read_tsv(CPRD)
        .filter(pl.col("CleansedReadCode").str.ends_with("00"))
        .select(
            pl.col("CleansedReadCode").str.slice(0, 5).alias("code"),
            pl.col("Term").alias("cprd_term"),
        )
        .unique("code", keep="first", maintain_order=True)
    )


def read_manual_terms() -> pl.DataFrame:
    return pl.read_csv(MANUAL_TERMS, infer_schema=False).select(
        "code", pl.col("term").alias("manual_term")
    )


def codes() -> pl.DataFrame:
    pairs = read_pairs(CROSSWALK)
    return read_codes(pairs, TERMS).join(
        pairs.group_by("code", maintain_order=True).agg("ctv3"), on="code", how="left"
    )


def align(codes: pl.DataFrame, manual: Manual, assign_targets: AssignTargets) -> Alignment:
    parents = prefix_parents(codes, "code_trimmed")

    # The crosswalk is stated against CTV3 as of VERSION, so it names codes that
    # RCD@1999 does not have
    rcd = assign_targets["RCD@1999"]
    crosswalk = codes.select("code", "ctv3").explode("ctv3")
    targets = (
        start_targets(codes, manual)
        .match_codes(rcd.codes, on="ctv3", table=crosswalk, step="Read v2 to CTV3 crosswalk")
        .match_terms(rcd.terms, step="Same term in RCD@1999")
        .table()
    )

    return Alignment(
        hierarchy=build_hierarchy(codes.join(parents, on="code", how="anti")["code"], parents),
        targets=targets,
    )


if __name__ == "__main__":
    run(codes, align)
