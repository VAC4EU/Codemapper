
CREATE DOMAIN shortkey AS VARCHAR(11);

-- Shortkeys of only lowercase letters
CREATE FUNCTION shortkey_generate() RETURNS shortkey
    LANGUAGE plpgsql
    AS $$
DECLARE
  chars TEXT := 'abcdefghijklmnopqrstuvwxyz';
BEGIN
  RETURN array_to_string(
    ARRAY(
      SELECT substr(chars, ceil(random() * char_length(chars))::int, 1)
      FROM generate_series(1, 11)
    ),
    ''
  );
END;
$$;

-- Sets a unique `shortkey` on insert, or checks a given one
CREATE FUNCTION shortkey_trigger() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
DECLARE
  key SHORTKEY;
  qry TEXT;
  found TEXT;
  user_key BOOLEAN;
BEGIN
  qry := 'SELECT shortkey FROM ' || quote_ident(TG_TABLE_NAME) || ' WHERE shortkey=';
  LOOP
    IF NEW.shortkey IS NOT NULL THEN
      key := NEW.shortkey;
      user_key := TRUE;
      IF length(key) <> 11 THEN
        RAISE 'User defined key value % has invalid length. Expected 11, got %.', key, length(key);
      END IF;
    ELSE
      key := shortkey_generate();
      user_key := FALSE;
    END IF;
    EXECUTE qry || quote_literal(key) INTO found;
    IF found IS NULL THEN
      EXIT;
    END IF;
    IF user_key THEN
      RAISE 'Shortkey % already exists in table %', key, TG_TABLE_NAME;
    END IF;
  END LOOP;
  NEW.shortkey = key;
  RETURN NEW;
END
$$;

CREATE FUNCTION str_to_timestamp(_date TEXT, fallback TIMESTAMP) RETURNS TIMESTAMP
    LANGUAGE plpgsql
    AS $$
BEGIN
  RETURN _date::TIMESTAMP;
  EXCEPTION WHEN OTHERS THEN RETURN fallback;
END;
$$;

CREATE TABLE users (
    id        BIGSERIAL PRIMARY KEY,
    username  VARCHAR(100) NOT NULL UNIQUE,
    password  VARCHAR(255) NOT NULL,
    email     VARCHAR,
    is_admin  BOOLEAN NOT NULL DEFAULT FALSE
);

CREATE TABLE projects (
    id     BIGSERIAL PRIMARY KEY,
    name   VARCHAR(100) NOT NULL UNIQUE,
    status TEXT
);

CREATE TABLE users_projects (
    user_id    BIGINT NOT NULL,
    project_id BIGINT NOT NULL,
    -- O(wner), E(ditor), R(eviewer)
    role       CHAR(1) NOT NULL,
    id         SERIAL,
    UNIQUE (user_id, project_id)
);

CREATE TABLE case_definitions (
    id          BIGSERIAL PRIMARY KEY,
    project_id  BIGINT NOT NULL,
    name        VARCHAR(255) NOT NULL,
    -- mapping of the old CodeMapper, before revisions
    state       TEXT,
    old_name    CHAR(255),
    shortkey    shortkey NOT NULL UNIQUE,
    status      VARCHAR(16),
    meta        JSONB NOT NULL DEFAULT '{"type": null, "system": null, "projects": [], "definition": null}',
    description TEXT NOT NULL DEFAULT ''
);

CREATE TRIGGER trigger_case_definition_gen_shortkey
    BEFORE INSERT ON case_definitions
    FOR EACH ROW EXECUTE FUNCTION shortkey_trigger();

CREATE TABLE case_definition_revisions (
    id                 SERIAL PRIMARY KEY,
    case_definition_id INTEGER NOT NULL REFERENCES case_definitions,
    version            INTEGER NOT NULL,
    user_id            INTEGER NOT NULL REFERENCES users,
    timestamp          TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    summary            TEXT NOT NULL,
    mapping            JSONB NOT NULL,
    CONSTRAINT case_definition_version UNIQUE (case_definition_id, version)
);

CREATE INDEX case_definition_revisions_timestamp ON case_definition_revisions (timestamp);

CREATE INDEX case_definition_revisions_format_version ON case_definition_revisions ((mapping ->> 'formatVersion'));

