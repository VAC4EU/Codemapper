Announce
- different ICD10 versions displayed separately for now, proper version support coming soon
- huge decendant codes for MEDCODEID (no hierarchy before). include_descendants per vocabulary?

## Pre migration

- [x] consolidate DB migrations
- [ ] drop `# Migration` from README.md
- [ ] update README.md
- [ ] identify places where ties are broken arbitrarily (one element is chosen
      from several without clear criterion)
- [x] drop MTH NOCODE
- [ ] exclude disabled codes from descendants, remove option (after comparison)
      

- [x] add `umls_rank` in table `terms`
- [x] add references from code_concepts to terms (from MRCONSO) 
- [ ] include other terms in v2 CodeVariants with associations to concepts, and
      display those in the concepts view
- [ ] descendant codes in codelist csv: mention parents that are not in the mapping
- [ ] drop crates/comap-server/src/code_mapper/model.rs in favor of v2.rs

- [ ] vocabularies/non-umls/ICD10@2019/manual.csv: replace `keep`
- [x] include `compat` in the format migration
- [x] drop code_ancestors?
- [x] typed sql in comap-server
- [x] ./PLAN-mapping-data-versions.md
- [x] split into crates comap-{core,codes,app,server}
- [x] ./PLAN-unassigned-codes.md
- [x] avoid mapping state deserialization/serialization when retrieving
      revisions of the latest format version, and only deserialize when saving
      to check validity
- [x] make `--field` part of the selector arguments, not next to it
- [ ] `Assignments::inherit` replace reach (in BFS list) by distance (in tree)
- [x] typed JSON (ts-rs) for comap_app::model and endpoints
- [x] replace `Api` (crates/comap-codes/src/db/api.rs) by something like `AppPool` (crates/comap-app/src/app_pool/mod.rs)
- [x] create indexes for faster loading of topics: `CREATE INDEX ON review_topic (case_definition_id); CREATE INDEX ON review_message (topic_id);`
- [ ] replace the model types where possible comap-server/src/code_mapper/model.rs
- [ ] use custom extractors for authorization check, with required role in type
- [x] code lists: Use the most specific tagged ancestor to describe a descendant (it's currently rather arbitrary)
- [ ] an explicitly tagged code shouldn't be emitted again as a descendant (some descendants are also included in the mapping but with a different tag than the ancestor)
- [x] replace vocabulary `config.toml` with `print-codes` and `align.comap`
- [x] replace `print-codes`, `align.comap` and `comap align` with `generate.py` and the Python library `comap-align`
- [ ] why split `comap_server::Config` and Config in crates/comap-server/src/main.rs?
- [ ] ensure in code and documentation that the implementations of the mapping formats are self-contained to avoid that changes in types elsewhere change the format
- [x] `TESTING_WORKER_THREADS TESTING_MAX_CONNECTIONS TESTING_STATEMENT_TIMEOUT` in comap-server.toml
- [ ] expose comap_app::versions::v2::* (the latest version) in comap_app::versions::* 
- [ ] ICD10 1998 hierarchy gap: 1,042 four-character codes (e.g. C53.1, C15.0,
      Y47.4) and 145 three-character codes have no parent in the new DB. The old
      export lists them under range codes such as C51-C58.9; the new one cannot
      reach them. It shows up in three mappings here, 262 of the codes in
      SURGERY (MmImTUkKfXu).
- [ ] `ignoreTermTypes`: the Java server dropped terms of these term types
      (MRCONSO `tty`); comap-ng ignores them. The frontend sends them to
      `umls-concepts`, but `ConceptsRequest` has no such field. Apply them in
      the concept lookup, remap, import and descendants, or remove them.
- [ ] remap: ensure that all codes and concepts from the server mapping are included in the result of the remap (maybe disabled)

## Post migration

- enable option to exclude disable codes in descendants
- frontend: two-row header. Top row: logo (home), breadcrumb `Folders ▾ ›
  folder › mapping` with meta chips and lock, user menu (account, users, news,
  feedback, logout). Second row: tabs left, page actions (undo, redo, save,
  download) right, unsaved changes as a dot on save
- frontend: show counts in the tabs (concepts, codes, coding systems of a
  mapping; mappings of a folder)

### ICD10DA problem V*

They're Danish placenta-weight codes that the old Java backend wrongly attached
to transport-accident concepts. The new import leaves them without a concept on
purpose, and they're correct that way. The real problem is in one code list: the
old backend exports them as trauma codes.

What these codes are. Of the 149 ICD10DA some concept -> none lines, 124 are V
codes. In the Danish SKS, V00–V99 are measurement codes, e.g. V0120
"Placentavægt 120 gram" (placenta weight 120 g) and V2100 "Placentavægt 2100
gram". In WHO ICD-10, V01–V99 are transport accidents. The two share code
letters and nothing else.

How the old backend got it wrong. It mapped ICD10DA to ICD-10 by code, so V0120
became ICD-10 V01.2, concept C0476725 "Pedestrian injured in collision with
pedal cycle". All 124 cases are in one mapping, TRAUMA (AAdGTceL2Pr). Its old
export lists them as narrow trauma codes, for example:

Trauma,ICD10DA,V0120,Placentavægt 120 gram,C0476725,Pedestrian injured in
collision with pedal cycle,narrow,...

So anyone using the old TRAUMA code list on Danish data would count
placenta-weight records as traffic accidents.

What the new import does. The ICD10DA alignment keeps the V section flat. It
assigns only the 25 V codes in manual.csv (e.g. VRA10) and keeps the
other 258 without a concept (unassigned keep). For the 124 trauma cases that's
the right outcome: the remap leaves them unassigned, and adoption can't move
them anywhere because they have no primary concept.

The other 25 ICD10DA cases aren't a problem. The 2025AB UMLS moved those ICD-10
codes into new CUIs, so the codes do have concepts now, just different ones. For
example F849 is in C5979952 instead of C0524528, and C004 in C5980021 instead of
C0733940. The remap adopts the new concept.

What's left to do:
- In TRAUMA, the 124 placenta-weight codes stay in the mapping as unassigned
  codes. Revisions keep codes, so a remap won't remove them. Someone should
  disable or remove them, and the old TRAUMA code list should be treated as
  wrong for ICD10DA.
- The remaining 28 non-V ICD10DA codes without a concept include A97 dengue,
  B98, Z06 and Z07. They're Danish extensions that neither ICD10@1998 nor
  ICD10CM has. They could get a manual assignment in manual.csv.

