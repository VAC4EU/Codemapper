# Codes database invariants

Schema: `crates/comap-codes/migrations/`. "Enforced" is by a constraint, or by
the check before each import commits (`Codes::check_vocabulary_invariants`,
`Codes::check_meaning_invariants`; a violation rolls the import back).
`comap vocabularies check` checks the database. The status column shows the
current `comap-codes` database (2026-11-06).

## Vocabularies

| ID | Enforced     | Status | Invariant                                                                             |
|----|--------------|--------|---------------------------------------------------------------------------------------|
| V1 | import check | holds  | The positions of a series are 0..n-1 (0 is the latest)                                |
| V2 | import check | holds  | A vocabulary with UMLS origin has only terms with atoms, any other only terms without |
| V3 | import check | holds  | Series names match `[A-Z][A-Z0-9_.]*`                                                 |
| V4 | import check | fails for the non-UMLS series until `make vocabularies-descriptions` | The series of a vocabulary has a description |

## Codes and terms

| ID | Enforced          | Status           | Invariant                                                                                    |
|----|-------------------|------------------|----------------------------------------------------------------------------------------------|
| C1 | import check      | holds            | Every code has a term                                                                        |
| C2 | import check      | holds            | Codes are not empty and trimmed                                                              |
| T1 | `umls_atom_whole` | holds            | A term has all atom columns or none (`umls_tty`, `umls_suppress`, `umls_rank`, `concept_id`) |
| T2 | import check      | holds            | `umls_suppress` ∈ {N, O, E, Y}                                                               |
| T3 | import check; RCD2 `generate.py` fills terms from CPRD and `terms.csv`, drops `13m3.` | holds | Terms are not empty |

## Concepts

| ID | Enforced                                                         | Status             | Invariant                                            |
|----|------------------------------------------------------------------|--------------------|------------------------------------------------------|
| K1 | import check; `delete_vocabulary` removes concepts without codes | holds              | Every concept has a code                             |
| K2 | import check                                                     | holds              | `umls_cui` matches `C[0-9]{7}`                       |
| K3 | no                                                               | not checked (slow) | Every concept has a name (`concepts_preferred_term`) |

## Code concepts

| ID | Enforced                       | Status        | Invariant                                                                            |
|----|--------------------------------|---------------|--------------------------------------------------------------------------------------|
| L1 | import check                   | holds         | A UMLS code's concepts are exactly the concepts of its terms, obsolete ones included |
| L2 | import check | not checkable before reimport (no `target_code_id` yet) | A non-UMLS code's concepts are the primary concepts of their targets (`code_concepts.target_code_id`); a UMLS code's concepts have no target |

`target_code_id` is `ON DELETE SET NULL`: replacing a target vocabulary leaves
the links of the non-UMLS vocabularies that target it without a target until
they are imported again, which their changed target fingerprints require.

Obsolete atoms link codes to concepts, by decision: 484,458 code concepts
exist only through obsolete atoms (SNOMEDCT_US 172,601, SCTSPA 112,337, RXNORM
97,795, RCD 61,768, MDR 18,645, …), and the mappings rely on them. For the
same reason, a code with only obsolete terms has the primary concept of those,
so that non-UMLS codes assigned to inactive codes (44,019 RCD2 codes to retired
RCD@1999 codes, 19,805 MEDCODEID codes to inactive SNOMEDCT_US concepts) keep a
concept. In the
latest revisions, 176,450 concept links of 635 of 782 mappings in the new
format (median 18% of a mapping's links), and 533,938 of 1,700 of 2,654 in the
old format, are such links; without them, 161,841 code-versions of the new
format would be in no concept. 

## Primary concepts

The primary concept of a code (`Codes::primary_concepts_by_id`): of a code with
UMLS terms, the concept of its best-ranked terms (obsolete last, then
suppressible, then `umls_rank` descending, so obsolete terms decide only for a
code without others); of another code, its only concept. A code whose best-ranked terms are in several concepts, or a non-UMLS
code with several concepts, has none (`Primary::Tied`): it is not adopted by
the remap, which lists it in `RemapReport::ambiguous`, and a non-UMLS code
assigned to it gets no concept from it.

| ID | Enforced      | Status          | Invariant                                         |
|----|---------------|-----------------|---------------------------------------------------|
| P1 | `primary_concepts_by_id` returns a map by code and fails on a second row; `Primary` has one concept or none (`Tied`) | holds | A code has at most one primary concept |
| P2 | no            | follows from L1 | The primary concept is among the code's concepts  |

Ties, 2026-11-06: MTHICD9 3,750 of 9,779 codes (entry terms, ET), HL7V3.0 399
(codes shared by code systems), SNMI 76 (hierarchy headings), MTH 54 (internal
codes), SNM 1 (`NOCODE`, 1,475 concepts), ICPC2ICD10DUT 1. Mappings use
MTHICD9 (1,043), SNM (259), SNMI (25), ICPC2ICD10DUT (4); ICDO aligns to SNM
and MTHICD9 with `assign on-term`.

## Meanings

| ID | Enforced                            | Status | Invariant                                                             |
|----|-------------------------------------|--------|-----------------------------------------------------------------------|
| M1 | check after syncing meaning changes | holds  | A meaning change marks a code that an older version of the series has |

## Relations

| ID | Enforced                                             | Status                                                                    | Invariant                                      |
|----|------------------------------------------------------|---------------------------------------------------------------------------|------------------------------------------------|
| R1 | FKs                                                  | holds                                                                     | Both codes of a relation are in its vocabulary |
| R2 | import check; the UMLS import skips self relations   | **3,875 violations** (SNMI 3,873, HL7V3.0 1, SNM 1) until reimport        | No code is its own parent                      |
| R3 | import check, except SNM and SNMI (`ACYCLIC_EXEMPT`) | holds; SNM (30,937 codes on or below a cycle) and SNMI (1,943) are exempt | The parent–child relation is acyclic           |