CREATE FUNCTION set_revision_version() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
BEGIN
  NEW.version = coalesce((
    SELECT max(version)
    FROM case_definition_revisions
    WHERE case_definition_id = NEW.case_definition_id
  ), 0) + 1;
  RETURN NEW;
END;
$$;

CREATE TRIGGER set_revision_version_trigger
    BEFORE INSERT ON case_definition_revisions
    FOR EACH ROW EXECUTE FUNCTION set_revision_version();

CREATE VIEW case_definition_latest_revision AS
SELECT rev.*
FROM case_definition_revisions rev
JOIN (
    SELECT case_definition_id, max(version) AS version
    FROM case_definition_revisions
    GROUP BY case_definition_id
) latest USING (case_definition_id, version);

CREATE VIEW projects_case_definitions AS
SELECT p.id AS project_id,
    p.name AS project_name,
    cd.id AS case_definition_id,
    cd.name AS case_definition_name,
    cd.shortkey AS case_definition_shortkey
FROM projects p
JOIN case_definitions cd ON p.id = cd.project_id
ORDER BY p.name, cd.name;

CREATE VIEW projects_mappings_shortkey AS
SELECT p.id AS project_id,
    p.name AS project_name,
    cd.id AS mapping_id,
    cd.name AS mapping_name,
    cd.shortkey AS mapping_shortkey,
    cd.old_name AS mapping_old_name,
    cd.status AS mapping_status,
    cd.meta AS mapping_meta,
    cd.description AS mapping_description
FROM projects p
JOIN case_definitions cd ON p.id = cd.project_id
ORDER BY p.name, cd.name;

CREATE TABLE review_topic (
    id                 SERIAL PRIMARY KEY,
    case_definition_id INTEGER NOT NULL REFERENCES case_definitions,
    -- the topic is about a concept (cui), a code (sab, code), or neither
    cui                CHAR(8),
    heading            TEXT,
    created_by         INTEGER REFERENCES users,
    created_at         TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP,
    resolved           BOOLEAN NOT NULL DEFAULT FALSE,
    resolved_by        INTEGER REFERENCES users,
    resolved_at        TIMESTAMP,
    sab                VARCHAR(40),
    code               TEXT
);

CREATE INDEX review_topic_case_definition_id ON review_topic (case_definition_id);

CREATE TABLE review_message (
    id        SERIAL PRIMARY KEY,
    topic_id  INTEGER NOT NULL REFERENCES review_topic,
    timestamp TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP,
    author_id INTEGER REFERENCES users,
    content   TEXT NOT NULL
);

CREATE INDEX review_message_topic_id ON review_message (topic_id);

CREATE TABLE review_message_is_read (
    message_id INTEGER NOT NULL REFERENCES review_message,
    user_id    INTEGER NOT NULL REFERENCES users,
    CONSTRAINT primary_keys PRIMARY KEY (message_id, user_id)
);

CREATE FUNCTION review_all_messages_shortkey(mapping_shortkey shortkey, username TEXT)
    RETURNS TABLE(
        cui CHAR, sab VARCHAR, code TEXT, topic_id INTEGER, topic_heading TEXT,
        created_by TEXT, created_at TIMESTAMP, resolved BOOLEAN, resolved_user TEXT,
        resolved_timestamp TIMESTAMP, message_id INTEGER, message_author TEXT,
        message_timestamp TIMESTAMP, message_content TEXT, is_read BOOLEAN
    )
    LANGUAGE sql
    AS $$
SELECT
  t.cui, t.sab, t.code, t.id, t.heading,
  cu.username, t.created_at,
  t.resolved, rsu.username, t.resolved_at,
  m.id, mu.username, m.timestamp, m.content,
  r.message_id IS NOT NULL
FROM case_definitions cd
INNER JOIN review_topic t ON t.case_definition_id = cd.id
LEFT JOIN users cu ON cu.id = t.created_by
LEFT JOIN review_message m ON m.topic_id = t.id
LEFT JOIN users mu ON mu.id = m.author_id
LEFT JOIN users rsu ON rsu.id = t.resolved_by
LEFT JOIN users ru ON ru.username = review_all_messages_shortkey.username
LEFT JOIN review_message_is_read r ON (r.message_id = m.id AND r.user_id = ru.id)
WHERE cd.shortkey = review_all_messages_shortkey.mapping_shortkey
ORDER BY t.cui, t.sab, t.code, t.id, m.timestamp
$$;

