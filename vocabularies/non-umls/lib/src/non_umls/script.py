"""The command line of the `generate.py` of a vocabulary"""

import argparse
import sys
from collections.abc import Callable
from pathlib import Path

import polars as pl

from . import assign_targets, comap, manual
from .alignment import Alignment
from .assign_targets import AssignTargets
from .errors import AlignmentError, check_columns, listed
from .manual import Manual


def run(
    codes: Callable[[], pl.DataFrame],
    align: Callable[[pl.DataFrame, Manual, AssignTargets], Alignment],
) -> None:
    """Calls `codes`, then `align` with the codes, the rows of `manual.csv`, and the
    vocabularies that the alignment can assign to. Writes the tables to `generated/`,
    and lets `comap` check them"""
    parser = argparse.ArgumentParser()
    options = parser.add_mutually_exclusive_group()
    options.add_argument(
        "--read-only",
        action="store_true",
        help="only run `codes` and show the codes, without the database",
    )
    options.add_argument(
        "--unassigned",
        type=Path,
        metavar="FILE",
        help="only write the codes without a target, keep or ignore, to fill in for manual.csv",
    )
    args = parser.parse_args()
    directory = Path(sys.argv[0]).resolve().parent
    try:
        table = codes()
        check_codes(table)
        if args.read_only:
            print(table)
            return
        rows = manual.read(directory / manual.NAME, skip_unfinished=args.unassigned is not None)
        targets = assign_targets.read(directory)
        tables = align(table, rows, targets).tables(table, rows)
        print(tables.summary())
        if args.unassigned:
            tables.write_unassigned(args.unassigned)
            return
        tables.write(directory)
        vocabularies = str(directory.parent.parent)
        comap.run("vocabularies", "check-tables", directory.name, "--dir", vocabularies)
    except (AlignmentError, FileExistsError) as e:
        sys.exit(f"error: {e}")


def check_codes(codes: pl.DataFrame) -> None:
    if not isinstance(codes, pl.DataFrame):
        raise AlignmentError(f"`codes` must return a data frame, not {type(codes).__name__}")
    check_columns(codes, "codes", "code", "term")
    for column in ["code", "term"]:
        empty = codes.filter(pl.col(column).fill_null("") == "")
        if len(empty):
            raise AlignmentError(f"codes with an empty {column}, {listed(empty['code'])}")
    repeated = codes.filter(pl.col("code").is_duplicated())
    if len(repeated):
        raise AlignmentError(
            f"codes in more than one row, {listed(repeated['code'].unique(maintain_order=True))}"
        )
