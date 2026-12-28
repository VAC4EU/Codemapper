# Kinds in the report statistics

The `kind` column of the CSV files of `report_stats.py` is `SUBJECT:CHANGE`.
`SUBJECT` is the part of the mapping that changed: `mapping`, `meta`,
`vocabulary`, `version`, `concept` or `code`.

## Both reports

| kind                | description                                                                               |
|---------------------|-------------------------------------------------------------------------------------------|
| `mapping:saved`     | The command saved a new revision of the mapping                                           |
| `mapping:not saved` | The command did not save a revision: the remap did not change the mapping, or `--dry-run` |
| `mapping:failed`    | The command failed for the mapping, e.g. an invariant does not hold                       |

## migration

| kind                        | description                                                                                                     |
|-----------------------------|-----------------------------------------------------------------------------------------------------------------|
| `meta:default`              | A meta field was missing. The default was used                                                                  |
| `version:missing`           | A standard vocabulary had no version. It got `unknown`                                                          |
| `version:umlsFallback`      | The mapping had no UMLS version. A fallback was used for the UMLS vocabularies                                  |
| `vocabulary:renamed`        | A vocabulary got a new series name or a fixed version, e.g. `ICD10` → ICD10 1998, `free_text` → FREE_TEXT       |
| `vocabulary:merged`         | Several v1 vocabularies became versions of one series, e.g. `ICD10` and `ICD10_2019` → ICD10                    |
| `vocabulary:dropped`        | An obsolete vocabulary (`ICD10/CM`) was dropped with its codes                                                  |
| `concept:dropped`           | A legacy indexed concept without CUI was dropped                                                                |
| `concept:firstTag`          | A concept had several tags. Only the first was kept                                                             |
| `concept:tagToCodes`        | The tag of a concept was moved to its codes                                                                     |
| `concept:customDissolved`   | The pseudo-concept `C0000000` was removed. Its codes that are in no other concept are now codes without concept |
| `code:dropped`              | A legacy code without coding system or ID was dropped                                                           |
| `code:firstTag`             | A code had several tags. Only the first was kept                                                                |
| `code:tagsCombined`         | The tags of a code from several sources were combined into one                                                  |
| `code:customTermUnified`    | The custom versions of a code had different terms. All got the term of the latest version                       |
| `code:customVersionsLinked` | The custom versions of a code were linked to the same concepts                                                  |
| `code:withoutConcept`       | Codes in no concept (other than those of `C0000000`) are now codes without concept                              |
| `code:unknownLinksDropped`  | Links of concepts to codes that the mapping does not have were dropped                                          |

## remap

| kind                      | description                                                                                                          |
|---------------------------|----------------------------------------------------------------------------------------------------------------------|
| `vocabulary:customized`   | The database no longer has the vocabulary. It is custom now                                                          |
| `vocabulary:normalized`   | The vocabulary was custom. The database has it now. It is standard now                                               |
| `version:changed`         | The database has another version instead of a version of the mapping. It replaced it                                 |
| `version:added`           | The database has a version that the mapping did not have. It was added, no version was dropped                       |
| `version:dropped`         | The database no longer has a version of the mapping. It was removed, no version was added                            |
| `version:origin:FROM`     | The origin of a version changed from FROM, a UMLS release or `revision N`                                            |
| `code:added:active`       | The database has the code. The mapping did not have it. The code is active in its latest version                     |
| `code:added:suppressible` | As `code:added:active`, but all atoms of the code are obsolete or suppressible                                       |
| `code:added:obsolete`     | As `code:added:active`, but all atoms of the code are obsolete                                                       |
| `code:added:missing`      | As `code:added:active`, but the codes database does not have the code now                                            |
| `code:removed`            | The code was regular. The database no longer has it                                                                  |
| `code:customized`         | The code was regular. The database no longer has it. It is custom now                                                |
| `code:normalized`         | The code was custom. The database has it now                                                                         |
| `code:moved`              | The mapping and the database have the code in different concepts                                                     |
| `code:stateChanged`       | `enabled` or `tag` changed to agree with the versions of the same meaning                                            |
| `code:meaningChanged`     | The database has the code with a different meaning                                                                   |
| `code:ambiguous`          | The code has no concept. Its best-ranked terms are in more than one concept, so the remap adopted none. Not a change |
