from dataclasses import dataclass
from pathlib import Path

import polars as pl

from .columns import TARGETS
from .errors import check_columns
from .manual import COLUMNS as MANUAL_COLUMNS
from .parents import SCHEMA as PARENTS

COLUMNS = {
    "codes": ["code", "term"],
    "hierarchy": list(PARENTS),
    "targets": list(TARGETS),
}
GENERATED = "generated"


@dataclass
class Tables:
    """The tables that `comap import` reads"""

    codes: pl.DataFrame
    hierarchy: pl.DataFrame
    targets: pl.DataFrame

    def __post_init__(self) -> None:
        for name, columns in COLUMNS.items():
            table = getattr(self, name)
            check_columns(table, name, *columns)
            setattr(self, name, table.select(columns))

    def unassigned(self) -> pl.DataFrame:
        return self.codes.join(self.targets, on="code", how="anti")

    def summary(self) -> str:
        counts = self.targets.group_by("step", "action", maintain_order=True).agg(
            pl.col("code").n_unique()
        )
        rows = [("codes", "action", "step")] + [
            (str(codes), action or "", step) for step, action, codes in counts.iter_rows()
        ]
        widths = [max(len(row[i]) for row in rows) for i in range(2)]
        lines = [f"{c:>{widths[0]}}  {a:<{widths[1]}}  {s}" for c, a, s in rows]
        with_action = dict(
            self.targets.group_by("action").agg(pl.col("code").n_unique()).iter_rows()
        )
        lines.append(
            f"{len(self.codes)} codes: {with_action.get(None, 0)} with a target, "
            f"{with_action.get('keep', 0)} kept, {with_action.get('ignore', 0)} ignored, "
            f"{len(self.unassigned())} unassigned"
        )
        return "\n".join(lines)

    def write(self, directory: Path) -> None:
        """Writes the tables to `generated/`, for
        `comap import`. Leaves the old files if one cannot be written"""
        order = self.codes.select("code").unique(maintain_order=True).with_row_index()
        tables = {
            "codes": self.codes,
            "hierarchy": _in_order(self.hierarchy.unique(maintain_order=True), order),
            "targets": _in_order(self.targets, order),
        }
        generated = directory / GENERATED
        generated.mkdir(exist_ok=True)
        temporary = {name: generated / f".{name}.csv.tmp" for name in tables}
        try:
            for name in tables:
                tables[name].write_csv(temporary[name])
            for name in tables:
                temporary[name].replace(generated / f"{name}.csv")
        finally:
            for path in temporary.values():
                path.unlink(missing_ok=True)

    def write_unassigned(self, path: Path) -> None:
        """In the format of `manual.csv`"""
        empty = [pl.lit("").alias(name) for name in MANUAL_COLUMNS if name not in ("code", "term")]
        with path.open("xb") as file:
            self.unassigned().with_columns(empty).select(MANUAL_COLUMNS).write_csv(file)


def _in_order(table: pl.DataFrame, order: pl.DataFrame) -> pl.DataFrame:
    """By the order of the codes, with unknown codes last"""
    return (
        table.join(order, on="code", how="left", maintain_order="left")
        .sort("index", nulls_last=True, maintain_order=True)
        .drop("index")
    )
