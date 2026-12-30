"""The vocabularies that the alignment can assign to, from the row of the
vocabulary in `non-umls.csv`"""

import io
from functools import cached_property
from pathlib import Path

import polars as pl

from . import comap
from .errors import AlignmentError, check_columns


class Vocabulary:
    """Its tables in the codes database, read on first use with `$COMAP_BIN` or
    `comap`"""

    def __init__(self, name: str) -> None:
        self.name = name
        """`NAME@VERSION`"""

    @cached_property
    def codes(self) -> pl.DataFrame:
        """vocabulary, code, term (the preferred one)"""
        return self._read_csv("print-codes-csv").select("vocabulary", "code", "term")

    @cached_property
    def terms(self) -> pl.DataFrame:
        """vocabulary, code, type, term"""
        return self._read_csv("print-terms-csv").select("vocabulary", "code", "type", "term")

    @cached_property
    def parents(self) -> pl.DataFrame:
        """vocabulary, code, parent"""
        return (
            self._read_csv("print-relations-csv")
            .filter(pl.col("type") == "PC")
            .select("vocabulary", code="code2", parent="code1")
        )

    def _read_csv(self, command: str) -> pl.DataFrame:
        return pl.read_csv(io.BytesIO(self._run(command)), infer_schema=False).with_columns(
            vocabulary=pl.lit(self.name)
        )

    def _run(self, *args: str, stdin: bytes | None = None) -> bytes:
        return comap.run("vocabulary", self.name, *args, stdin=stdin)


class AssignTargets(dict[str, Vocabulary]):
    """By `NAME@VERSION`"""

    def __missing__(self, name: str) -> Vocabulary:
        raise AlignmentError(
            f"{name} is not in the assign_targets in non-umls.csv: {' '.join(self)}"
        )


def read(directory: Path) -> AssignTargets:
    """Of the vocabulary in `directory`"""
    path = directory.parent.parent / "non-umls.csv"
    try:
        table = pl.read_csv(path, infer_schema=False)
    except OSError as e:
        raise AlignmentError(f"cannot read {path}: {e}") from e
    check_columns(table, str(path), "vocabulary", "version", "assign_targets")
    name = pl.concat_str("vocabulary", "version", separator="@")
    rows = table.filter(name == directory.name)["assign_targets"]
    if len(rows) != 1:
        raise AlignmentError(f"{path} has {len(rows)} rows for {directory.name}, not 1")
    return AssignTargets((name, Vocabulary(name)) for name in (rows[0] or "").split())
