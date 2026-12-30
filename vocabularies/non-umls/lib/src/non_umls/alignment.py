from dataclasses import dataclass

import polars as pl

from . import manual
from .columns import TARGETS
from .errors import AlignmentError, listed
from .tables import Tables


@dataclass
class Alignment:
    """What `align` returns"""

    hierarchy: pl.DataFrame
    """code, parent. An empty parent marks a root, see `build_hierarchy`. Parents that are
    ignored do not count"""
    targets: pl.DataFrame
    """See `columns.TARGETS`. From `start_targets(codes, manual)`, so that it has the rows
    of `manual.csv`"""

    def tables(self, codes: pl.DataFrame, manual_rows: manual.Manual) -> Tables:
        """Fails if `targets` does not have the rows of `manual.csv`"""
        missing = pl.concat(
            [
                _missing(manual_rows.first, self.targets, list(TARGETS)),
                _missing(manual_rows.last, self.targets, ["code", "action"]),
            ]
        )
        if len(missing):
            raise AlignmentError(
                f"targets without the rows of {manual.NAME}, start them with "
                f"`start_targets(codes, manual)`, {listed(missing['code'].unique(maintain_order=True))}"
            )
        return Tables(codes=codes, hierarchy=self.hierarchy, targets=self.targets)


def _missing(rows: pl.DataFrame, targets: pl.DataFrame, on: list[str]) -> pl.DataFrame:
    return (
        rows.select(on).join(targets.select(on), on=on, how="anti", nulls_equal=True).select("code")
    )
