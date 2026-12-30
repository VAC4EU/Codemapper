import polars as pl
import pytest

from non_umls import (
    Alignment,
    AlignmentError,
    Vocabulary,
    build_hierarchy,
    parents_from_targets,
    prefix_parents,
    start_targets,
)
from non_umls import manual as manual_csv
from non_umls.parents import _prefix_parents
from non_umls.script import check_codes, run
from non_umls.tables import Tables
from non_umls.targets import ignore, keep, match_codes, match_terms

CODES = pl.DataFrame(
    {
        "code": ["A", "A1", "A11", "B", "B1"],
        "term": ["a", "a1", "a11", "b", "b one"],
        "dot": ["A", "A.1", "A.11", "B", "B.1"],
        "rel": ["exact", "narrower", None, None, None],
    }
)
PARENTS = build_hierarchy(["A", "B"], prefix_parents(CODES))


def vocabulary(*codes):
    return pl.DataFrame({"vocabulary": "X@1", "code": codes, "term": codes})


def read_codes():
    return CODES


def only(*codes):
    return CODES.filter(pl.col("code").is_in(codes))


def first_of(*steps):
    targets = start_targets(CODES)
    for step in steps:
        targets = targets.add(step)
    return targets.table()


def rows(targets):
    return sorted(
        (row["code"], row["action"] or row["target_code"], row["relation"])
        for row in targets.iter_rows(named=True)
    )


@pytest.mark.parametrize(
    "keys, ranges, expected",
    [
        (["A", "AB", "ABC", "B"], False, {"AB": "A", "ABC": "AB"}),
        (["A00", "A00.1", "A00.11"], False, {"A00.1": "A00", "A00.11": "A00.1"}),
        (["A00-A09", "A00", "A05", "B10"], True, {"A00": "A00-A09", "A05": "A00-A09"}),
        (["A00-A09", "A00", "A00.1"], True, {"A00": "A00-A09", "A00.1": "A00"}),
        (
            ["A00-B99", "A00-A09", "A00", "B00"],
            True,
            {"A00-A09": "A00-B99", "A00": "A00-A09", "B00": "A00-B99"},
        ),
        (["A00-A09", "A00-A09.1"], False, {"A00-A09.1": "A00-A09"}),
        ([], True, {}),
    ],
)
def test_prefix_parents_of_keys(keys, ranges, expected):
    assert _prefix_parents(keys, ranges) == expected


def test_prefix_parents_are_codes():
    assert prefix_parents(CODES, "dot").rows() == [("A1", "A"), ("A11", "A1"), ("B1", "B")]


def test_match():
    by_dot = match_codes(CODES, vocabulary("A.1", "B"), on="dot", step="s")
    assert rows(by_dot) == [("A1", "A.1", "exact"), ("B", "B", "exact")]
    by_code = match_codes(CODES, vocabulary("A", "A1", "B"), step="s", relation=pl.col("rel"))
    assert rows(by_code) == [("A", "A", "exact"), ("A1", "A1", "narrower"), ("B", "B", None)]


def test_match_with_several_rows_of_a_code():
    crosswalk = pl.DataFrame({"code": ["A", "A", "A"], "target_code": ["x", "y", "nope"]})
    targets = match_codes(crosswalk, vocabulary("x", "y"), on="target_code", step="s")
    assert rows(targets) == [("A", "x", "exact"), ("A", "y", "exact")]


def test_match_terms_prefers_preferred_and_avoids_obsolete():
    terms = pl.DataFrame(
        [
            ("1", "obsolete", "a"),
            ("2", "synonym", "a"),
            ("3", "preferred", "a"),
            ("1", "obsolete", "b"),
            ("5", "synonym", "b"),
            ("4", "synonym", "b"),
            ("1", "obsolete", "a1"),
        ],
        schema=["code", "type", "term"],
        orient="row",
    ).with_columns(vocabulary=pl.lit("X@1"))
    targets = match_terms(CODES, terms, step="s")
    assert rows(targets) == [("A", "3", "exact"), ("A1", "1", "exact"), ("B", "4", "exact")]


