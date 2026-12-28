#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.12"
# dependencies = ["non-umls", "polars"]
#
# [tool.uv.sources]
# non-umls = { path = "../non_umls", editable = true }
# ///

"""The diagnoses of the Danish SKS distribution"""

import datetime
import gzip
import shutil
import sys
import urllib.request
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

VERSION = "20260713"
URL = "https://filer.sundhedsdata.dk/sks/data/skscomplete/SKScomplete.txt"

HERE = Path(__file__).parent
ARCHIVE = HERE / f"SKSComplete@{VERSION}.txt.gz"
SOURCE = HERE / "resources" / "SKSComplete.txt"

# |   |                  |                       |                                     |           |
# diaDA493               199401012011102820111231Mycoplasma infektion uden specifikation                                                                                 001001      SKS     3

SKS_COLS = [
    ('prefix', (0, 4)),
    ('code',   (4, 23)),
    ('term',   (47, 167)),
]


def download() -> None:
    if ARCHIVE.exists():
        return
    today = datetime.date.today().strftime("%Y%m%d")
    if VERSION != today:
        sys.exit(f"{ARCHIVE.name} is missing and the URL is not versioned: "
                 f"downloading now would yield {today}, not {VERSION}")
    with urllib.request.urlopen(URL) as response:
        with gzip.open(ARCHIVE, 'wb') as f:
            shutil.copyfileobj(response, f)


def extract() -> None:
    if SOURCE.exists():
        return
    SOURCE.parent.mkdir(exist_ok=True)
    with gzip.open(ARCHIVE, 'rb') as src, open(SOURCE, 'wb') as dst:
        shutil.copyfileobj(src, dst)


def read_fwf(filename: Path) -> pl.DataFrame:
    with open(filename, encoding='iso-8859-1') as f:
        full_str = pl.Series('full_str', f.readlines())
    return (
        pl.DataFrame([
            full_str
            .str.slice(start, end-start)
            .str.strip_chars_end()
            .alias(name)
            for (name, (start, end)) in SKS_COLS
        ])
    )


def process(df: pl.DataFrame) -> pl.DataFrame:
    return (
        df
        .filter(pl.col('prefix') == 'diaD')
        .filter(pl.col('code') != "")
        .filter(~pl.col('code').str.starts_with('U'))
        .drop('prefix')
        .unique('code', keep='last', maintain_order=True)
        .with_columns(
            pl.when(pl.col('code').str.len_bytes() <= 3)
            .then(pl.col('code'))
            .otherwise(pl.concat_str([
                pl.col('code').str.slice(0, 3),
                pl.lit('.'),
                pl.col('code').str.slice(3),
            ]))
            .alias('code_dot')
        )
    )


def codes() -> pl.DataFrame:
    download()
    extract()
    return process(read_fwf(SOURCE))


def align(codes: pl.DataFrame, manual: Manual, assign_targets: AssignTargets) -> Alignment:
    icd10 = assign_targets["ICD10@1998"].codes  # TODO ICD10@2019
    icd10cm = assign_targets["ICD10CM@2026"].codes

    category = pl.col("code").str.contains(r"^[A-Z][0-9]{2}$")
    parents = prefix_parents(codes, "code_dot", ranges=True).filter(~category)
    # the V section is flat here: the manually mapped V codes have no V07/V08 above them
    roots = codes.filter(category | pl.col("code").str.starts_with("V")).join(
        parents, on="code", how="anti"
    )

    # ICD10 outranks ICD10CM: a subdivision ICD10 doesn't have inherits from its
    # nearest ICD10-matched ancestor before ICD10CM gets a shot at an exact match
    # of its own, so ICD10CM only fills in codes with no ICD10 match anywhere in
    # their ancestry.
    targets = (
        start_targets(codes, manual)
        .match_codes(icd10, on="code_dot", step="Same code in ICD10")
        .inherit(parents, step="Nearest ancestor in ICD10")
        .match_codes(icd10cm, on="code_dot", step="Same code in ICD10CM")
        .inherit(parents, step="Nearest ancestor in ICD10CM")
        .table()
    )

    return Alignment(hierarchy=build_hierarchy(roots["code"], parents), targets=targets)


if __name__ == "__main__":
    run(codes, align)
