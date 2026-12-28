-- Removes the UMLS placeholder code NOCODE, as an import that skips it would
-- not have created it. Cascades to its terms, code_concepts and relations.

-- As migration 00006, so that deleting concepts does not scan terms for each
CREATE INDEX IF NOT EXISTS terms_concept_id_idx ON terms (concept_id);

BEGIN;

DO $$
BEGIN
  IF EXISTS (SELECT FROM code_concepts cc JOIN codes c ON c.code_id = cc.target_code_id
             WHERE c.code = 'NOCODE') THEN
    RAISE EXCEPTION 'NOCODE is the target of a code concept link';
  END IF;
  IF EXISTS (SELECT FROM code_meaning_changes JOIN codes USING (code_id)
             WHERE code = 'NOCODE') THEN
    RAISE EXCEPTION 'NOCODE has meaning changes';
  END IF;
  IF EXISTS (SELECT FROM codes c JOIN vocabularies v USING (vocabulary_id)
             WHERE c.code = 'NOCODE' AND v.origin->>'origin' <> 'umls') THEN
    RAISE EXCEPTION 'NOCODE in a non-UMLS vocabulary';
  END IF;
END $$;

DELETE FROM codes c
USING vocabularies v
WHERE v.vocabulary_id = c.vocabulary_id
  AND v.origin->>'origin' = 'umls'
  AND c.code = 'NOCODE';

DELETE FROM concepts k
WHERE NOT EXISTS (SELECT 1 FROM code_concepts cc WHERE cc.concept_id = k.concept_id)
  AND NOT EXISTS (SELECT 1 FROM terms t WHERE t.concept_id = k.concept_id);

COMMIT;
