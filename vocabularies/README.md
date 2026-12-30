# Vocabularies

This directory contains the configuration of all vocabularies in the codes
database. Run `comap import` to import the vocabularies.

- [`umls.csv`](#umlscsv): the UMLS vocabularies
- [`non-umls.csv`](#non-umlscsv): the non-UMLS vocabularies
- [`changed-meaning.csv`](#changed-meaningcsv): the codes that changed their meaning
- [`umls/`](#add-a-umls-release): the UMLS releases. The downloads are not in git.
- [`non-umls/`](non-umls/README.md): one directory for each non-UMLS vocabulary,
  and the library `non_umls` in `lib/`

A vocabulary has the name `NAME@VERSION`, for example `ICD10CM@2026`. `NAME` is
the series, and it must agree with `[A-Z][A-Z0-9_.]*`. A series can have more
than one version. When a newer version is available, a mapping can be remapped to
update the codes to the new coding system version.

CodeMapper uses UMLS concepts to connect codes that have the same meaning in
different vocabularies. There are two types of vocabularies:

- **UMLS vocabularies** are part of the UMLS. The UMLS gives the concepts of each
  code.
- **Non-UMLS vocabularies** come from other sources, which give only codes and
  terms. Thus, a script *aligns* the vocabulary: for each code, it finds a similar
  code in a different vocabulary, the *target*. The code then gets the concept of
  its target. For example, a code of `ICD10DA` gets the concept of the same code
  in `ICD10`. Some codes have no target, and thus no concept.

## `umls.csv`

Each row is one version of a UMLS vocabulary:

```csv
vocabulary,version,position,release
ICD10CM,2026,1,2025AB
```

| Column       | Value                                                          |
|--------------|----------------------------------------------------------------|
| `vocabulary` | The name of the series                                         |
| `version`    | The version of the vocabulary in the UMLS                      |
| `position`   | The order of the version in its series: 1 for the oldest       |
| `release`    | The UMLS release that `comap import` reads the vocabulary from |

If you change the `release` of a row, `comap import` imports the vocabulary again.

## `non-umls.csv`

Each row is one version of a non-UMLS vocabulary:

```csv
vocabulary, version,  position, revision, assign_targets
ICD10DA,    20260713, 1,        1,        ICD10@1998 ICD10CM@2026 SNOMEDCT_US@2025_09_01
```

Each version has a directory in `non-umls/`, with a Python script that reads the
codes and aligns them. Refer to [non-umls/README.md](non-umls/README.md) for the
columns, the scripts, and the
[current vocabularies](non-umls/README.md#the-current-vocabularies).

## Order and positions

`comap import` imports the vocabularies in this order:

1. The rows of `umls.csv`, from top to bottom.
2. The rows of `non-umls.csv`, from top to bottom.

A non-UMLS vocabulary must be below the non-UMLS vocabularies that it assigns to.

A series can have versions in the two files. For example, `ICD10@1998` is in
`umls.csv` with position 1, and `ICD10@2019` is in `non-umls.csv` with position 2.
The positions of a series in the two files must be 1, 2, 3, and so on, without
gaps.

Do not remove the row of a vocabulary that is in the database. If a row is
missing, `comap import` stops.

## `changed-meaning.csv`

This file contains the codes whose meaning is different from the latest older
version of the series that has the code:

```csv
vocabulary,version,code
ICD10,2019,C83.1
```

Each `comap import` writes these codes to the database. A remap moves `enabled`
and `tag` only between versions of a code with the same meaning.

## Add a UMLS release

1. Download and expand the release in `umls/`. The download uses the UMLS API key
   in `.env`:

   ```sh
   cd umls
   npx dotenv-cli -e ../../.env -- make download expand UMLS_VERSION=2026AA
   ```

2. Compare the release with `umls.csv`:

   ```sh
   comap umls --version 2026AA outdated
   ```

   The command shows the status of each series. It also prints the rows for the
   new versions.

3. Add these rows to `umls.csv`, or change the `release` of the rows.
4. Import the vocabularies.

## Import

Run `comap import` in the root of the repository. Or, give the directory
`vocabularies` with `--dir`.

```sh
make vocabularies-import                          # comap import: all vocabularies that are not up to date
comap import ICD10CM@2026                         # only this vocabulary
comap import ICD10CM@2026 --dry-run               # import, print the stats, and roll back
comap import ICD10CM@2026 --reimport --dry-run    # also when it is up to date
```

`comap import` does these steps:

1. It checks `umls.csv`, `non-umls.csv`, `changed-meaning.csv`, and
   `non-umls/series.csv`.
2. It shows the vocabularies that it will import and asks you to confirm. With
   `--yes`, it does not ask.
3. It imports each vocabulary, in the [order](#order-and-positions) of the files.
   A UMLS vocabulary comes from its release in `umls/`. Refer to
   [non-umls/README.md](non-umls/README.md#import-comap-import) for the steps of a
   non-UMLS vocabulary. In one transaction, it deletes the old vocabulary, writes
   the new vocabulary, and checks the invariants. If this transaction has an
   error, the old vocabulary stays.
4. After each vocabulary, it prints its stats: the codes, terms, parent-child
   relations, roots, concepts, code concepts, and codes without a concept, and
   the codes with a concept of each import step and relation. If the import
   replaces a vocabulary, it compares them with the stats of the old vocabulary.

A vocabulary is up to date if the database has it from the same release or
revision. `comap import` does not import a vocabulary that is up to date, unless
you give `--reimport`.

`--dry-run` does all the steps and the checks in one transaction for each
vocabulary. Then it prints the stats and rolls back.

After the import, check the invariants of the codes database:

```sh
comap vocabularies check
```

Refer to [codes_invariants.md](../codes_invariants.md) for the invariants.
