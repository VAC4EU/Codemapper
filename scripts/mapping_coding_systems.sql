SELECT p.name AS folder,
    concat_ws('_', NULLIF(c.meta->>'type', ''), c.name, NULLIF(c.meta->>'system', '')) AS mapping,
    m.mapping_format,
    m.coding_system,
    m.coding_system_version,
    m.custom
FROM case_definitions c
LEFT JOIN projects p ON p.id = c.project_id
JOIN LATERAL (
    SELECT 'v' || COALESCE(r.mapping->>'formatVersion', r.mapping->'meta'->>'formatVersion') AS mapping_format,
        v.key AS coding_system,
        -- v2 has several versions, latest first
        COALESCE(
            v.value->>'version',
            (SELECT string_agg(x->>'version', ';' ORDER BY i)
             FROM jsonb_array_elements(v.value->'versions') WITH ORDINALITY AS xs(x, i))
        ) AS coding_system_version,
        COALESCE((v.value->>'custom')::bool, false) AS custom
    FROM (
        SELECT mapping FROM case_definition_revisions r
        WHERE r.case_definition_id = c.id
        ORDER BY version DESC LIMIT 1
    ) r
    CROSS JOIN jsonb_each(r.mapping->'vocabularies') v
    UNION ALL
    -- legacy mappings have no versions and no custom coding systems
    SELECT 'v0', jsonb_array_elements_text(c.state::jsonb->'codingSystems'), NULL, false
    WHERE c.state <> ''
        AND NOT EXISTS (SELECT FROM case_definition_revisions r WHERE r.case_definition_id = c.id)
) m ON true
ORDER BY folder, mapping, coding_system;