-- `username` is not required to be a user; `t` falls back to the epoch
CREATE FUNCTION review_new_topic_shortkey(
    mapping_shortkey shortkey, cui CHAR, sab VARCHAR, code TEXT, heading TEXT,
    username TEXT, t TEXT
) RETURNS TABLE(topic_id INTEGER)
    LANGUAGE sql
    AS $$
WITH
  nobody AS (SELECT NULL::BIGINT id),
  user0 AS (SELECT id FROM users u WHERE u.username = review_new_topic_shortkey.username),
  user1 AS (SELECT coalesce(user0.id, nobody.id) AS id FROM nobody LEFT JOIN user0 ON TRUE)
INSERT INTO review_topic (case_definition_id, cui, sab, code, heading, created_by, created_at)
SELECT cd.id, review_new_topic_shortkey.cui, review_new_topic_shortkey.sab,
  review_new_topic_shortkey.code, review_new_topic_shortkey.heading, u.id, str_to_timestamp
FROM case_definitions cd, user1 u,
  str_to_timestamp(review_new_topic_shortkey.t, '1970-01-01'::TIMESTAMP)
WHERE cd.shortkey = review_new_topic_shortkey.mapping_shortkey
RETURNING id
$$;

CREATE FUNCTION review_topic_created_by(topic_id INTEGER) RETURNS TEXT
    LANGUAGE sql
    AS $$
SELECT u.username
FROM review_topic t
INNER JOIN users u ON u.id = t.created_by
WHERE t.id = review_topic_created_by.topic_id
$$;

CREATE FUNCTION review_resolve_topic(topic_id INTEGER, username TEXT, t TIMESTAMP) RETURNS BOOLEAN
    LANGUAGE plpgsql
    AS $$
BEGIN
  UPDATE review_topic
  SET resolved = TRUE, resolved_by = u.id, resolved_at = review_resolve_topic.t
  FROM users AS u
  WHERE review_topic.id = review_resolve_topic.topic_id
    AND u.username = review_resolve_topic.username;
  RETURN FOUND;
END;
$$;

-- A message by someone who is not a user is prefixed with their name; `t`
-- falls back to the epoch
CREATE FUNCTION review_new_message(topic_id INTEGER, content TEXT, username TEXT, t TEXT)
    RETURNS TABLE(message_id INTEGER)
    LANGUAGE sql
    AS $$
WITH
  nobody AS (
    SELECT NULL::BIGINT id
  ),
  user1 AS (
    SELECT id FROM users u
    WHERE u.username = review_new_message.username
  ),
  author AS (
    SELECT coalesce(user1.id, nobody.id) AS id
    FROM nobody LEFT JOIN user1 ON TRUE
  ),
  content AS (
    SELECT CASE
      WHEN EXISTS (SELECT FROM user1) THEN ''
      ELSE coalesce(review_new_message.username || ': ', '')
    END || coalesce(review_new_message.content, '(no content)')
    AS content
  ),
  message AS (
    INSERT INTO review_message (topic_id, author_id, content, timestamp)
    SELECT review_new_message.topic_id, a.id, c.content, str_to_timestamp
    FROM author a, content c, str_to_timestamp(t, '1970-01-01'::TIMESTAMP)
    RETURNING id
  ),
  x AS (
    INSERT INTO review_message_is_read (message_id, user_id)
    SELECT m.id, u.id
    FROM message m, users u
    WHERE u.username = review_new_message.username
  )
SELECT * FROM message
$$;

CREATE FUNCTION review_mark_topic_read(topic_id INTEGER, username TEXT) RETURNS VOID
    LANGUAGE plpgsql
    AS $$
BEGIN
  INSERT INTO review_message_is_read (message_id, user_id)
  SELECT m.id, u.id
  FROM review_message m, users u
  WHERE m.topic_id = review_mark_topic_read.topic_id
    AND u.username = review_mark_topic_read.username
  ON CONFLICT ON CONSTRAINT primary_keys DO NOTHING;
END;
$$;

CREATE FUNCTION review_reset_mark_read(topic_id INTEGER) RETURNS VOID
    LANGUAGE sql
    AS $$
DELETE FROM review_message_is_read
WHERE message_id IN (
  SELECT id
  FROM review_message
  WHERE topic_id = review_reset_mark_read.topic_id
)
$$;