def test_first_of_takes_all_rows_of_the_first_table():
    two = pl.concat(
        [
            match_codes(only("A"), vocabulary("A"), step="s"),
            match_codes(only("A").with_columns(dot=pl.lit("z")), vocabulary("z"), on="dot", step="s"),
        ]
    )
    later = match_codes(CODES, vocabulary("A", "B"), step="t")
    assert rows(first_of(two, later)) == [
        ("A", "A", "exact"),
        ("A", "z", "exact"),
        ("B", "B", "exact"),
    ]


def test_first_of_warns_about_an_action_before_an_exact_target(capsys):
    result = first_of(
        keep(only("A", "B1"), step="kept"), match_codes(CODES, vocabulary("A"), step="same")
    )
    assert rows(result) == [("A", "keep", None), ("B1", "keep", None)]
    assert (
        "'kept' settles codes that have an exact target in 'same', 1: A\n"
        in capsys.readouterr().err
    )


def test_inherit_skips_ancestors_without_a_target():
    targets = (
        start_targets(CODES)
        .match_codes(vocabulary("A"), table=only("A"), step="s")
        .keep(only("A1", "B"), step="k")
        .inherit(PARENTS, step="i")
        .table()
    )
    assert rows(targets) == [
        ("A", "A", "exact"),
        ("A1", "keep", None),
        ("A11", "A", "narrower"),
        ("B", "keep", None),
    ]


def test_inherit_takes_the_nearest():
    targets = (
        start_targets(CODES)
        .match_codes(vocabulary("A", "A1"), step="s")
        .inherit(PARENTS, step="i")
        .table()
    )
    assert rows(targets) == [
        ("A", "A", "exact"),
        ("A1", "A1", "exact"),
        ("A11", "A1", "narrower"),
    ]


def test_parents_from_targets():
    targets = first_of(
        match_codes(CODES, vocabulary("A", "A1", "B"), step="s"), keep(only("A11"), step="k")
    )
    target_parents = pl.DataFrame(
        {"vocabulary": "X@1", "code": ["A1", "A1", "B"], "parent": ["A", "B", "nope"]}
    )
    assert parents_from_targets(targets, target_parents).rows() == [("A1", "A"), ("A1", "B")]


HEADER = "code,target_vocabulary,target_code,action"


def manual(tmp_path, *lines):
    path = tmp_path / "manual.csv"
    path.write_text("\n".join([HEADER, *lines]) + "\n")
    return manual_csv.read(path, skip_unfinished=False)


def test_read_manual(tmp_path):
    decisions = manual(tmp_path, "A,X@1,x,", "A,Y@1,y,", "B,,,keep", "B1,,,ignore")
    assert rows(decisions.first) == [("A", "x", None), ("A", "y", None), ("B1", "ignore", None)]
    assert rows(decisions.last) == [("B", "keep", None)]


@pytest.mark.parametrize(
    "lines, problem",
    [
        (["A,,,"], "neither a complete target"),
        (["A,X@1,,"], "neither a complete target"),
        (["A,X@1,,keep"], "neither a complete target"),
        (["A,X@1,x,keep"], "neither a complete target"),
        (["A,X@1,x,", "A,,,keep"], "kept codes with other rows, 1: A"),
    ],
)
def test_read_manual_rejects(tmp_path, lines, problem):
    with pytest.raises(AlignmentError, match=problem):
        manual(tmp_path, *lines)


def resolve(tmp_path, steps, manual_rows):
    decisions = manual(tmp_path, *manual_rows)
    targets = steps(start_targets(CODES, decisions)).table()
    alignment = Alignment(hierarchy=PARENTS, targets=targets)
    return alignment.tables(CODES, decisions).targets


def test_manual_targets_come_first_and_keep_last(tmp_path, capsys):
    targets = resolve(
        tmp_path,
        lambda targets: (
            targets.match_codes(vocabulary("A"), step="s")
            .keep(only("B"), step="k")
            .inherit(PARENTS, step="i")
        ),
        manual_rows=["A,Y@1,y,", "B,,,keep", "B1,,,keep"],
    )
    assert rows(targets) == [
        ("A", "y", None),
        ("A1", "y", "narrower"),
        ("A11", "y", "narrower"),
        ("B", "keep", None),
        ("B1", "keep", None),
    ]
    assert "already keeps these codes, 1: B\n" in capsys.readouterr().err


