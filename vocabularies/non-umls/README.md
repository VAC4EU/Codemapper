# Non-UMLS vocabularies

This document tells you how to add a vocabulary that is not in the UMLS. It also
tells you how to change a vocabulary of this type.

## Overview

The codes of a UMLS vocabulary have concepts from the UMLS. A non-UMLS
vocabulary has only codes and terms. Thus, you must *align* a non-UMLS
vocabulary. To align a vocabulary, you assign each code to a code of a
vocabulary in the database. This code is the *target*. The code gets the primary
concept of its target.

Each version of a vocabulary has one directory, `NAME@VERSION`. This directory
contains the script `generate.py`. The script writes three tables to
`NAME@VERSION/generated/`. `comap import` reads these tables:

| Table           | Columns                                                           | Content                                                      |
|-----------------|-------------------------------------------------------------------|--------------------------------------------------------------|
| `codes.csv`     | `code`, `term`                                                    | All codes, each with its preferred term                      |
| `hierarchy.csv` | `code`, `parent`                                                  | The parents and the roots. Refer to [Hierarchy](#hierarchy)  |
| `targets.csv`   | `code`, `action`, `vocabulary`, `target_code`, `relation`, `step` | The result for each code. Refer to [Results](#results)       |

The directory `generated/` is not in git. Do not change the files in
`generated/`. Each run of the script replaces them.

```
ICD10DA@20260713/
├── generate.py        the script
├── manual.csv         manual decisions (optional)
├── resources/         downloaded files      (not in git)
└── generated/         written by the script (not in git)
    ├── codes.csv
    ├── hierarchy.csv
    └── targets.csv
```

The scripts use the library [`non_umls`](non_umls). This library has functions
for the steps that all alignments use.

Two files outside the directory describe the vocabulary:

- [`../non-umls.csv`](../non-umls.csv): one row for each version
- [`series.csv`](series.csv): the description of each series that has no UMLS version

## Add a vocabulary

1. Make the directory `NAME@VERSION`.
2. Write the script [`generate.py`](#generatepy).
3. Make the script executable.
4. Add a row to `../non-umls.csv`. Put the row below the rows of its non-UMLS
   targets:

   ```csv
   vocabulary,version,position,revision,assign_targets
   ICD10DA,20260713,1,1,ICD10@1998 ICD10CM@2026 SNOMEDCT_US@2025_09_01
   ```

   | Column           | Value                                                                                 |
   |------------------|---------------------------------------------------------------------------------------|
   | `position`       | The order of the version in its series: 1 for the oldest, then 2, 3, and so on       |
   | `revision`       | 1 for a new vocabulary. Increase it to import the vocabulary again                    |
   | `assign_targets` | All vocabularies that the alignment can assign to, as `NAME@VERSION`, with spaces between |

   The positions of a series count over `../umls.csv` and `../non-umls.csv`. Refer
   to [Order and positions](../README.md#order-and-positions).

5. If the series has no UMLS version, add its description to `series.csv`:

   ```csv
   vocabulary,description
   ICD10DA,"ICD-10, Danish Edition"
   ```

   A series with a UMLS version, for example ICD10, gets its description from the
   UMLS. Do not put this series in `series.csv`.

6. Run the script:

   ```sh
   ICD10DA@20260713/generate.py
   ```

7. Change the alignment until each code has a result. Then run the script again.
8. Import the vocabulary:

   ```sh
   comap import ICD10DA@20260713
   ```

## `generate.py`

```python
#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.12"
# dependencies = ["non-umls", "polars"]
#
# [tool.uv.sources]
# non-umls = { path = "../non_umls", editable = true }
# ///

def codes() -> pl.DataFrame:
    download()
    return read_sks()


def align(codes: pl.DataFrame, manual: Manual, assign_targets: AssignTargets) -> Alignment:
    icd10 = assign_targets["ICD10@1998"].codes

    category = pl.col("code").str.contains(r"^[A-Z][0-9]{2}$")
    parents = prefix_parents(codes, "code_dot", ranges=True).filter(~category)

    return Alignment(
        hierarchy=build_hierarchy(codes.filter(category)["code"], parents),
        targets=start_targets(codes, manual)
        .match_codes(icd10, on="code_dot", step="Same code in ICD10")
        .inherit(parents, step="Nearest ancestor in ICD10")
        .table(),
    )


if __name__ == "__main__":
    run(codes, align)
```

The script has two functions:

- `codes` downloads the resources and reads the codes. It does not use the
  database. It returns a data frame with the [columns of `codes.csv`](#overview).
  The data frame can also have other columns for `align`. A column can have a list
  for each code, for example the CTV3 codes of the crosswalk of `RCD2`.
- `align` gets the codes, the decisions in [`manual.csv`](#manualcsv), and the
  [vocabularies](#vocabularies-in-the-database) that the alignment can assign to.
  It can read other downloaded resources, for example the WHO map of `ICD10`.

`run` writes only the columns `code` and `term` to `codes.csv`. It stops with an
error if one of these conditions is true:

- A code is empty.
- A code has no term.
- A code is in more than one row.

`align` returns an `Alignment` with two tables:

- `hierarchy`: the [hierarchy](#hierarchy) table. `run` writes it to
  `hierarchy.csv`. `build_hierarchy` makes this table from the roots and the
  parents. The table can also have other columns.
- `targets`: the [targets](#targets) table. `start_targets(codes, manual)` starts
  this table with the targets and the `ignore` rows of `manual.csv`. Each step then
  gives a result to more codes, in the order of [priority](#priority). `.table()`
  adds the `keep` rows of `manual.csv` and returns the table.

`run` shows a summary and writes the tables to `generated/`. Then `comap`
[checks](#checks) all tables. If the check finds an error, the tables stay in
`generated/`. Thus, you can examine them.

Obey these rules when the script reads the resources:

- If a file is already in `resources/`, do not download it again.
- Make sure that the version is correct. If the URL has no version, the script
  must stop with an error when the download can be a different version. `ICD10DA`
  does this.
- If a resource is not public, the script must stop with an error. The message
  must tell where to put the resource.

## How `comap import` runs the script

`comap import` runs `generate.py` in its directory, with these variables:

| Variable             | Value                       |
|----------------------|-----------------------------|
| `COMAP_BIN`          | The `comap` that runs it    |
| `COMAP_DATABASE_URL` | The codes database          |

The script must:

- Write its tables to `generated/`. This directory is there and has no old tables.
- Return an error code if it stops with an error.
- Obey [`manual.csv`](#manualcsv), if this file is there.

The script can read the other vocabularies as CSV:

```sh
"$COMAP_BIN" vocabulary ICD10@1998 print-codes-csv        # preferred terms
"$COMAP_BIN" vocabulary ICD10@1998 print-terms-csv        # all terms
"$COMAP_BIN" vocabulary ICD10@1998 print-relations-csv    # PC: from parent to child
```

`non_umls` runs these commands for the `Vocabulary` objects in `assign_targets`.

## Results

Each code must have one of these results in `targets`:

| Result       | `action` | `vocabulary`, `target_code` | In the database                    |
|--------------|----------|-----------------------------|------------------------------------|
| has a target | empty    | set                         | With the concept of the target     |
| is kept      | `keep`   | empty                       | Without a concept                  |
| is ignored   | `ignore` | empty                       | Not there. It cannot be a parent   |

A code can have more than one target, with one row for each target. A code
without a row is an error.

`step` tells where the row comes from. The database keeps the step of each target
in `import_step`. The summary shows the number of codes for each step.

`relation` is `exact`, `narrower`, `broader`, `related`, `disjoint`, or empty.
`narrower` tells that the code is more specific than its target.

### Priority

The first step that has a row for a code gives the result of the code. This
result includes all rows of that step for the code. `run` uses this order:

1. The targets and the `ignore` rows of `manual.csv`, from
   `start_targets(codes, manual)`.
2. The steps after `start_targets`. Usually, these are crosswalks, matches on code
   or term, `inherit`, and `keep` or `ignore` with a rule.
3. The `keep` rows of `manual.csv`, from `.table()`.

To replace the targets of a step, put a different step before it.

`inherit` uses the targets from `manual.csv` and from the steps before it. Put
`inherit` after the steps that give results to the ancestors. You can use
`inherit` more than one time.

`run` stops with an error if `targets` does not contain the rows of `manual.csv`.
`run` prints a warning if a later step gives an `exact` target to a kept or
ignored code. In this condition, the decision is possibly out of date.

### `keep` and `ignore`

Use [`manual.csv`](#manualcsv) for decisions about single codes. If one reason
applies to many codes, use a rule:

```python
.keep(codes.filter(pl.col("code").str.starts_with("V")), step="Traffic accidents")
```

Do not use `.keep(codes, ...)` for all the codes that have no result. If you do
this, you do not see the codes that you forgot. Put these codes in `manual.csv`.

## The library

The parameter `step` is necessary where the signature has it. `relation` can be a
value, `None`, or a polars expression, for example `pl.col("relation")`.

### Vocabularies in the database

`assign_targets` is a dictionary. It contains the `assign_targets` of the
vocabulary in `non-umls.csv`, by `NAME@VERSION`. The script cannot read other
vocabularies. If you use a name that is not in the dictionary, the script stops
with an error.

| Table                                  | Columns                              |
|----------------------------------------|--------------------------------------|
| `assign_targets["ICD10@1998"].codes`   | `vocabulary`, `code`, `term`         |
| `assign_targets["ICD10@1998"].terms`   | `vocabulary`, `code`, `type`, `term` |
| `assign_targets["ICD10@1998"].parents` | `vocabulary`, `code`, `parent`       |

The library reads a table from the database when you use the table for the first
time.

### Targets

`start_targets(codes, manual)` starts the targets. Each method below adds a step
and returns a new `Targets`. A step gives results only to the codes that have no
result. `match_codes` and `match_terms` use the table `codes`. To use a different table,
give `table`.

**`.match_codes(codes, on="code", *, step, relation="exact", table=codes)`** finds the
values of the column `on` of `table` in the codes of a vocabulary. `table` can be
a crosswalk with more than one row for a code. A value that is not in the
vocabulary gives no row. Thus, a later step can give a result to the code.

**`.match_terms(terms, on="term", *, step, relation="exact", table=codes)`** finds
a code that has the same term. The two terms must be fully equal, also in upper
and lower case. If more than one code has the term, the method selects in this
order:

1. A code that has the term as its preferred term.
2. A code that has the term as a synonym.
3. A code that has the term as an obsolete term.

**`.inherit(parents, *, step, relation="narrower")`** gives each code the targets
of its nearest ancestor that has targets. It does not use the ancestors that are
kept or ignored.

**`.keep(codes, *, step)`** and **`.ignore(codes, *, step)`** give a result to all
codes of the table.

**`.add(table)`** adds a step from a data frame with the columns of `targets.csv`.

**`.table()`** returns the data frame. It adds the `keep` rows of `manual.csv` for
the codes that have no result.

### Hierarchy

In `hierarchy.csv`, a code can have more than one parent. A row with an empty
parent identifies a root. A root is a code without a parent. A root cannot have
other parents, but it can have ignored parents. If all parents of a code are
ignored, the code must be a root.

**`build_hierarchy(roots, parents=None)`** adds a row with an empty parent to
`parents` for each code in `roots`. `roots` is a list or a series of codes.

**`prefix_parents(codes, on="code", *, ranges=False)`** gets the parent from the
values of the column `on`. The parent is the longest different value that is a
prefix. For example, `A00` is the parent of `A00.1`. With `ranges`, a code such as
`A00-A09` is the parent of the codes and the smaller ranges in it. A code that is
a prefix has priority over a range.

**`parents_from_targets(targets, target_parents)`** gets the parents from the
hierarchy of the targets. `targets` is a targets table. `target_parents` is the
table `parents` of the target vocabulary. If code `a` has target `x`, and `y` is
the parent of `x`, then all codes with target `y` become parents of `a`.

## Checks

This command checks the three tables in `generated/`. It does not run the script,
and it does not change the database:

```sh
comap vocabularies check-tables ICD10DA@20260713
```

`generate.py` runs this command at the end. `comap import` does the same checks.
The targets must be in the database.

- The codes are unique, and no code or term is empty.
- All codes in the other tables are in `codes.csv`.
- Each code has exactly one of the [three results](#results).
- No code has the same target two times or the same parent two times.
- No row of `targets.csv` has an empty `step`.
- Each imported code has a parent that is also imported, or it is a root. A root
  has a row with an empty parent in `hierarchy.csv`. A root has no imported parent.
- For the codes in `manual.csv`, `targets.csv` has exactly the rows of
  `manual.csv`.
- Each target vocabulary is in `assign_targets`.
- Each target code is in its target vocabulary.

If a target has no primary concept, `comap` prints a warning. Then it imports the
code without the concept of that target.

Only `comap import` checks the [invariants of the codes
database](../../codes_invariants.md). For example, it makes sure that the
hierarchy has no cycle.

## `manual.csv`

This file contains the manual decisions about single codes. The file is optional.
Its name is always `manual.csv`, and it is in the directory of the script.

Its rows have two functions:

- **The targets and the `ignore` rows come first.** No step can change them.
  `inherit` uses these targets.
- **The `keep` rows come last.** These rows are for the codes that get no result
  from a step.

The script stops with an error if a step gives a target to a code with `keep` in
the file. It also stops if a step ignores such a code. To correct this, change the
script, or change or delete the row in `manual.csv`. If a step also keeps the
code, the script only prints a warning.

```csv
code,term,target_vocabulary,target_code,relation,action
C991,…,SNOMEDCT_US@2025_09_01,246455001,,
D991.0000,"Utbruddssykdom definert av FHI, fordøyelsessystemet",,,,keep
```

| Column              | Necessary | Content                                                  |
|---------------------|-----------|----------------------------------------------------------|
| `code`              | yes       | A code of the vocabulary                                 |
| `target_vocabulary` | yes       | `NAME@VERSION`, or empty                                 |
| `target_code`       | yes       | The target code, or empty                                |
| `action`            | yes       | `keep` or `ignore`, or empty if the row has a target     |
| `relation`          | no        | The relation to the target                               |
| all other columns   | no        | The script does not read them. For example, the term or a comment |

A row must have a target or an action. A code with `keep` has only one row. To give
a code more than one target, use one row for each target.

## Work on an alignment

Run the script. The script does not change the database:

```sh
cd ICD10DA@20260713
./generate.py
```

```
codes  action  step
   59          Manual assignments
10472          Same code in ICD10
13564          Nearest ancestor in ICD10
   52          Same code in ICD10CM
    9          Nearest ancestor in ICD10CM
  286  keep    Kept manually
24442 codes: 24156 with a target, 286 kept, 0 ignored, 0 unassigned
```

To work only on `codes`, run `./generate.py --read-only`. This option does not
use the database. It runs `codes` and its checks, and shows the codes. It writes
no file.

The script reads the codes database through `comap`, with the same
`COMAP_DATABASE_URL`. If `comap` is not on the `PATH`, set `COMAP_BIN`:

```sh
cargo build --bin comap
export COMAP_BIN=$PWD/target/debug/comap
```

### Complete `manual.csv`

`--unassigned FILE` writes the codes without a result to a new file. This file
has the columns of `manual.csv`. The option writes no other file. With this
option, the script does not read the rows of `manual.csv` that have no target and
no action. Without this option, these rows are an error.

To start the file, do these steps:

1. Run `./generate.py --unassigned manual.csv`.
2. Give each row a target or an action.
3. Run `./generate.py`.

To add codes later, do these steps:

1. Run `./generate.py --unassigned todo.csv`. The file also contains the codes of
   the rows in `manual.csv` that are not complete.
2. Delete these rows from `manual.csv`.
3. Give each row in `todo.csv` a target or an action.
4. Make sure that `todo.csv` and `manual.csv` have the same columns.
5. Add the rows of `todo.csv`, without the header, to `manual.csv`:
   `tail -n +2 todo.csv >> manual.csv`
6. Run `./generate.py`.

To change a decision, edit its row. If you delete the row, the steps give a result
to the code again.

To change the library, run its tests with `uv run pytest` in `non_umls`.

## Import: `comap import`

Refer to [Import](../README.md#import) for the general steps of `comap import` and
for `--dry-run`.

```sh
comap import ICD10DA@20260713                 # only this vocabulary
comap import ICD10DA@20260713 --align-only    # stop before the import
```

Before the import, `comap import` also makes sure that each `generate.py` is
there. For each non-UMLS vocabulary, it does these steps before the transaction:

1. It runs the script.
2. It reads and checks the tables.
3. It makes sure that the alignment uses only the vocabularies in
   `assign_targets`. With `--align-only`, it stops here.

`--align-only` skips the UMLS vocabularies.

### When `comap import` imports a vocabulary again

A vocabulary is up to date if the database has it with the same revision.
`comap` does not find changes of the script, the library, `manual.csv`, or the
resources. After such a change, increase `revision`.

`--align-only` and `--dry-run` also do not do the steps for vocabularies that are
up to date, unless you give `--reimport`. To try a change before you increase
the revision, [run the script](#work-on-an-alignment), or use `--reimport
--dry-run`.

With `--dry-run`, a vocabulary and its target must be in separate runs, because
the script reads its targets from the database.

The database also keeps the revision or the UMLS release of each target, for
example `non-umls:revision=1;targets=MDR@27.0:2024AB`. If a target changed after
the import, `comap import` stops. It continues only after you increase the
revision of the vocabulary. For example, a new revision of ICD10@2019 also needs
new revisions of ICDO3 and ICPC2B.

### Descriptions

Each import writes the descriptions of `series.csv` to the database. To write
only the descriptions, run this command:

```sh
make vocabularies-descriptions    # comap vocabularies write-descriptions
```

## The current vocabularies

| Vocabulary         | Source                                                    | Parents                                        | Targets, in the order of priority                                                                                                |
|--------------------|-----------------------------------------------------------|------------------------------------------------|----------------------------------------------------------------------------------------------------------------------------------|
| `ICD10@2019`       | WHO ClaML release (download)                              | From the codes                                 | `manual.csv`, WHO map to MedDRA. V codes and unmapped codes are kept. "Emergency use of" codes are ignored. Then from ancestors |
| `ICD10DA@20260713` | SKS of Sundhedsdatastyrelsen (archive in git)             | From the codes. V codes are roots              | `manual.csv`, codes of ICD10 and their ancestors, codes of ICD10CM and their ancestors                                           |
| `ICDO3@2`          | ICD-O-3.2 morphology of the IARC (`data/`)                | None. All codes are roots                      | `manual.csv`, equal terms in nine vocabularies                                                                                   |
| `ICPC2B@2025`      | Code register of Helsedirektoratet (`data/`)              | From the register. The `.0000` codes are roots | `manual.csv`, the ICD-10 code of the register, its WHO category, the ICPC-2 code                                                 |
| `MEDCODEID@202506` | CPRD Aurum code browser (`data/`, not public)             | From the targets                               | SNOMED CT code of the dictionary. Codes of SNOMED extensions are kept                                                            |
| `RCD2@20200401`    | NHS data migration tables, terms also from CPRD (`data/`) | From the codes                                 | NHS crosswalk to CTV3 (RCD), equal terms in RCD                                                                                  |

The directory `data/` is in the root of the repository. It is not in git. If a
file is missing in `data/`, get it from its source.
