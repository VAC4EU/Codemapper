import polars as pl

TARGETS = {
    name: pl.String for name in ["code", "action", "vocabulary", "target_code", "relation", "step"]
}
"""A row gives a code a target, or the action `keep` (import it without a concept)
or `ignore` (do not import it). A code can have more than one target. `step` says
where the row comes from; the database keeps it."""