@pytest.mark.parametrize(
    "step, problem",
    [
        (match_codes(CODES, vocabulary("A"), step="same"), "A of X@1 from 'same' in the script"),
        (ignore(only("A"), step="i"), "ignore from 'i' in the script"),
    ],
)
def test_steps_cannot_settle_manually_kept_codes(tmp_path, step, problem):
    with pytest.raises(AlignmentError, match=f"1: A\n  A: keep in manual.csv, {problem}"):
        resolve(tmp_path, lambda targets: targets.add(step), manual_rows=["A,,,keep"])


def test_targets_must_start_with_the_manual_rows(tmp_path):
    decisions = manual(tmp_path, "A,Y@1,y,")
    targets = start_targets(CODES).match_codes(vocabulary("A"), step="s").table()
    alignment = Alignment(hierarchy=PARENTS, targets=targets)
    with pytest.raises(
        AlignmentError, match=r"start them with `start_targets\(codes, manual\)`, 1: A"
    ):
        alignment.tables(CODES, decisions)


@pytest.mark.parametrize(
    "codes, problem",
    [
        (CODES.drop("term"), "no column term"),
        (CODES.with_columns(term=pl.lit("")), "empty term, 5: A, A1"),
        (pl.concat([CODES, only("B")]), "more than one row, 1: B"),
    ],
)
def test_check_codes_rejects(codes, problem):
    with pytest.raises(AlignmentError, match=problem):
        check_codes(codes)


def tables(**changes):
    default = {
        "codes": CODES,
        "hierarchy": PARENTS,
        "targets": first_of(
            match_codes(CODES, vocabulary("A"), step="same"),
            ignore(only("B1"), step="ignored"),
            keep(CODES, step="rest"),
        ),
    }
    return Tables(**(default | changes))


def test_write(tmp_path):
    result = tables()
    result.write(tmp_path)
    written = {
        path.name: path.read_text().splitlines() for path in (tmp_path / "generated").iterdir()
    }
    assert written == {
        "codes.csv": ["code,term", "A,a", "A1,a1", "A11,a11", "B,b", "B1,b one"],
        "hierarchy.csv": ["code,parent", "A,", "A1,A", "A11,A1", "B,", "B1,B"],
        "targets.csv": [
            "code,action,vocabulary,target_code,relation,step",
            "A,,X@1,A,exact,same",
            "A1,keep,,,,rest",
            "A11,keep,,,,rest",
            "B,keep,,,,rest",
            "B1,ignore,,,,ignored",
        ],
    }
    assert result.summary().endswith("5 codes: 1 with a target, 3 kept, 1 ignored, 0 unassigned")


TARGETS = tables().targets


def test_write_leaves_wrong_rows_for_the_check(tmp_path):
    targets = pl.concat([keep(vocabulary("Z"), step="z"), keep(CODES, step="k")])
    tables(codes=pl.concat([CODES, only("A")]), targets=targets).write(tmp_path)
    written = pl.read_csv(tmp_path / "generated" / "targets.csv")["code"]
    assert written.to_list() == ["A", "A1", "A11", "B", "B1", "Z"]


@pytest.fixture
def directory(tmp_path, monkeypatch):
    """The directory of V@1, which can assign to X@1"""
    (tmp_path / "non-umls.csv").write_text(
        "vocabulary,version,assign_targets\nV,1,X@1 Y@1\nV,2,\n"
    )
    directory = tmp_path / "non-umls" / "V@1"
    directory.mkdir(parents=True)
    monkeypatch.setattr("sys.argv", [str(directory / "generate.py")])
    stub_comap(tmp_path, monkeypatch, "")
    return directory


