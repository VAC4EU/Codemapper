CREATE TABLE vocabulary_series (
    vocabulary_series_id SERIAL PRIMARY KEY,
    name      TEXT NOT NULL UNIQUE,
    description TEXT
);

CREATE TABLE vocabularies (
    vocabulary_id        SERIAL PRIMARY KEY,
    vocabulary_series_id INTEGER NOT NULL REFERENCES vocabulary_series,
    version              TEXT NOT NULL,
    origin               JSONB NOT NULL,
    -- index of the version within its series, 0 for the latest
    position             INTEGER NOT NULL,
    UNIQUE (vocabulary_series_id, version)
);

CREATE VIEW vocabularies_series AS
SELECT * from vocabulary_series
JOIN vocabularies USING (vocabulary_series_id);

CREATE VIEW vocabularies_latest AS
SELECT vocabulary_series_id, vocabulary_id, version
FROM vocabularies
WHERE position = 0;

CREATE TABLE codes (
    code_id       SERIAL PRIMARY KEY,
    vocabulary_id INTEGER NOT NULL REFERENCES vocabularies ON DELETE CASCADE,
    code          TEXT NOT NULL,
    UNIQUE (vocabulary_id, code),
    UNIQUE (code_id, vocabulary_id) -- for FK in relations
);

CREATE INDEX ON codes (vocabulary_id, upper(code) text_pattern_ops);

-- Codes whose meaning differs from the code in the latest older version of the
-- series that has it
CREATE TABLE code_meaning_changes (
    code_id INTEGER PRIMARY KEY REFERENCES codes ON DELETE CASCADE
);

-- The number of meaning changes of the code up to its version: the versions of
-- a code with the same number have the same meaning
CREATE VIEW codes_meaning AS
SELECT c.code_id,
       (SELECT count(*)
        FROM code_meaning_changes
        JOIN codes c2 USING (code_id)
        JOIN vocabularies v2 USING (vocabulary_id)
        WHERE c2.code = c.code
          AND v2.vocabulary_series_id = v.vocabulary_series_id
          AND v2.position >= v.position)::INTEGER AS meaning
FROM codes c
JOIN vocabularies v USING (vocabulary_id);

CREATE TYPE term_type AS ENUM (
  'abbreviation',
  'attribute',
  'entry_term',
  'expanded',
  'hierarchical',
  'obsolete',
  'other',
  'preferred',
  'synonym'
);

CREATE TABLE concepts (
    concept_id SERIAL PRIMARY KEY,
    umls_cui TEXT UNIQUE NOT NULL,
    umls_semantic_types TEXT[]
);

CREATE TABLE terms (
  term_id  SERIAL PRIMARY KEY,
  code_id  INTEGER NOT NULL REFERENCES codes ON DELETE CASCADE,
  type     term_type NOT NULL,
  term     TEXT NOT NULL,
  -- The MRCONSO atom the term comes from, NULL for vocabularies imported from
  -- CSV. `type` is the class of `umls_tty`.
  umls_tty      TEXT,
  -- SUPPRESS: 'N', 'E', 'O' once the source retires the atom, or 'Y' for a
  -- duplicate or ambiguous string, which is kept but ranks last as a label.
  umls_suppress TEXT,
  -- MRRANK of `umls_tty` in its release, higher is better
  umls_rank     INTEGER,
  concept_id    INTEGER REFERENCES concepts,
  CONSTRAINT umls_atom_whole CHECK (
    (umls_tty IS NULL) = (umls_suppress IS NULL) AND (umls_tty IS NULL) = (umls_rank IS NULL)
    AND (umls_tty IS NULL) = (concept_id IS NULL))
);
CREATE INDEX ON terms (code_id);
CREATE INDEX ON terms (upper(term) text_pattern_ops);
-- For the foreign key of terms to concepts when concepts are deleted
CREATE INDEX terms_concept_id_idx ON terms (concept_id);

CREATE VIEW vocs_codes_terms AS
SELECT *
FROM vocabularies v
JOIN CODES USING (vocabulary_id)
JOIN TERMS USING (code_id);

-- -- only one preferred term per code
-- CREATE UNIQUE INDEX ON terms(code_id) WHERE type = 'preferred';

CREATE TYPE relation_type AS ENUM (
  'PC' -- parent-child
);

CREATE TABLE relations (
    vocabulary_id INTEGER NOT NULL REFERENCES vocabularies ON DELETE CASCADE,
    code1_id      INTEGER NOT NULL REFERENCES codes ON DELETE CASCADE,
    code2_id      INTEGER NOT NULL REFERENCES codes ON DELETE CASCADE,
    type          relation_type NOT NULL,
    PRIMARY KEY (code1_id, code2_id, type),
    FOREIGN KEY (code1_id, vocabulary_id) REFERENCES codes(code_id, vocabulary_id),
    FOREIGN KEY (code2_id, vocabulary_id) REFERENCES codes(code_id, vocabulary_id)
);

CREATE INDEX ON relations (code2_id);
CREATE INDEX ON relations (vocabulary_id);

CREATE VIEW hierarchies AS (
  SELECT code1_id AS parent_id, code2_id AS child_id
  FROM relations
  WHERE type = 'PC'
);

CREATE TYPE semantic_relation AS ENUM (
  'exact',
  'broader',
  'narrower',
  'related',
  'disjoint'
);

CREATE TABLE code_concepts (
    code_id     INTEGER NOT NULL REFERENCES codes ON DELETE CASCADE,
    concept_id  INTEGER NOT NULL REFERENCES concepts ON DELETE CASCADE,
    -- relation of the code to the concept
    relation    semantic_relation,
    import_step TEXT,
    -- of a non-UMLS code, the target code whose primary concept this is
    target_code_id INTEGER REFERENCES codes ON DELETE SET NULL,
    PRIMARY KEY (code_id, concept_id)
);

