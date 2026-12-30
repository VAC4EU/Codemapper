from collections.abc import Iterable


class AlignmentError(Exception):
    pass


def listed(codes: Iterable[str]) -> str:
    """The number of codes, and the first ten"""
    codes = list(codes)
    shown = ", ".join(codes[:10])
    return f"{len(codes)}: {shown}{', …' if len(codes) > 10 else ''}"


def check_columns(table, name: str, *columns: str) -> None:
    missing = [column for column in columns if column not in table.columns]
    if missing:
        raise AlignmentError(f"{name}: no column {', '.join(missing)}")