def stub_comap(tmp_path, monkeypatch, script):
    """Writes its arguments to `calls`"""
    comap = tmp_path / "comap"
    comap.write_text(f'#!/bin/sh\necho "$@" >> {tmp_path}/calls\n{script}\n')
    comap.chmod(0o755)
    monkeypatch.setenv("COMAP_BIN", str(comap))


def test_run_checks_the_written_tables(directory, tmp_path, monkeypatch):
    def align(codes, manual, assign_targets):
        return Alignment(hierarchy=PARENTS, targets=keep(codes, step="k"))

    run(read_codes, align)
    call = f"vocabularies check-tables V@1 --dir {tmp_path.resolve()}\n"
    assert (tmp_path / "calls").read_text() == call
    stub_comap(tmp_path, monkeypatch, "exit 1")
    with pytest.raises(SystemExit, match="check-tables .* failed"):
        run(read_codes, align)
    with pytest.raises(SystemExit, match="`codes` must return a data frame, not tuple"):
        run(lambda: (CODES, {}), align)


def test_read_only_does_not_build(directory, tmp_path, monkeypatch, capsys):
    monkeypatch.setattr("sys.argv", [str(directory / "generate.py"), "--read-only"])
    run(read_codes, lambda codes, manual, assign_targets: pytest.fail("align"))
    assert "shape: (5, 4)" in capsys.readouterr().out
    assert not (tmp_path / "calls").exists()
    assert not (directory / "generated").exists()


def test_assign_targets(directory, monkeypatch):
    with pytest.raises(SystemExit, match="Z@1 is not in the assign_targets .*: X@1 Y@1"):
        run(read_codes, lambda codes, manual, assign_targets: assign_targets["Z@1"])
    monkeypatch.setattr("sys.argv", [str(directory.parent / "W@1" / "generate.py")])
    with pytest.raises(SystemExit, match="has 0 rows for W@1"):
        run(read_codes, lambda codes, manual, assign_targets: Alignment())


def test_vocabulary_is_read_once_on_first_use(tmp_path, monkeypatch):
    stub_comap(tmp_path, monkeypatch, 'printf "type,code1,code2\\nPC,A,A1\\n"')
    x = Vocabulary("X@1")
    assert not (tmp_path / "calls").exists()
    assert x.parents.rows() == x.parents.rows() == [("X@1", "A1", "A")]
    assert (tmp_path / "calls").read_text() == "vocabulary X@1 print-relations-csv\n"


def test_fill_in_manual_file(directory, monkeypatch, capsys):
    path, todo = directory / "manual.csv", directory / "todo.csv"
    written = directory / "generated" / "targets.csv"

    def align(codes, manual, assign_targets):
        targets = start_targets(codes, manual).match_codes(vocabulary("A"), step="s").table()
        return Alignment(hierarchy=PARENTS, targets=targets)

    def call(*args):
        monkeypatch.setattr("sys.argv", [str(directory / "generate.py"), *args])
        run(read_codes, align)

    call("--unassigned", str(path))
    assert pl.read_csv(path)["code"].to_list() == ["A1", "A11", "B", "B1"]

    path.write_text(path.read_text().replace('A1,a1,"","","",""', "A1,a1,,,,keep"))
    call("--unassigned", str(todo))
    assert pl.read_csv(todo)["code"].to_list() == ["A11", "B", "B1"]
    assert "not filled in, 3: A11, B, B1" in capsys.readouterr().err
    with pytest.raises(SystemExit, match="neither a complete target"):
        call()
    assert not written.exists()

    path.write_text(path.read_text().replace('"","","",""', ",,,keep"))
    call()
    assert pl.read_csv(written)["action"].to_list() == [None, "keep", "keep", "keep", "keep"]


def test_build_hierarchy():
    parents = pl.DataFrame({"code": ["A"], "parent": ["B"]})
    assert build_hierarchy(pl.Series(["B"]), parents).rows() == [("A", "B"), ("B", None)]
    assert build_hierarchy(("A",)).schema == {"code": pl.String, "parent": pl.String}
    with pytest.raises(AlignmentError, match="not a data frame"):
        build_hierarchy(only("A"))
    with pytest.raises(AlignmentError, match="empty code"):
        build_hierarchy(["A", ""])