CREATE VIEW codes_concepts AS
SELECT *
FROM codes
JOIN code_concepts USING (code_id)
JOIN concepts USING (concept_id);

CREATE INDEX ON code_concepts (concept_id);
CREATE INDEX ON code_concepts (code_id);
CREATE INDEX ON code_concepts (target_code_id);

-- CREATE FUNCTION concept_preferred_term(vocab_names text[])
-- RETURNS TABLE(concept_id INTEGER, preferred_term TEXT, vocabulary_name TEXT) AS $$
-- WITH vocab_priority AS (
--     SELECT * FROM unnest(vocab_names) WITH ORDINALITY AS t(name, priority)
-- )
-- SELECT DISTINCT ON (c.concept_id) c.concept_id, t.term, vf.name
-- FROM concepts c
-- JOIN code_concepts cc USING (concept_id)
-- JOIN codes co USING (code_id)
-- JOIN vocabularies v USING (vocabulary_id)
-- JOIN vocabulary_series vf USING (vocabulary_series_id)
-- JOIN vocabularies_latest lv USING (vocabulary_series_id, version)
-- JOIN terms t USING (code_id)
-- JOIN vocab_priority vp USING (name)
-- WHERE t.type = 'preferred'
-- ORDER BY c.concept_id, vp.priority, t.term_id;
-- $$ LANGUAGE SQL;

-- The best-ranked term by MRRANK, suppressible terms after the others and
-- obsolete ones last, or for CSV vocabularies a preferred term where there is
-- one. Retired codes carry only obsolete terms, and a code with no label at all
-- is worse than one labelled by its obsolete or suppressible term.
CREATE VIEW codes_preferred_term AS
SELECT c.code_id, t.term, t.type AS term_type
FROM codes c
LEFT JOIN LATERAL (
    SELECT term, type FROM terms
    WHERE code_id = c.code_id
    ORDER BY
        CASE umls_suppress WHEN 'O' THEN 2 WHEN 'Y' THEN 1 ELSE 0 END,
        umls_rank DESC NULLS LAST,
        CASE
            WHEN type = 'preferred' THEN 1
            WHEN type != 'obsolete' THEN 2
            ELSE 3
        END,
        term_id
    LIMIT 1
) t ON true;

-- The name to show for a concept: the preferred term of its code in the
-- best-ranked vocabulary that covers it. Rank 999 catches every unlisted
-- vocabulary, so a concept none of the ranked ones cover still gets a name,
-- and a newly imported vocabulary needs no change here to be usable.
CREATE VIEW concept_naming_vocabularies AS
SELECT vs.vocabulary_id, vs.position, COALESCE(p.rank, 999) AS rank
FROM vocabularies_series vs
LEFT JOIN (
  VALUES
    ('SNOMEDCT_US', 1),
    ('MSH', 2),
    ('MDR', 3),
    ('ICD10CM', 4),
    ('ICD9CM', 5)
) AS p(name, rank) ON p.name = vs.name;

-- Choosing the code before its term keeps codes_preferred_term to one lateral
-- execution per concept rather than one per code of the concept.
CREATE VIEW concepts_preferred_term AS
SELECT cn.concept_id, cn.umls_cui, pt.term
FROM concepts cn
LEFT JOIN LATERAL (
    SELECT c.code_id
    FROM code_concepts cc
    JOIN codes c USING (code_id)
    JOIN concept_naming_vocabularies nv USING (vocabulary_id)
    WHERE cc.concept_id = cn.concept_id
    ORDER BY nv.rank, nv.position, c.code_id
    LIMIT 1
) best ON true
LEFT JOIN codes_preferred_term pt USING (code_id);

-- The status of a code by the SUPPRESS of its atoms: obsolete if all are, else
-- suppressible if all are obsolete or suppressible. A code without atoms is
-- active.
CREATE VIEW codes_status AS
SELECT c.code_id, s.status
FROM codes c
CROSS JOIN LATERAL (
    SELECT CASE
               WHEN bool_and(umls_suppress IS NULL) THEN 'active'
               WHEN bool_and(umls_suppress = 'O') THEN 'obsolete'
               WHEN bool_and(umls_suppress IN ('O', 'E', 'Y')) THEN 'suppressible'
               ELSE 'active'
           END AS status
    FROM terms
    WHERE code_id = c.code_id
) s;

-- The term of a code in a concept: its best term in the concept, or for a code
-- in the concept through a target code its own preferred term. `umls_suppress`
-- is that of the best term in the concept, of the target for such a code.
CREATE VIEW code_concepts_best_term AS
SELECT cc.code_id, cc.concept_id,
       CASE WHEN cc.target_code_id IS NULL THEN b.term ELSE p.term END AS term,
       CASE WHEN cc.target_code_id IS NULL THEN b.type ELSE p.term_type END AS term_type,
       b.umls_suppress
FROM code_concepts cc
LEFT JOIN LATERAL (
    SELECT t.term, t.type, t.umls_suppress FROM terms t
    WHERE t.code_id = COALESCE(cc.target_code_id, cc.code_id)
      AND t.concept_id = cc.concept_id
    ORDER BY
        CASE t.umls_suppress WHEN 'O' THEN 2 WHEN 'Y' THEN 1 ELSE 0 END,
        t.umls_rank DESC NULLS LAST,
        t.term_id
    LIMIT 1
) b ON true
LEFT JOIN codes_preferred_term p USING (code_id);
