"""The manual decisions on single codes, in `manual.csv` next to the script"""

import sys
from dataclasses import dataclass, field
from pathlib import Path

import polars as pl

from .columns import TARGETS as SCHEMA
from .errors import AlignmentError, check_columns, listed

NAME = "manual.csv"
COLUMNS = ["code", "term", "target_vocabulary", "target_code", "relation", "action"]


@dataclass(frozen=True)
class Manual:
    """The rows of `manual.csv`, in the columns of the targets"""

    first: pl.DataFrame = field(default_factory=lambda: pl.DataFrame(schema=SCHEMA))
    """The targets and `ignore` rows, which come before the steps"""
    last: pl.DataFrame = field(default_factory=lambda: pl.DataFrame(schema=SCHEMA))
    """The `keep` rows, for the codes that no step settles"""


def read(path: Path, *, skip_unfinished: bool) -> Manual:
    if not path.exists():
        return Manual()
    table = pl.read_csv(path, infer_schema=False)
    check_columns(table, str(path), "code", "target_vocabulary", "target_code", "action")
    if "relation" not in table.columns:
        table = table.with_columns(relation=pl.lit(None, pl.String))
    values = pl.col("target_vocabulary", "target_code", "action")
    table = table.with_columns(
        pl.col("target_vocabulary", "target_code", "action", "relation").replace("", None)
    )
    if skip_unfinished:
        unfinished = pl.all_horizontal(values.is_null())
        skipped = table.filter(unfinished)
        if len(skipped):
            _warn(f"{path}: skipped rows that are not filled in", skipped)
        table = table.filter(~unfinished)
    target = pl.col("target_vocabulary").is_not_null() & pl.col("target_code").is_not_null()
    half = pl.col("target_vocabulary").is_null() != pl.col("target_code").is_null()
    wrong = table.filter(half | (target == pl.col("action").is_not_null()))
    if len(wrong):
        raise AlignmentError(
            f"{path}: neither a complete target nor an action, or both, {listed(wrong['code'])}"
        )
    kept = pl.col("action").eq_missing(pl.lit("keep"))
    both = table.filter(kept).join(table.filter(~kept), on="code", how="semi")
    if len(both):
        raise AlignmentError(f"{path}: kept codes with other rows, {listed(both['code'])}")
    table = table.rename({"target_vocabulary": "vocabulary"})
    return Manual(
        table.filter(~kept).with_columns(step=pl.lit("Manual assignments")).select(list(SCHEMA)),
        table.filter(kept).with_columns(step=pl.lit("Kept manually")).select(list(SCHEMA)),
    )


def add_kept(targets: pl.DataFrame, last: pl.DataFrame) -> pl.DataFrame:
    """Fails if a step of the script settles a kept code in another way"""
    settled = targets.join(last, on="code", how="semi")
    contradictions = settled.filter(pl.col("action").ne_missing(pl.lit("keep")))
    if len(contradictions):
        codes = contradictions["code"].unique(maintain_order=True)
        lines = [
            f"  {row['code']}: keep in {NAME}, "
            f"{row['action'] or row['target_code'] + ' of ' + row['vocabulary']} "
            f"from {row['step']!r} in the script"
            for row in contradictions.head(10).iter_rows(named=True)
        ]
        raise AlignmentError(f"the script contradicts {NAME}, {listed(codes)}\n" + "\n".join(lines))
    if len(settled):
        _warn(f"{NAME}: the script already keeps these codes", settled)
    return pl.concat([targets, last.join(targets, on="code", how="anti", maintain_order="left")])


def _warn(problem: str, rows: pl.DataFrame) -> None:
    print(f"warning: {problem}, {listed(rows['code'])}", file=sys.stderr)
