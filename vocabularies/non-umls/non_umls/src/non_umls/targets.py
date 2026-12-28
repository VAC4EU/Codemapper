"""Targets tables, see `columns.TARGETS`"""

import copy
import sys

import polars as pl

from . import manual
from .columns import TARGETS as SCHEMA
from .errors import check_columns, listed
from .manual import Manual


def match_codes(
    table: pl.DataFrame,
    codes: pl.DataFrame,
    on: str = "code",
    *,
    step: str,
    relation: str | pl.Expr | None = "exact",
) -> pl.DataFrame:
    """The targets are the codes of `codes` (see `Vocabulary.codes`) that equal `on`
    in `table`"""
    check_columns(table, "table", "code", on)
    return (
        table.select("code", target_code=pl.col(on), relation=_relation(relation))
        .join(
            codes.select("vocabulary", target_code="code").unique(),
            on="target_code",
            maintain_order="left",
        )
        .pipe(_targets, step)
    )


def match_terms(
    table: pl.DataFrame,
    terms: pl.DataFrame,
    on: str = "term",
    *,
    step: str,
    relation: str | pl.Expr | None = "exact",
) -> pl.DataFrame:
    """The target is the code of `terms` (see `Vocabulary.terms`) that has `on` in
    `table` as a term: preferably as its preferred term, and as an obsolete one
    only if no other code has it"""
    check_columns(table, "table", "code", on)
    check_columns(terms, "terms", "vocabulary", "code", "type", "term")
    best = (
        terms.sort(pl.col("type") == "obsolete", pl.col("type") != "preferred", pl.col("code"))
        .unique("term", keep="first", maintain_order=True)
        .select("vocabulary", "term", target_code="code")
    )
    return (
        table.select("code", term=pl.col(on), relation=_relation(relation))
        .join(best, on="term", maintain_order="left")
        .pipe(_targets, step)
    )


def keep(codes: pl.DataFrame, *, step: str) -> pl.DataFrame:
    """Imports the codes without a concept"""
    return _with_action(codes, "keep", step)


def ignore(codes: pl.DataFrame, *, step: str) -> pl.DataFrame:
    """Does not import the codes"""
    return _with_action(codes, "ignore", step)


def start_targets(codes: pl.DataFrame, manual: Manual | None = None) -> "Targets":
    """Starts with the targets and `ignore` rows of `manual`, and ends with its
    `keep` rows"""
    return Targets(codes, manual)


class Targets:
    """A targets table, built step by step. A step settles only the codes that the
    steps before did not settle"""

    def __init__(self, codes: pl.DataFrame, manual: Manual | None = None):
        manual = Manual() if manual is None else manual
        self.codes = codes
        """The table of `match_codes` and `match_terms`, unless they get another"""
        self._kept = manual.last
        self._table = _added(pl.DataFrame(schema=SCHEMA), manual.first)

    def table(self) -> pl.DataFrame:
        """With the `keep` rows of `manual.csv` for the codes that are still open"""
        return manual.add_kept(self._table, self._kept)

    def add(self, table: pl.DataFrame) -> "Targets":
        """A step from a table with the columns of the targets"""
        result = copy.copy(self)
        result._table = _added(self._table, table)
        return result

    def match_codes(
        self,
        codes: pl.DataFrame,
        on: str = "code",
        *,
        step: str,
        relation: str | pl.Expr | None = "exact",
        table: pl.DataFrame | None = None,
    ) -> "Targets":
        """See `match_codes`"""
        table = self.codes if table is None else table
        return self.add(match_codes(table, codes, on, step=step, relation=relation))

    def match_terms(
        self,
        terms: pl.DataFrame,
        on: str = "term",
        *,
        step: str,
        relation: str | pl.Expr | None = "exact",
        table: pl.DataFrame | None = None,
    ) -> "Targets":
        """See `match_terms`"""
        table = self.codes if table is None else table
        return self.add(match_terms(table, terms, on, step=step, relation=relation))

    def keep(self, codes: pl.DataFrame, *, step: str) -> "Targets":
        return self.add(keep(codes, step=step))

    def ignore(self, codes: pl.DataFrame, *, step: str) -> "Targets":
        return self.add(ignore(codes, step=step))

    def inherit(
        self, parents: pl.DataFrame, *, step: str, relation: str | None = "narrower"
    ) -> "Targets":
        """The targets of the nearest ancestor that has some. Ancestors that are
        kept or ignored do not count"""
        return self.add(_inherited(self._table, parents, step, relation))


def _added(result: pl.DataFrame, table: pl.DataFrame) -> pl.DataFrame:
    check_columns(table, "a step of the targets", *SCHEMA)
    table = table.select(list(SCHEMA))
    _warn_about_exact_targets(result, table)
    return pl.concat([result, table.join(result, on="code", how="anti", maintain_order="left")])


def _inherited(
    targets: pl.DataFrame, parents: pl.DataFrame, step: str, relation: str | None
) -> pl.DataFrame:
    parents_of: dict[str, list[str]] = {}
    for code, parent in parents.select("code", "parent").drop_nulls().iter_rows():
        parents_of.setdefault(code, []).append(parent)
    with_target = set(targets.filter(pl.col("action").is_null())["code"])
    nearest = []
    for code in parents_of:
        seen = {code}
        queue = [code]
        for current in queue:
            if current != code and current in with_target:
                nearest.append((code, current))
                break
            for parent in parents_of.get(current, ()):
                if parent not in seen:
                    seen.add(parent)
                    queue.append(parent)
    return (
        pl.DataFrame(nearest, schema={"code": pl.String, "ancestor": pl.String}, orient="row")
        .join(
            targets.drop("relation"),
            left_on="ancestor",
            right_on="code",
            maintain_order="left_right",
        )
        .with_columns(relation=_relation(relation))
        .pipe(_targets, step)
    )


def _warn_about_exact_targets(result: pl.DataFrame, table: pl.DataFrame) -> None:
    """A kept or ignored code with an exact target is possibly out of date"""
    settled = table.filter(pl.col("relation") == "exact").join(
        result.filter(pl.col("action").is_not_null()).select("code", by="step"), on="code"
    )
    for (by, step), codes in settled.group_by("by", "step", maintain_order=True):
        print(
            f"warning: {by!r} settles codes that have an exact target in {step!r}, "
            f"{listed(codes['code'].unique(maintain_order=True))}",
            file=sys.stderr,
        )


def _with_action(codes: pl.DataFrame, action: str, step: str) -> pl.DataFrame:
    null = pl.lit(None, pl.String)
    return codes.select(
        "code", action=pl.lit(action), vocabulary=null, target_code=null, relation=null
    ).pipe(_targets, step)


def _targets(table: pl.DataFrame, step: str) -> pl.DataFrame:
    if "action" not in table.columns:
        table = table.with_columns(action=pl.lit(None, pl.String))
    return table.with_columns(step=pl.lit(step)).select(list(SCHEMA)).unique(maintain_order=True)


def _relation(relation: str | pl.Expr | None) -> pl.Expr:
    if isinstance(relation, pl.Expr):
        return relation
    return pl.lit(relation, pl.String)
