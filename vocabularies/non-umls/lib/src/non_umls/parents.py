"""Parents tables: code, parent. A code can have more than one parent. An empty
parent marks a root: a code without a parent."""

from collections.abc import Iterable

import polars as pl

from .errors import AlignmentError, check_columns

SCHEMA = {"code": pl.String, "parent": pl.String}


def build_hierarchy(roots: Iterable[str], parents: pl.DataFrame | None = None) -> pl.DataFrame:
    """`parents` with a row with an empty parent for each root"""
    if isinstance(roots, pl.DataFrame):
        raise AlignmentError("roots must be codes, not a data frame: select the column `code`")
    roots = pl.Series("code", list(roots), dtype=pl.String)
    if roots.fill_null("").eq("").any():
        raise AlignmentError("roots with an empty code")
    rows = roots.to_frame().with_columns(parent=pl.lit(None, pl.String))
    if parents is None:
        return rows
    check_columns(parents, "parents", "code", "parent")
    return pl.concat([parents.select("code", "parent"), rows])


def prefix_parents(codes: pl.DataFrame, on: str = "code", *, ranges: bool = False) -> pl.DataFrame:
    """The parent is the code with the longest value in `on` that is a proper
    prefix, with `ranges` also a code such as `A00-A09`"""
    check_columns(codes, "codes", "code", on)
    pairs = codes.select("code", key=pl.col(on)).drop_nulls()
    code_of = dict(zip(pairs["key"], pairs["code"]))
    parent_of = _prefix_parents(list(code_of), ranges)
    return pl.DataFrame(
        [(code, code_of[parent_of[key]]) for code, key in pairs.iter_rows() if key in parent_of],
        schema=SCHEMA,
        orient="row",
    )


def _prefix_parents(keys: list[str], ranges: bool) -> dict[str, str]:
    spans: list[tuple[str, str, str]] = []
    plain: set[str] = set()
    for key in keys:
        start, dash, end = key.partition("-")
        if ranges and dash and len(start) == len(end) and start < end:
            spans.append((start, end, key))
        else:
            plain.add(key)

    parents = {}
    narrowest_first = sorted(spans, key=lambda span: span[1])
    narrowest_first.sort(key=lambda span: (len(span[0]), span[0]), reverse=True)
    for key in plain:
        prefix = next((key[:n] for n in range(len(key) - 1, -1, -1) if key[:n] in plain), None)
        span = next(
            (
                span
                for span in narrowest_first
                if len(span[0]) <= len(key) and span[0] <= key[: len(span[0])] <= span[1]
            ),
            None,
        )
        # A code as long as the bounds of the range has priority over it
        if span and (prefix is None or len(prefix) < len(span[0])):
            parents[key] = span[2]
        elif prefix is not None:
            parents[key] = prefix

    for start, end, key in spans:
        for outer_start, outer_end, outer in narrowest_first:
            if outer != key and outer_start <= start and end <= outer_end:
                parents[key] = outer
                break
    return parents


def parents_from_targets(targets: pl.DataFrame, target_parents: pl.DataFrame) -> pl.DataFrame:
    """The parents of a code are the codes that have a parent of its target as
    their own target"""
    check_columns(target_parents, "target_parents", "vocabulary", "code", "parent")
    targets = targets.select("code", "vocabulary", "target_code").drop_nulls()
    return (
        targets.join(
            target_parents.select("vocabulary", target_code="code", target_parent="parent"),
            on=["vocabulary", "target_code"],
        )
        .join(
            targets.select("vocabulary", target_parent="target_code", parent="code"),
            on=["vocabulary", "target_parent"],
        )
        .select("code", "parent")
        .filter(pl.col("code") != pl.col("parent"))
        .unique()
        .sort("code", "parent")
    )
