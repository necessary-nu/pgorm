-- pgorm: personal-data a0011bcc653e136646202324ddd984743fdebcc4d54c68588e10df09bcf4aff9
-- the layer's schema
CREATE SCHEMA IF NOT EXISTS "pgorm_personal";
-- the catalog
CREATE TABLE IF NOT EXISTS "pgorm_personal"."regimes" ("name" text PRIMARY KEY);
CREATE TABLE IF NOT EXISTS "pgorm_personal"."classification" ("scheme" text NOT NULL, "level" text NOT NULL, "label" text NOT NULL, "rank" integer NOT NULL, PRIMARY KEY ("scheme", "level"));
CREATE TABLE IF NOT EXISTS "pgorm_personal"."subjects" ("name" text PRIMARY KEY, "label" text NOT NULL, "home_schema" text, "home_table" text, "key_type" text NOT NULL);
CREATE TABLE IF NOT EXISTS "pgorm_personal"."recipients" ("name" text PRIMARY KEY, "label" text NOT NULL, "kind" text NOT NULL, "countries" text[] NOT NULL, "facts" jsonb NOT NULL);
CREATE TABLE IF NOT EXISTS "pgorm_personal"."activities" ("name" text PRIMARY KEY, "label" text NOT NULL, "purposes" text[] NOT NULL, "recipients" text[] NOT NULL, "gate" text NOT NULL, "automated_decisions" text[] NOT NULL, "when_restricted" text NOT NULL, "processor" boolean NOT NULL, "facts" jsonb NOT NULL);
CREATE TABLE IF NOT EXISTS "pgorm_personal"."holds" ("name" text PRIMARY KEY, "label" text NOT NULL, "facts" jsonb NOT NULL);
CREATE TABLE IF NOT EXISTS "pgorm_personal"."categories" ("name" text PRIMARY KEY, "label" text NOT NULL, "personal" boolean NOT NULL, "activities" text[] NOT NULL, "level" text, "retain_for" interval, "retain_from" text, "erasure" text NOT NULL, "replacement" text, "hold" text, "source" text NOT NULL, "facts" jsonb NOT NULL);
CREATE TABLE IF NOT EXISTS "pgorm_personal"."scopes" ("name" text NOT NULL, "parameter" text NOT NULL, "table_schema" text, "table_name" text, "column_name" text);
CREATE TABLE IF NOT EXISTS "pgorm_personal"."columns" ("table_schema" text NOT NULL, "table_name" text NOT NULL, "column_name" text NOT NULL, "subject" text, "category" text, "link" text, "label" text, "clock" boolean NOT NULL, PRIMARY KEY ("table_schema", "table_name", "column_name"));
CREATE TABLE IF NOT EXISTS "pgorm_personal"."layer" ("digest" text, "security" text NOT NULL);
DELETE FROM "pgorm_personal"."regimes";
DELETE FROM "pgorm_personal"."classification";
INSERT INTO "pgorm_personal"."classification" ("scheme", "level", "label", "rank") VALUES
  ('sensitivity', 'internal', 'internal', 0),
  ('sensitivity', 'confidential', 'confidential', 1),
  ('sensitivity', 'restricted', 'restricted', 2);
DELETE FROM "pgorm_personal"."subjects";
INSERT INTO "pgorm_personal"."subjects" ("name", "label", "home_schema", "home_table", "key_type") VALUES
  ('customer', 'Customers', 'public', 'customer', 'bigint');
DELETE FROM "pgorm_personal"."recipients";
INSERT INTO "pgorm_personal"."recipients" ("name", "label", "kind", "countries", "facts") VALUES
  ('hosting', 'hosting', 'processor', ARRAY['NO']::text[], '{}'::jsonb),
  ('mailer', 'Newsletter service', 'processor', ARRAY['IE']::text[], '{}'::jsonb);
DELETE FROM "pgorm_personal"."activities";
INSERT INTO "pgorm_personal"."activities" ("name", "label", "purposes", "recipients", "gate", "automated_decisions", "when_restricted", "processor", "facts") VALUES
  ('newsletter', 'newsletter', ARRAY['sending the monthly newsletter']::text[], ARRAY['hosting', 'mailer']::text[], 'opt_in', '{}'::text[], 'stop', false, '{}'::jsonb),
  ('orders', 'orders', ARRAY['taking, baking and delivering orders']::text[], ARRAY['hosting']::text[], 'none', '{}'::text[], 'stop', false, '{}'::jsonb);
DELETE FROM "pgorm_personal"."holds";
INSERT INTO "pgorm_personal"."holds" ("name", "label", "facts") VALUES
  ('bookkeeping', 'Bookkeeping law', '{}'::jsonb),
  ('consent_records', 'Consent records', '{}'::jsonb);
DELETE FROM "pgorm_personal"."categories";
INSERT INTO "pgorm_personal"."categories" ("name", "label", "personal", "activities", "level", "retain_for", "retain_from", "erasure", "replacement", "hold", "source", "facts") VALUES
  ('contact', 'Contact details', true, ARRAY['orders']::text[], 'confidential', NULL, NULL, 'null', NULL, NULL, 'subject', '{}'::jsonb),
  ('email', 'Email address', true, ARRAY['orders', 'newsletter']::text[], 'confidential', NULL, NULL, 'pseudonymise', NULL, NULL, 'subject', '{}'::jsonb),
  ('gift', 'Gift', true, ARRAY['orders']::text[], 'confidential', NULL, NULL, 'null', NULL, NULL, 'subject', '{}'::jsonb),
  ('invoice', 'Invoice', true, ARRAY['orders']::text[], 'confidential', '5 years'::interval, 'issued_at', 'null', NULL, 'bookkeeping', 'subject', '{}'::jsonb),
  ('payment_token', 'Payment token', false, '{}'::text[], 'restricted', NULL, NULL, 'null', NULL, NULL, 'subject', '{}'::jsonb);
DELETE FROM "pgorm_personal"."scopes";
DELETE FROM "pgorm_personal"."columns";
INSERT INTO "pgorm_personal"."columns" ("table_schema", "table_name", "column_name", "subject", "category", "link", "label", "clock") VALUES
  ('public', 'customer', 'id', 'customer', NULL, NULL, NULL, false),
  ('public', 'customer', 'name', NULL, 'contact', 'id', 'Contact details: name', false),
  ('public', 'customer', 'email_address', NULL, 'email', 'id', 'Email address: email', false),
  ('public', 'gift', 'id', NULL, NULL, NULL, NULL, false),
  ('public', 'gift', 'giver_id', 'customer', 'contact', 'giver_id', 'Contact details: giver_id', false),
  ('public', 'gift', 'receiver_id', 'customer', 'contact', 'receiver_id', 'Contact details: receiver_id', false),
  ('public', 'gift', 'card', NULL, 'gift', 'all(giver_id, receiver_id)', 'Gift: card', false),
  ('public', 'gift', 'delivery_note', NULL, 'gift', 'any(giver_id, receiver_id)', 'Gift: delivery_note', false),
  ('public', 'invoice', 'id', NULL, NULL, NULL, NULL, false),
  ('public', 'invoice', 'customer_id', 'customer', NULL, NULL, NULL, false),
  ('public', 'invoice', 'issued_at', NULL, NULL, NULL, NULL, true),
  ('public', 'invoice', 'total_cents', NULL, 'invoice', 'customer_id', 'Invoice: total_cents', false),
  ('public', 'payment_token', 'id', NULL, NULL, NULL, NULL, false),
  ('public', 'payment_token', 'customer_id', 'customer', NULL, NULL, NULL, false),
  ('public', 'payment_token', 'token', NULL, 'payment_token', NULL, 'Payment token: token', false);
DELETE FROM "pgorm_personal"."layer";
INSERT INTO "pgorm_personal"."layer" ("security") VALUES
  ('definer');
-- the records' tables
CREATE TABLE IF NOT EXISTS "pgorm_personal"."choices_customer" ("seq" bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY, "id" bigint NOT NULL, "at" timestamp with time zone NOT NULL DEFAULT pg_catalog.now(), "activity" text, "kind" text NOT NULL CHECK ("kind" IN ('opt_in', 'opt_out', 'restrict', 'unrestrict', 'erased')), "statement" text, "by" text, CHECK (("activity" IS NULL) = ("kind" IN ('restrict', 'unrestrict', 'erased'))));
DROP INDEX IF EXISTS "pgorm_personal"."choices_customer_latest";
CREATE INDEX "choices_customer_latest" ON "pgorm_personal"."choices_customer" ("id", "activity", "seq");
CREATE TABLE IF NOT EXISTS "pgorm_personal"."disclosed_customer" ("seq" bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY, "id" bigint NOT NULL, "at" timestamp with time zone NOT NULL DEFAULT pg_catalog.now(), "recipient" text NOT NULL, "activity" text NOT NULL, "categories" text[] NOT NULL, "source" text, "authority" text);
DROP INDEX IF EXISTS "pgorm_personal"."disclosed_customer_at";
CREATE INDEX "disclosed_customer_at" ON "pgorm_personal"."disclosed_customer" ("id", "at");
-- the columns' comments
COMMENT ON COLUMN "public"."customer"."name" IS 'personal data: contact of customer; classified confidential; erased by null; kept until erasure';
COMMENT ON COLUMN "public"."customer"."email_address" IS 'personal data: email of customer; classified confidential; erased by pseudonymise; kept until erasure';
COMMENT ON COLUMN "public"."gift"."giver_id" IS 'personal data: contact of customer; classified confidential; erased by null; kept until erasure';
COMMENT ON COLUMN "public"."gift"."receiver_id" IS 'personal data: contact of customer; classified confidential; erased by null; kept until erasure';
COMMENT ON COLUMN "public"."gift"."card" IS 'personal data: gift of customer; classified confidential; erased by null; kept until erasure';
COMMENT ON COLUMN "public"."gift"."delivery_note" IS 'personal data: gift of customer; classified confidential; erased by null; kept until erasure';
COMMENT ON COLUMN "public"."invoice"."total_cents" IS 'personal data: invoice of customer; classified confidential; erased by null; kept 5 years from issued_at';
COMMENT ON COLUMN "public"."payment_token"."token" IS 'classified data: payment_token; classified restricted; erased by null; kept until deleted';
-- pgcrypto, which pseudonymises
CREATE EXTENSION IF NOT EXISTS "pgcrypto" WITH SCHEMA "public";
-- the functions
DO $pgorm1$
DECLARE
  _proc oid := pg_catalog.to_regprocedure('"pgorm_personal"."export_customer"(bigint)');
  _owner text;
  _grants jsonb;
  _grant jsonb;
BEGIN
  IF _proc IS NOT NULL AND (
    SELECT p.proargnames IS DISTINCT FROM ARRAY['id']::text[]
      FROM pg_catalog.pg_proc AS p WHERE p.oid = _proc
  ) THEN
    SELECT r.rolname::text, COALESCE((SELECT pg_catalog.jsonb_agg(
      pg_catalog.jsonb_build_object('role', g.role, 'grantable', g.grantable) ORDER BY g.role)
      FROM (SELECT r2.rolname::text AS role, pg_catalog.bool_or(a.is_grantable) AS grantable
        FROM pg_catalog.aclexplode(p.proacl) AS a
        JOIN pg_catalog.pg_roles AS r2 ON r2.oid = a.grantee
        WHERE a.privilege_type = 'EXECUTE' AND a.grantee <> 0 AND a.grantee <> p.proowner
        GROUP BY r2.rolname) AS g), '[]'::jsonb)
      INTO _owner, _grants
      FROM pg_catalog.pg_proc AS p
      JOIN pg_catalog.pg_roles AS r ON r.oid = p.proowner
      WHERE p.oid = _proc;
    DROP FUNCTION "pgorm_personal"."export_customer"(bigint);
  END IF;
  CREATE OR REPLACE FUNCTION "pgorm_personal"."export_customer"("id" bigint)
RETURNS jsonb
LANGUAGE plpgsql
STABLE
SECURITY DEFINER
SET search_path = pg_catalog, pg_temp
AS $pgorm$
#variable_conflict use_variable
DECLARE
  _tables jsonb := '[]';
  _rows jsonb;
  _categories text[];
BEGIN
  IF "id" IS NULL THEN
    RAISE EXCEPTION USING ERRCODE = '22004', MESSAGE = 'pgorm: export_customer was given no subject''s identifier';
  END IF;
  IF TRUE THEN
    SELECT pg_catalog.jsonb_agg(pg_catalog.jsonb_build_object('key', pg_catalog.jsonb_build_object('id', pg_catalog.to_jsonb(r."id")), 'fields', CASE WHEN r."id" = "id" THEN pg_catalog.jsonb_build_array(pg_catalog.jsonb_build_object('column', 'name', 'label', 'Contact details: name', 'category', 'contact', 'value', pg_catalog.to_jsonb(r."name"))) ELSE '[]'::jsonb END || CASE WHEN r."id" = "id" THEN pg_catalog.jsonb_build_array(pg_catalog.jsonb_build_object('column', 'email_address', 'label', 'Email address: email', 'category', 'email', 'value', pg_catalog.to_jsonb(r."email_address"))) ELSE '[]'::jsonb END) ORDER BY r."id")
      INTO _rows
      FROM "public"."customer" AS r
      WHERE (r."id" = "id") AND (TRUE);
    IF _rows IS NOT NULL THEN
      _tables := _tables || pg_catalog.jsonb_build_array(pg_catalog.jsonb_build_object('schema', 'public', 'table', 'customer', 'rows', _rows));
    END IF;
  END IF;
  IF TRUE THEN
    SELECT pg_catalog.jsonb_agg(pg_catalog.jsonb_build_object('key', pg_catalog.jsonb_build_object('id', pg_catalog.to_jsonb(r."id")), 'fields', CASE WHEN r."giver_id" = "id" THEN pg_catalog.jsonb_build_array(pg_catalog.jsonb_build_object('column', 'giver_id', 'label', 'Contact details: giver_id', 'category', 'contact', 'value', pg_catalog.to_jsonb(r."giver_id"))) ELSE '[]'::jsonb END || CASE WHEN r."receiver_id" = "id" THEN pg_catalog.jsonb_build_array(pg_catalog.jsonb_build_object('column', 'receiver_id', 'label', 'Contact details: receiver_id', 'category', 'contact', 'value', pg_catalog.to_jsonb(r."receiver_id"))) ELSE '[]'::jsonb END || CASE WHEN (r."giver_id" = "id") OR (r."receiver_id" = "id") THEN pg_catalog.jsonb_build_array(pg_catalog.jsonb_build_object('column', 'card', 'label', 'Gift: card', 'category', 'gift', 'value', pg_catalog.to_jsonb(r."card"))) ELSE '[]'::jsonb END || CASE WHEN (r."giver_id" = "id") OR (r."receiver_id" = "id") THEN pg_catalog.jsonb_build_array(pg_catalog.jsonb_build_object('column', 'delivery_note', 'label', 'Gift: delivery_note', 'category', 'gift', 'value', pg_catalog.to_jsonb(r."delivery_note"))) ELSE '[]'::jsonb END) ORDER BY r."id")
      INTO _rows
      FROM "public"."gift" AS r
      WHERE ((r."giver_id" = "id") OR (r."receiver_id" = "id") OR ((r."giver_id" = "id") OR (r."receiver_id" = "id"))) AND (TRUE);
    IF _rows IS NOT NULL THEN
      _tables := _tables || pg_catalog.jsonb_build_array(pg_catalog.jsonb_build_object('schema', 'public', 'table', 'gift', 'rows', _rows));
    END IF;
  END IF;
  IF TRUE THEN
    SELECT pg_catalog.jsonb_agg(pg_catalog.jsonb_build_object('key', pg_catalog.jsonb_build_object('id', pg_catalog.to_jsonb(r."id")), 'fields', CASE WHEN r."customer_id" = "id" THEN pg_catalog.jsonb_build_array(pg_catalog.jsonb_build_object('column', 'total_cents', 'label', 'Invoice: total_cents', 'category', 'invoice', 'value', pg_catalog.to_jsonb(r."total_cents"))) ELSE '[]'::jsonb END) ORDER BY r."id")
      INTO _rows
      FROM "public"."invoice" AS r
      WHERE (r."customer_id" = "id") AND (TRUE);
    IF _rows IS NOT NULL THEN
      _tables := _tables || pg_catalog.jsonb_build_array(pg_catalog.jsonb_build_object('schema', 'public', 'table', 'invoice', 'rows', _rows));
    END IF;
  END IF;
  SELECT pg_catalog.array_agg(DISTINCT f.v ->> 'category' ORDER BY f.v ->> 'category')
    INTO _categories
    FROM pg_catalog.jsonb_array_elements(_tables) AS t(v),
      pg_catalog.jsonb_array_elements(t.v -> 'rows') AS r(v),
      pg_catalog.jsonb_array_elements(r.v -> 'fields') AS f(v);
  RETURN pg_catalog.jsonb_build_object(
    'subject', pg_catalog.jsonb_build_object('name', 'customer', 'label', 'Customers', 'id', pg_catalog.to_jsonb("id")),
    'digest', (SELECT l."digest" FROM "pgorm_personal"."layer" AS l),
    'categories', (SELECT COALESCE(pg_catalog.jsonb_agg(pg_catalog.to_jsonb(x) ORDER BY x."name"), '[]'::jsonb) FROM "pgorm_personal"."categories" AS x WHERE x."name" IN (SELECT c."name" FROM "pgorm_personal"."categories" AS c WHERE c."name" = ANY (_categories))),
    'activities', (SELECT COALESCE(pg_catalog.jsonb_agg(pg_catalog.to_jsonb(x) ORDER BY x."name"), '[]'::jsonb) FROM "pgorm_personal"."activities" AS x WHERE x."name" IN (SELECT pg_catalog.unnest(c."activities") FROM "pgorm_personal"."categories" AS c WHERE c."name" = ANY (_categories))),
    'recipients', (SELECT COALESCE(pg_catalog.jsonb_agg(pg_catalog.to_jsonb(x) ORDER BY x."name"), '[]'::jsonb) FROM "pgorm_personal"."recipients" AS x WHERE x."name" IN (SELECT pg_catalog.unnest(a."recipients") FROM "pgorm_personal"."activities" AS a WHERE a."name" IN (SELECT pg_catalog.unnest(c."activities") FROM "pgorm_personal"."categories" AS c WHERE c."name" = ANY (_categories)))),
    'holds', (SELECT COALESCE(pg_catalog.jsonb_agg(pg_catalog.to_jsonb(x) ORDER BY x."name"), '[]'::jsonb) FROM "pgorm_personal"."holds" AS x WHERE x."name" IN (SELECT c."hold" FROM "pgorm_personal"."categories" AS c WHERE c."name" = ANY (_categories))),
    'tables', _tables,
    'choices', (SELECT COALESCE(pg_catalog.jsonb_agg(pg_catalog.jsonb_build_object('seq', c."seq", 'at', c."at", 'activity', c."activity", 'kind', c."kind", 'statement', c."statement", 'by', c."by", 'scopes', pg_catalog.jsonb_build_object()) ORDER BY c."seq"), '[]'::jsonb) FROM "pgorm_personal"."choices_customer" AS c WHERE c."id" = "id" AND (TRUE)),
    'disclosures', (SELECT COALESCE(pg_catalog.jsonb_agg(pg_catalog.jsonb_build_object('seq', d."seq", 'at', d."at", 'recipient', d."recipient", 'activity', d."activity", 'categories', d."categories", 'source', d."source", 'authority', d."authority", 'scopes', pg_catalog.jsonb_build_object()) ORDER BY d."seq"), '[]'::jsonb) FROM "pgorm_personal"."disclosed_customer" AS d WHERE d."id" = "id" AND (TRUE))
  );
END;
$pgorm$;
  IF _owner IS NOT NULL THEN
    IF _owner IS DISTINCT FROM current_user::text THEN
      EXECUTE pg_catalog.format('ALTER FUNCTION %s OWNER TO %I', '"pgorm_personal"."export_customer"(bigint)', _owner);
    END IF;
    REVOKE ALL ON FUNCTION "pgorm_personal"."export_customer"(bigint) FROM PUBLIC;
    FOR _grant IN SELECT e.v FROM pg_catalog.jsonb_array_elements(_grants) AS e(v) LOOP
      EXECUTE pg_catalog.format('GRANT EXECUTE ON FUNCTION %s TO %I%s', '"pgorm_personal"."export_customer"(bigint)', _grant ->> 'role',
        CASE WHEN (_grant ->> 'grantable')::boolean THEN ' WITH GRANT OPTION' ELSE '' END);
    END LOOP;
  END IF;
END;
$pgorm1$;
REVOKE ALL ON FUNCTION "pgorm_personal"."export_customer"(bigint) FROM PUBLIC;
COMMENT ON FUNCTION "pgorm_personal"."export_customer"(bigint) IS 'pgorm: personal-data layer: the export of the subject customer';
DO $pgorm1$
DECLARE
  _proc oid := pg_catalog.to_regprocedure('"pgorm_personal"."erase_customer"(bigint, bytea)');
  _owner text;
  _grants jsonb;
  _grant jsonb;
BEGIN
  IF _proc IS NOT NULL AND (
    SELECT p.proargnames IS DISTINCT FROM ARRAY['id', 'key']::text[]
      FROM pg_catalog.pg_proc AS p WHERE p.oid = _proc
  ) THEN
    SELECT r.rolname::text, COALESCE((SELECT pg_catalog.jsonb_agg(
      pg_catalog.jsonb_build_object('role', g.role, 'grantable', g.grantable) ORDER BY g.role)
      FROM (SELECT r2.rolname::text AS role, pg_catalog.bool_or(a.is_grantable) AS grantable
        FROM pg_catalog.aclexplode(p.proacl) AS a
        JOIN pg_catalog.pg_roles AS r2 ON r2.oid = a.grantee
        WHERE a.privilege_type = 'EXECUTE' AND a.grantee <> 0 AND a.grantee <> p.proowner
        GROUP BY r2.rolname) AS g), '[]'::jsonb)
      INTO _owner, _grants
      FROM pg_catalog.pg_proc AS p
      JOIN pg_catalog.pg_roles AS r ON r.oid = p.proowner
      WHERE p.oid = _proc;
    DROP FUNCTION "pgorm_personal"."erase_customer"(bigint, bytea);
  END IF;
  CREATE OR REPLACE FUNCTION "pgorm_personal"."erase_customer"("id" bigint, "key" bytea DEFAULT NULL)
RETURNS jsonb
LANGUAGE plpgsql
VOLATILE
SECURITY DEFINER
SET search_path = pg_catalog, pg_temp
AS $pgorm$
#variable_conflict use_variable
DECLARE
  _tables jsonb := '[]';
  _outside jsonb := '[]';
  _deleted bigint;
  _updated bigint;
  _erased jsonb;
  _pseudonymised jsonb;
  _held jsonb;
  _shared jsonb;
  _categories text[];
  _choices bigint;
  _disclosures bigint;
BEGIN
  IF "id" IS NULL THEN
    RAISE EXCEPTION USING ERRCODE = '22004', MESSAGE = 'pgorm: erase_customer was given no subject''s identifier';
  END IF;
  IF "key" IS NULL THEN
    RAISE EXCEPTION USING ERRCODE = '22004', MESSAGE = 'pgorm: erase_customer pseudonymises email and was given no key';
  END IF;
  PERFORM FROM "public"."customer" AS h WHERE h."id" = "id" FOR UPDATE;
  IF TRUE THEN
    _deleted := 0;
    _updated := 0;
    _erased := '[]';
    _pseudonymised := '[]';
    _held := '[]';
    _shared := '[]';
    WITH changed AS (
      UPDATE "public"."customer" AS r
        SET "name" = CASE WHEN (r."id" = "id") AND (TRUE) AND (r."name" IS NOT NULL) THEN NULL ELSE r."name" END,
          "email_address" = CASE WHEN (r."id" = "id") AND (TRUE) AND (r."email_address" IS NOT NULL AND r."email_address" !~ '^pseudonym:[0-9a-f]{64}$') THEN 'pseudonym:' || pg_catalog.encode("public"."hmac"(pg_catalog.convert_to(r."email_address", 'UTF8'), "key", 'sha256'), 'hex') ELSE r."email_address" END
        WHERE (TRUE) AND (((r."id" = "id") AND (TRUE) AND (r."name" IS NOT NULL)) OR ((r."id" = "id") AND (TRUE) AND (r."email_address" IS NOT NULL AND r."email_address" !~ '^pseudonym:[0-9a-f]{64}$')))
        RETURNING old."name" IS DISTINCT FROM new."name" AS f0, old."email_address" IS DISTINCT FROM new."email_address" AS f1
    )
    SELECT pg_catalog.count(*), _erased || CASE WHEN pg_catalog.count(*) FILTER (WHERE changed.f0) > 0 THEN pg_catalog.jsonb_build_array(pg_catalog.jsonb_build_object('column', 'name', 'category', 'contact', 'erasure', 'null', 'rows', pg_catalog.count(*) FILTER (WHERE changed.f0))) ELSE '[]'::jsonb END, CASE WHEN pg_catalog.count(*) FILTER (WHERE changed.f1) > 0 THEN pg_catalog.jsonb_build_array(pg_catalog.jsonb_build_object('column', 'email_address', 'category', 'email', 'rows', pg_catalog.count(*) FILTER (WHERE changed.f1))) ELSE '[]'::jsonb END
      INTO _updated, _erased, _pseudonymised
      FROM changed;
    IF _deleted > 0 OR _updated > 0 OR _held <> '[]' OR _shared <> '[]' THEN
      _tables := _tables || pg_catalog.jsonb_build_array(pg_catalog.jsonb_build_object('schema', 'public', 'table', 'customer', 'deleted', _deleted, 'updated', _updated, 'erased', _erased, 'pseudonymised', _pseudonymised, 'held', _held, 'shared', _shared));
    END IF;
  ELSE
    _outside := _outside || pg_catalog.jsonb_build_array(pg_catalog.jsonb_build_object('schema', 'public', 'table', 'customer'));
  END IF;
  IF TRUE THEN
    _deleted := 0;
    _updated := 0;
    _erased := '[]';
    _pseudonymised := '[]';
    _held := '[]';
    _shared := '[]';
    SELECT '[]'::jsonb, CASE WHEN pg_catalog.count(*) FILTER (WHERE ((r."giver_id" = "id") OR (r."receiver_id" = "id")) AND (NOT ((r."giver_id" IS NULL OR r."giver_id" = "id") AND (r."receiver_id" IS NULL OR r."receiver_id" = "id"))) AND (r."card" IS NOT NULL)) > 0 THEN pg_catalog.jsonb_build_array(pg_catalog.jsonb_build_object('column', 'card', 'category', 'gift', 'rows', pg_catalog.count(*) FILTER (WHERE ((r."giver_id" = "id") OR (r."receiver_id" = "id")) AND (NOT ((r."giver_id" IS NULL OR r."giver_id" = "id") AND (r."receiver_id" IS NULL OR r."receiver_id" = "id"))) AND (r."card" IS NOT NULL)), 'links', pg_catalog.to_jsonb(pg_catalog.array_remove(ARRAY[CASE WHEN pg_catalog.bool_or(r."giver_id" IS NOT NULL AND NOT (r."giver_id" = "id")) FILTER (WHERE ((r."giver_id" = "id") OR (r."receiver_id" = "id")) AND (NOT ((r."giver_id" IS NULL OR r."giver_id" = "id") AND (r."receiver_id" IS NULL OR r."receiver_id" = "id"))) AND (r."card" IS NOT NULL)) THEN 'giver_id' END, CASE WHEN pg_catalog.bool_or(r."receiver_id" IS NOT NULL AND NOT (r."receiver_id" = "id")) FILTER (WHERE ((r."giver_id" = "id") OR (r."receiver_id" = "id")) AND (NOT ((r."giver_id" IS NULL OR r."giver_id" = "id") AND (r."receiver_id" IS NULL OR r."receiver_id" = "id"))) AND (r."card" IS NOT NULL)) THEN 'receiver_id' END]::text[], NULL)))) ELSE '[]'::jsonb END
      INTO _held, _shared
      FROM "public"."gift" AS r
      WHERE ((r."giver_id" = "id") OR (r."receiver_id" = "id") OR ((r."giver_id" = "id") OR (r."receiver_id" = "id"))) AND (TRUE);
    WITH changed AS (
      UPDATE "public"."gift" AS r
        SET "giver_id" = CASE WHEN (r."giver_id" = "id") AND (TRUE) AND (r."giver_id" IS NOT NULL) THEN NULL ELSE r."giver_id" END,
          "receiver_id" = CASE WHEN (r."receiver_id" = "id") AND (TRUE) AND (r."receiver_id" IS NOT NULL) THEN NULL ELSE r."receiver_id" END,
          "card" = CASE WHEN ((r."giver_id" = "id") OR (r."receiver_id" = "id")) AND ((r."giver_id" IS NULL OR r."giver_id" = "id") AND (r."receiver_id" IS NULL OR r."receiver_id" = "id")) AND (r."card" IS NOT NULL) THEN NULL ELSE r."card" END,
          "delivery_note" = CASE WHEN ((r."giver_id" = "id") OR (r."receiver_id" = "id")) AND (TRUE) AND (r."delivery_note" IS NOT NULL) THEN NULL ELSE r."delivery_note" END
        WHERE (TRUE) AND (((r."giver_id" = "id") AND (TRUE) AND (r."giver_id" IS NOT NULL)) OR ((r."receiver_id" = "id") AND (TRUE) AND (r."receiver_id" IS NOT NULL)) OR (((r."giver_id" = "id") OR (r."receiver_id" = "id")) AND ((r."giver_id" IS NULL OR r."giver_id" = "id") AND (r."receiver_id" IS NULL OR r."receiver_id" = "id")) AND (r."card" IS NOT NULL)) OR (((r."giver_id" = "id") OR (r."receiver_id" = "id")) AND (TRUE) AND (r."delivery_note" IS NOT NULL)))
        RETURNING old."giver_id" IS DISTINCT FROM new."giver_id" AS f0, old."receiver_id" IS DISTINCT FROM new."receiver_id" AS f1, old."card" IS DISTINCT FROM new."card" AS f2, old."delivery_note" IS DISTINCT FROM new."delivery_note" AS f3
    )
    SELECT pg_catalog.count(*), _erased || CASE WHEN pg_catalog.count(*) FILTER (WHERE changed.f0) > 0 THEN pg_catalog.jsonb_build_array(pg_catalog.jsonb_build_object('column', 'giver_id', 'category', 'contact', 'erasure', 'null', 'rows', pg_catalog.count(*) FILTER (WHERE changed.f0))) ELSE '[]'::jsonb END || CASE WHEN pg_catalog.count(*) FILTER (WHERE changed.f1) > 0 THEN pg_catalog.jsonb_build_array(pg_catalog.jsonb_build_object('column', 'receiver_id', 'category', 'contact', 'erasure', 'null', 'rows', pg_catalog.count(*) FILTER (WHERE changed.f1))) ELSE '[]'::jsonb END || CASE WHEN pg_catalog.count(*) FILTER (WHERE changed.f2) > 0 THEN pg_catalog.jsonb_build_array(pg_catalog.jsonb_build_object('column', 'card', 'category', 'gift', 'erasure', 'null', 'rows', pg_catalog.count(*) FILTER (WHERE changed.f2))) ELSE '[]'::jsonb END || CASE WHEN pg_catalog.count(*) FILTER (WHERE changed.f3) > 0 THEN pg_catalog.jsonb_build_array(pg_catalog.jsonb_build_object('column', 'delivery_note', 'category', 'gift', 'erasure', 'null', 'rows', pg_catalog.count(*) FILTER (WHERE changed.f3))) ELSE '[]'::jsonb END, '[]'::jsonb
      INTO _updated, _erased, _pseudonymised
      FROM changed;
    IF _deleted > 0 OR _updated > 0 OR _held <> '[]' OR _shared <> '[]' THEN
      _tables := _tables || pg_catalog.jsonb_build_array(pg_catalog.jsonb_build_object('schema', 'public', 'table', 'gift', 'deleted', _deleted, 'updated', _updated, 'erased', _erased, 'pseudonymised', _pseudonymised, 'held', _held, 'shared', _shared));
    END IF;
  ELSE
    _outside := _outside || pg_catalog.jsonb_build_array(pg_catalog.jsonb_build_object('schema', 'public', 'table', 'gift'));
  END IF;
  IF TRUE THEN
    _deleted := 0;
    _updated := 0;
    _erased := '[]';
    _pseudonymised := '[]';
    _held := '[]';
    _shared := '[]';
    SELECT CASE WHEN pg_catalog.count(*) FILTER (WHERE (r."customer_id" = "id") AND (TRUE) AND (r."issued_at" IS NULL OR r."issued_at" + '5 years'::interval > pg_catalog.now()) AND (r."total_cents" IS NOT NULL)) > 0 THEN pg_catalog.jsonb_build_array(pg_catalog.jsonb_build_object('column', 'total_cents', 'category', 'invoice', 'hold', 'bookkeeping', 'rows', pg_catalog.count(*) FILTER (WHERE (r."customer_id" = "id") AND (TRUE) AND (r."issued_at" IS NULL OR r."issued_at" + '5 years'::interval > pg_catalog.now()) AND (r."total_cents" IS NOT NULL)), 'until', CASE WHEN pg_catalog.bool_or(r."issued_at" IS NULL) FILTER (WHERE (r."customer_id" = "id") AND (TRUE) AND (r."issued_at" IS NULL OR r."issued_at" + '5 years'::interval > pg_catalog.now()) AND (r."total_cents" IS NOT NULL)) THEN NULL ELSE pg_catalog.max(r."issued_at" + '5 years'::interval) FILTER (WHERE (r."customer_id" = "id") AND (TRUE) AND (r."issued_at" IS NULL OR r."issued_at" + '5 years'::interval > pg_catalog.now()) AND (r."total_cents" IS NOT NULL)) END)) ELSE '[]'::jsonb END, '[]'::jsonb
      INTO _held, _shared
      FROM "public"."invoice" AS r
      WHERE (r."customer_id" = "id") AND (TRUE);
    WITH changed AS (
      UPDATE "public"."invoice" AS r
        SET "total_cents" = CASE WHEN (r."customer_id" = "id") AND (TRUE) AND (NOT (r."issued_at" IS NULL OR r."issued_at" + '5 years'::interval > pg_catalog.now())) AND (r."total_cents" IS NOT NULL) THEN NULL ELSE r."total_cents" END
        WHERE (TRUE) AND ((r."customer_id" = "id") AND (TRUE) AND (NOT (r."issued_at" IS NULL OR r."issued_at" + '5 years'::interval > pg_catalog.now())) AND (r."total_cents" IS NOT NULL))
        RETURNING old."total_cents" IS DISTINCT FROM new."total_cents" AS f0
    )
    SELECT pg_catalog.count(*), _erased || CASE WHEN pg_catalog.count(*) FILTER (WHERE changed.f0) > 0 THEN pg_catalog.jsonb_build_array(pg_catalog.jsonb_build_object('column', 'total_cents', 'category', 'invoice', 'erasure', 'null', 'rows', pg_catalog.count(*) FILTER (WHERE changed.f0))) ELSE '[]'::jsonb END, '[]'::jsonb
      INTO _updated, _erased, _pseudonymised
      FROM changed;
    IF _deleted > 0 OR _updated > 0 OR _held <> '[]' OR _shared <> '[]' THEN
      _tables := _tables || pg_catalog.jsonb_build_array(pg_catalog.jsonb_build_object('schema', 'public', 'table', 'invoice', 'deleted', _deleted, 'updated', _updated, 'erased', _erased, 'pseudonymised', _pseudonymised, 'held', _held, 'shared', _shared));
    END IF;
  ELSE
    _outside := _outside || pg_catalog.jsonb_build_array(pg_catalog.jsonb_build_object('schema', 'public', 'table', 'invoice'));
  END IF;
  INSERT INTO "pgorm_personal"."choices_customer" ("id", "kind") VALUES ("id", 'erased');
  SELECT pg_catalog.array_agg(DISTINCT e.v ->> 'category' ORDER BY e.v ->> 'category')
    INTO _categories
    FROM pg_catalog.jsonb_array_elements(_tables) AS t(v),
      pg_catalog.jsonb_array_elements((t.v -> 'erased') || (t.v -> 'pseudonymised') || (t.v -> 'held') || (t.v -> 'shared')) AS e(v);
  SELECT pg_catalog.count(*) INTO _choices FROM "pgorm_personal"."choices_customer" AS c WHERE c."id" = "id" AND (TRUE);
  SELECT pg_catalog.count(*) INTO _disclosures FROM "pgorm_personal"."disclosed_customer" AS d WHERE d."id" = "id" AND (TRUE);
  RETURN pg_catalog.jsonb_build_object(
    'subject', pg_catalog.jsonb_build_object('name', 'customer', 'label', 'Customers', 'id', pg_catalog.to_jsonb("id")),
    'digest', (SELECT l."digest" FROM "pgorm_personal"."layer" AS l),
    'tables', _tables,
    'outside', _outside,
    'categories', pg_catalog.to_jsonb(COALESCE(_categories, '{}'::text[])),
    'recipients', (SELECT COALESCE(pg_catalog.jsonb_agg(pg_catalog.to_jsonb(x) ORDER BY x."name"), '[]'::jsonb) FROM "pgorm_personal"."recipients" AS x WHERE x."name" IN (SELECT pg_catalog.unnest(a."recipients") FROM "pgorm_personal"."activities" AS a WHERE a."name" IN (SELECT pg_catalog.unnest(c."activities") FROM "pgorm_personal"."categories" AS c WHERE c."name" = ANY (_categories)))),
    'disclosures', (SELECT COALESCE(pg_catalog.jsonb_agg(pg_catalog.jsonb_build_object('seq', d."seq", 'at', d."at", 'recipient', d."recipient", 'activity', d."activity", 'categories', d."categories", 'source', d."source", 'authority', d."authority", 'scopes', pg_catalog.jsonb_build_object()) ORDER BY d."seq"), '[]'::jsonb) FROM "pgorm_personal"."disclosed_customer" AS d WHERE d."id" = "id" AND (TRUE)),
    'records', pg_catalog.jsonb_build_object('hold', 'consent_records', 'choices', _choices, 'disclosures', _disclosures, 'until', pg_catalog.now() + '3 years'::interval)
  );
END;
$pgorm$;
  IF _owner IS NOT NULL THEN
    IF _owner IS DISTINCT FROM current_user::text THEN
      EXECUTE pg_catalog.format('ALTER FUNCTION %s OWNER TO %I', '"pgorm_personal"."erase_customer"(bigint, bytea)', _owner);
    END IF;
    REVOKE ALL ON FUNCTION "pgorm_personal"."erase_customer"(bigint, bytea) FROM PUBLIC;
    FOR _grant IN SELECT e.v FROM pg_catalog.jsonb_array_elements(_grants) AS e(v) LOOP
      EXECUTE pg_catalog.format('GRANT EXECUTE ON FUNCTION %s TO %I%s', '"pgorm_personal"."erase_customer"(bigint, bytea)', _grant ->> 'role',
        CASE WHEN (_grant ->> 'grantable')::boolean THEN ' WITH GRANT OPTION' ELSE '' END);
    END LOOP;
  END IF;
END;
$pgorm1$;
REVOKE ALL ON FUNCTION "pgorm_personal"."erase_customer"(bigint, bytea) FROM PUBLIC;
COMMENT ON FUNCTION "pgorm_personal"."erase_customer"(bigint, bytea) IS 'pgorm: personal-data layer: the erasure of the subject customer';
DO $pgorm1$
DECLARE
  _proc oid := pg_catalog.to_regprocedure('"pgorm_personal"."opt_out_customer"(bigint, text, text, text)');
  _owner text;
  _grants jsonb;
  _grant jsonb;
BEGIN
  IF _proc IS NOT NULL AND (
    SELECT p.proargnames IS DISTINCT FROM ARRAY['id', 'activity', 'statement', 'by']::text[]
      FROM pg_catalog.pg_proc AS p WHERE p.oid = _proc
  ) THEN
    SELECT r.rolname::text, COALESCE((SELECT pg_catalog.jsonb_agg(
      pg_catalog.jsonb_build_object('role', g.role, 'grantable', g.grantable) ORDER BY g.role)
      FROM (SELECT r2.rolname::text AS role, pg_catalog.bool_or(a.is_grantable) AS grantable
        FROM pg_catalog.aclexplode(p.proacl) AS a
        JOIN pg_catalog.pg_roles AS r2 ON r2.oid = a.grantee
        WHERE a.privilege_type = 'EXECUTE' AND a.grantee <> 0 AND a.grantee <> p.proowner
        GROUP BY r2.rolname) AS g), '[]'::jsonb)
      INTO _owner, _grants
      FROM pg_catalog.pg_proc AS p
      JOIN pg_catalog.pg_roles AS r ON r.oid = p.proowner
      WHERE p.oid = _proc;
    DROP FUNCTION "pgorm_personal"."opt_out_customer"(bigint, text, text, text);
  END IF;
  CREATE OR REPLACE FUNCTION "pgorm_personal"."opt_out_customer"("id" bigint, "activity" text, "statement" text DEFAULT NULL, "by" text DEFAULT NULL)
RETURNS jsonb
LANGUAGE plpgsql
VOLATILE
SECURITY DEFINER
SET search_path = pg_catalog, pg_temp
AS $pgorm$
#variable_conflict use_variable
DECLARE
  _gate text;
  _entry jsonb;
BEGIN
  IF "id" IS NULL THEN
    RAISE EXCEPTION USING ERRCODE = '22004', MESSAGE = 'pgorm: opt_out_customer was given no subject''s identifier';
  END IF;
  IF "activity" IS NULL THEN
    RAISE EXCEPTION USING ERRCODE = '22004', MESSAGE = 'pgorm: opt_out_customer was given no activity';
  END IF;
  SELECT a."gate" INTO _gate FROM "pgorm_personal"."activities" AS a WHERE a."name" = "activity";
  IF _gate IS NULL THEN
    RAISE EXCEPTION USING ERRCODE = '22023', MESSAGE = pg_catalog.format('pgorm: opt_out_customer holds no activity %L', "activity");
  END IF;
  IF _gate = 'none' THEN
    RAISE EXCEPTION USING ERRCODE = '22023', MESSAGE = pg_catalog.format('pgorm: opt_out_customer''s activity %L has gate none', "activity");
  END IF;
  INSERT INTO "pgorm_personal"."choices_customer" AS c ("id", "activity", "kind", "statement", "by") VALUES ("id", "activity", 'opt_out', "statement", "by")
    RETURNING pg_catalog.jsonb_build_object('seq', c."seq", 'at', c."at", 'activity', c."activity", 'kind', c."kind", 'statement', c."statement", 'by', c."by", 'scopes', pg_catalog.jsonb_build_object())
    INTO _entry;
  RETURN pg_catalog.jsonb_build_object(
    'subject', pg_catalog.jsonb_build_object('name', 'customer', 'label', 'Customers', 'id', pg_catalog.to_jsonb("id")),
    'digest', (SELECT l."digest" FROM "pgorm_personal"."layer" AS l),
    'entry', _entry,
    'recipients', (SELECT COALESCE(pg_catalog.jsonb_agg(pg_catalog.to_jsonb(x) ORDER BY x."name"), '[]'::jsonb) FROM "pgorm_personal"."recipients" AS x WHERE x."name" IN (SELECT pg_catalog.unnest(a."recipients") FROM "pgorm_personal"."activities" AS a WHERE a."name" = "activity")),
    'disclosures', (SELECT COALESCE(pg_catalog.jsonb_agg(pg_catalog.jsonb_build_object('seq', d."seq", 'at', d."at", 'recipient', d."recipient", 'activity', d."activity", 'categories', d."categories", 'source', d."source", 'authority', d."authority", 'scopes', pg_catalog.jsonb_build_object()) ORDER BY d."seq"), '[]'::jsonb) FROM "pgorm_personal"."disclosed_customer" AS d WHERE d."id" = "id" AND d."activity" = "activity" AND (TRUE))
  );
END;
$pgorm$;
  IF _owner IS NOT NULL THEN
    IF _owner IS DISTINCT FROM current_user::text THEN
      EXECUTE pg_catalog.format('ALTER FUNCTION %s OWNER TO %I', '"pgorm_personal"."opt_out_customer"(bigint, text, text, text)', _owner);
    END IF;
    REVOKE ALL ON FUNCTION "pgorm_personal"."opt_out_customer"(bigint, text, text, text) FROM PUBLIC;
    FOR _grant IN SELECT e.v FROM pg_catalog.jsonb_array_elements(_grants) AS e(v) LOOP
      EXECUTE pg_catalog.format('GRANT EXECUTE ON FUNCTION %s TO %I%s', '"pgorm_personal"."opt_out_customer"(bigint, text, text, text)', _grant ->> 'role',
        CASE WHEN (_grant ->> 'grantable')::boolean THEN ' WITH GRANT OPTION' ELSE '' END);
    END LOOP;
  END IF;
END;
$pgorm1$;
REVOKE ALL ON FUNCTION "pgorm_personal"."opt_out_customer"(bigint, text, text, text) FROM PUBLIC;
COMMENT ON FUNCTION "pgorm_personal"."opt_out_customer"(bigint, text, text, text) IS 'pgorm: personal-data layer: an opt-out of the subject customer';
DO $pgorm1$
DECLARE
  _proc oid := pg_catalog.to_regprocedure('"pgorm_personal"."opt_in_customer"(bigint, text, text, text)');
  _owner text;
  _grants jsonb;
  _grant jsonb;
BEGIN
  IF _proc IS NOT NULL AND (
    SELECT p.proargnames IS DISTINCT FROM ARRAY['id', 'activity', 'statement', 'by']::text[]
      FROM pg_catalog.pg_proc AS p WHERE p.oid = _proc
  ) THEN
    SELECT r.rolname::text, COALESCE((SELECT pg_catalog.jsonb_agg(
      pg_catalog.jsonb_build_object('role', g.role, 'grantable', g.grantable) ORDER BY g.role)
      FROM (SELECT r2.rolname::text AS role, pg_catalog.bool_or(a.is_grantable) AS grantable
        FROM pg_catalog.aclexplode(p.proacl) AS a
        JOIN pg_catalog.pg_roles AS r2 ON r2.oid = a.grantee
        WHERE a.privilege_type = 'EXECUTE' AND a.grantee <> 0 AND a.grantee <> p.proowner
        GROUP BY r2.rolname) AS g), '[]'::jsonb)
      INTO _owner, _grants
      FROM pg_catalog.pg_proc AS p
      JOIN pg_catalog.pg_roles AS r ON r.oid = p.proowner
      WHERE p.oid = _proc;
    DROP FUNCTION "pgorm_personal"."opt_in_customer"(bigint, text, text, text);
  END IF;
  CREATE OR REPLACE FUNCTION "pgorm_personal"."opt_in_customer"("id" bigint, "activity" text, "statement" text DEFAULT NULL, "by" text DEFAULT NULL)
RETURNS jsonb
LANGUAGE plpgsql
VOLATILE
SECURITY DEFINER
SET search_path = pg_catalog, pg_temp
AS $pgorm$
#variable_conflict use_variable
DECLARE
  _gate text;
  _entry jsonb;
BEGIN
  IF "id" IS NULL THEN
    RAISE EXCEPTION USING ERRCODE = '22004', MESSAGE = 'pgorm: opt_in_customer was given no subject''s identifier';
  END IF;
  IF "activity" IS NULL THEN
    RAISE EXCEPTION USING ERRCODE = '22004', MESSAGE = 'pgorm: opt_in_customer was given no activity';
  END IF;
  SELECT a."gate" INTO _gate FROM "pgorm_personal"."activities" AS a WHERE a."name" = "activity";
  IF _gate IS NULL THEN
    RAISE EXCEPTION USING ERRCODE = '22023', MESSAGE = pg_catalog.format('pgorm: opt_in_customer holds no activity %L', "activity");
  END IF;
  IF _gate = 'none' THEN
    RAISE EXCEPTION USING ERRCODE = '22023', MESSAGE = pg_catalog.format('pgorm: opt_in_customer''s activity %L has gate none', "activity");
  END IF;
  INSERT INTO "pgorm_personal"."choices_customer" AS c ("id", "activity", "kind", "statement", "by") VALUES ("id", "activity", 'opt_in', "statement", "by")
    RETURNING pg_catalog.jsonb_build_object('seq', c."seq", 'at', c."at", 'activity', c."activity", 'kind', c."kind", 'statement', c."statement", 'by', c."by", 'scopes', pg_catalog.jsonb_build_object())
    INTO _entry;
  RETURN pg_catalog.jsonb_build_object(
    'subject', pg_catalog.jsonb_build_object('name', 'customer', 'label', 'Customers', 'id', pg_catalog.to_jsonb("id")),
    'digest', (SELECT l."digest" FROM "pgorm_personal"."layer" AS l),
    'entry', _entry,
    'recipients', (SELECT COALESCE(pg_catalog.jsonb_agg(pg_catalog.to_jsonb(x) ORDER BY x."name"), '[]'::jsonb) FROM "pgorm_personal"."recipients" AS x WHERE x."name" IN (SELECT pg_catalog.unnest(a."recipients") FROM "pgorm_personal"."activities" AS a WHERE a."name" = "activity")),
    'disclosures', (SELECT COALESCE(pg_catalog.jsonb_agg(pg_catalog.jsonb_build_object('seq', d."seq", 'at', d."at", 'recipient', d."recipient", 'activity', d."activity", 'categories', d."categories", 'source', d."source", 'authority', d."authority", 'scopes', pg_catalog.jsonb_build_object()) ORDER BY d."seq"), '[]'::jsonb) FROM "pgorm_personal"."disclosed_customer" AS d WHERE d."id" = "id" AND d."activity" = "activity" AND (TRUE))
  );
END;
$pgorm$;
  IF _owner IS NOT NULL THEN
    IF _owner IS DISTINCT FROM current_user::text THEN
      EXECUTE pg_catalog.format('ALTER FUNCTION %s OWNER TO %I', '"pgorm_personal"."opt_in_customer"(bigint, text, text, text)', _owner);
    END IF;
    REVOKE ALL ON FUNCTION "pgorm_personal"."opt_in_customer"(bigint, text, text, text) FROM PUBLIC;
    FOR _grant IN SELECT e.v FROM pg_catalog.jsonb_array_elements(_grants) AS e(v) LOOP
      EXECUTE pg_catalog.format('GRANT EXECUTE ON FUNCTION %s TO %I%s', '"pgorm_personal"."opt_in_customer"(bigint, text, text, text)', _grant ->> 'role',
        CASE WHEN (_grant ->> 'grantable')::boolean THEN ' WITH GRANT OPTION' ELSE '' END);
    END LOOP;
  END IF;
END;
$pgorm1$;
REVOKE ALL ON FUNCTION "pgorm_personal"."opt_in_customer"(bigint, text, text, text) FROM PUBLIC;
COMMENT ON FUNCTION "pgorm_personal"."opt_in_customer"(bigint, text, text, text) IS 'pgorm: personal-data layer: an opt-in of the subject customer';
DO $pgorm1$
DECLARE
  _proc oid := pg_catalog.to_regprocedure('"pgorm_personal"."disclose_customer"(bigint, text, text, text[], text, text)');
  _owner text;
  _grants jsonb;
  _grant jsonb;
BEGIN
  IF _proc IS NOT NULL AND (
    SELECT p.proargnames IS DISTINCT FROM ARRAY['id', 'recipient', 'activity', 'categories', 'source', 'authority']::text[]
      FROM pg_catalog.pg_proc AS p WHERE p.oid = _proc
  ) THEN
    SELECT r.rolname::text, COALESCE((SELECT pg_catalog.jsonb_agg(
      pg_catalog.jsonb_build_object('role', g.role, 'grantable', g.grantable) ORDER BY g.role)
      FROM (SELECT r2.rolname::text AS role, pg_catalog.bool_or(a.is_grantable) AS grantable
        FROM pg_catalog.aclexplode(p.proacl) AS a
        JOIN pg_catalog.pg_roles AS r2 ON r2.oid = a.grantee
        WHERE a.privilege_type = 'EXECUTE' AND a.grantee <> 0 AND a.grantee <> p.proowner
        GROUP BY r2.rolname) AS g), '[]'::jsonb)
      INTO _owner, _grants
      FROM pg_catalog.pg_proc AS p
      JOIN pg_catalog.pg_roles AS r ON r.oid = p.proowner
      WHERE p.oid = _proc;
    DROP FUNCTION "pgorm_personal"."disclose_customer"(bigint, text, text, text[], text, text);
  END IF;
  CREATE OR REPLACE FUNCTION "pgorm_personal"."disclose_customer"("id" bigint, "recipient" text, "activity" text, "categories" text[], "source" text, "authority" text)
RETURNS jsonb
LANGUAGE plpgsql
VOLATILE
SECURITY DEFINER
SET search_path = pg_catalog, pg_temp
AS $pgorm$
#variable_conflict use_variable
DECLARE
  _record jsonb;
BEGIN
  IF "id" IS NULL THEN
    RAISE EXCEPTION USING ERRCODE = '22004', MESSAGE = 'pgorm: disclose_customer was given no subject''s identifier';
  END IF;
  IF "recipient" IS NULL THEN
    RAISE EXCEPTION USING ERRCODE = '22004', MESSAGE = 'pgorm: disclose_customer was given no recipient';
  END IF;
  IF "activity" IS NULL THEN
    RAISE EXCEPTION USING ERRCODE = '22004', MESSAGE = 'pgorm: disclose_customer was given no activity';
  END IF;
  IF "categories" IS NULL OR pg_catalog.cardinality("categories") = 0 THEN
    RAISE EXCEPTION USING ERRCODE = '22004', MESSAGE = 'pgorm: disclose_customer was given no category';
  END IF;
  IF NOT EXISTS (SELECT FROM "pgorm_personal"."activities" AS a WHERE a."name" = "activity" AND "recipient" = ANY (a."recipients")) THEN
    RAISE EXCEPTION USING ERRCODE = '22023', MESSAGE = pg_catalog.format('pgorm: disclose_customer: the recipient %s is not declared for the activity %s', "recipient", "activity");
  END IF;
  IF EXISTS (SELECT FROM pg_catalog.unnest("categories") AS u(c) WHERE u.c IS NULL OR NOT EXISTS (SELECT FROM "pgorm_personal"."categories" AS cat WHERE cat."name" = u.c AND cat."personal" AND "activity" = ANY (cat."activities"))) THEN
    RAISE EXCEPTION USING ERRCODE = '22023', MESSAGE = pg_catalog.format('pgorm: disclose_customer: a category is not personal or not served by the activity %s', "activity");
  END IF;
  INSERT INTO "pgorm_personal"."disclosed_customer" AS d ("id", "recipient", "activity", "categories", "source", "authority")
    VALUES ("id", "recipient", "activity", "categories", "source", "authority")
    RETURNING pg_catalog.jsonb_build_object('seq', d."seq", 'at', d."at", 'recipient', d."recipient", 'activity', d."activity", 'categories', d."categories", 'source', d."source", 'authority', d."authority", 'scopes', pg_catalog.jsonb_build_object())
    INTO _record;
  RETURN _record;
END;
$pgorm$;
  IF _owner IS NOT NULL THEN
    IF _owner IS DISTINCT FROM current_user::text THEN
      EXECUTE pg_catalog.format('ALTER FUNCTION %s OWNER TO %I', '"pgorm_personal"."disclose_customer"(bigint, text, text, text[], text, text)', _owner);
    END IF;
    REVOKE ALL ON FUNCTION "pgorm_personal"."disclose_customer"(bigint, text, text, text[], text, text) FROM PUBLIC;
    FOR _grant IN SELECT e.v FROM pg_catalog.jsonb_array_elements(_grants) AS e(v) LOOP
      EXECUTE pg_catalog.format('GRANT EXECUTE ON FUNCTION %s TO %I%s', '"pgorm_personal"."disclose_customer"(bigint, text, text, text[], text, text)', _grant ->> 'role',
        CASE WHEN (_grant ->> 'grantable')::boolean THEN ' WITH GRANT OPTION' ELSE '' END);
    END LOOP;
  END IF;
END;
$pgorm1$;
REVOKE ALL ON FUNCTION "pgorm_personal"."disclose_customer"(bigint, text, text, text[], text, text) FROM PUBLIC;
COMMENT ON FUNCTION "pgorm_personal"."disclose_customer"(bigint, text, text, text[], text, text) IS 'pgorm: personal-data layer: a disclosure of the subject customer';
DO $pgorm1$
DECLARE
  _proc oid := pg_catalog.to_regprocedure('"pgorm_personal"."recipients_customer"(bigint)');
  _owner text;
  _grants jsonb;
  _grant jsonb;
BEGIN
  IF _proc IS NOT NULL AND (
    SELECT p.proargnames IS DISTINCT FROM ARRAY['id']::text[]
      FROM pg_catalog.pg_proc AS p WHERE p.oid = _proc
  ) THEN
    SELECT r.rolname::text, COALESCE((SELECT pg_catalog.jsonb_agg(
      pg_catalog.jsonb_build_object('role', g.role, 'grantable', g.grantable) ORDER BY g.role)
      FROM (SELECT r2.rolname::text AS role, pg_catalog.bool_or(a.is_grantable) AS grantable
        FROM pg_catalog.aclexplode(p.proacl) AS a
        JOIN pg_catalog.pg_roles AS r2 ON r2.oid = a.grantee
        WHERE a.privilege_type = 'EXECUTE' AND a.grantee <> 0 AND a.grantee <> p.proowner
        GROUP BY r2.rolname) AS g), '[]'::jsonb)
      INTO _owner, _grants
      FROM pg_catalog.pg_proc AS p
      JOIN pg_catalog.pg_roles AS r ON r.oid = p.proowner
      WHERE p.oid = _proc;
    DROP FUNCTION "pgorm_personal"."recipients_customer"(bigint);
  END IF;
  CREATE OR REPLACE FUNCTION "pgorm_personal"."recipients_customer"("id" bigint)
RETURNS jsonb
LANGUAGE plpgsql
STABLE
SECURITY DEFINER
SET search_path = pg_catalog, pg_temp
AS $pgorm$
#variable_conflict use_variable
DECLARE
  _categories text[] := '{}';
BEGIN
  IF "id" IS NULL THEN
    RAISE EXCEPTION USING ERRCODE = '22004', MESSAGE = 'pgorm: recipients_customer was given no subject''s identifier';
  END IF;
  IF TRUE THEN
    IF EXISTS (SELECT FROM "public"."customer" AS r WHERE (r."id" = "id") AND (TRUE)) THEN
      _categories := _categories || ARRAY['contact', 'email']::text[];
    END IF;
  END IF;
  IF TRUE THEN
    IF EXISTS (SELECT FROM "public"."gift" AS r WHERE (r."giver_id" = "id") AND (TRUE)) THEN
      _categories := _categories || ARRAY['contact']::text[];
    END IF;
    IF EXISTS (SELECT FROM "public"."gift" AS r WHERE (r."receiver_id" = "id") AND (TRUE)) THEN
      _categories := _categories || ARRAY['contact']::text[];
    END IF;
    IF EXISTS (SELECT FROM "public"."gift" AS r WHERE ((r."giver_id" = "id") OR (r."receiver_id" = "id")) AND (TRUE)) THEN
      _categories := _categories || ARRAY['gift']::text[];
    END IF;
  END IF;
  IF TRUE THEN
    IF EXISTS (SELECT FROM "public"."invoice" AS r WHERE (r."customer_id" = "id") AND (TRUE)) THEN
      _categories := _categories || ARRAY['invoice']::text[];
    END IF;
  END IF;
  RETURN pg_catalog.jsonb_build_object(
    'recipients', (SELECT COALESCE(pg_catalog.jsonb_agg(pg_catalog.to_jsonb(x) ORDER BY x."name"), '[]'::jsonb) FROM "pgorm_personal"."recipients" AS x WHERE x."name" IN (SELECT pg_catalog.unnest(a."recipients") FROM "pgorm_personal"."activities" AS a WHERE a."name" IN (SELECT pg_catalog.unnest(c."activities") FROM "pgorm_personal"."categories" AS c WHERE c."name" = ANY (_categories)))),
    'disclosures', (SELECT COALESCE(pg_catalog.jsonb_agg(pg_catalog.jsonb_build_object('seq', d."seq", 'at', d."at", 'recipient', d."recipient", 'activity', d."activity", 'categories', d."categories", 'source', d."source", 'authority', d."authority", 'scopes', pg_catalog.jsonb_build_object()) ORDER BY d."seq"), '[]'::jsonb) FROM "pgorm_personal"."disclosed_customer" AS d WHERE d."id" = "id" AND (TRUE))
  );
END;
$pgorm$;
  IF _owner IS NOT NULL THEN
    IF _owner IS DISTINCT FROM current_user::text THEN
      EXECUTE pg_catalog.format('ALTER FUNCTION %s OWNER TO %I', '"pgorm_personal"."recipients_customer"(bigint)', _owner);
    END IF;
    REVOKE ALL ON FUNCTION "pgorm_personal"."recipients_customer"(bigint) FROM PUBLIC;
    FOR _grant IN SELECT e.v FROM pg_catalog.jsonb_array_elements(_grants) AS e(v) LOOP
      EXECUTE pg_catalog.format('GRANT EXECUTE ON FUNCTION %s TO %I%s', '"pgorm_personal"."recipients_customer"(bigint)', _grant ->> 'role',
        CASE WHEN (_grant ->> 'grantable')::boolean THEN ' WITH GRANT OPTION' ELSE '' END);
    END LOOP;
  END IF;
END;
$pgorm1$;
REVOKE ALL ON FUNCTION "pgorm_personal"."recipients_customer"(bigint) FROM PUBLIC;
COMMENT ON FUNCTION "pgorm_personal"."recipients_customer"(bigint) IS 'pgorm: personal-data layer: the recipients of the subject customer';
DO $pgorm1$
DECLARE
  _proc oid := pg_catalog.to_regprocedure('"pgorm_personal"."sweep"(integer, bytea)');
  _owner text;
  _grants jsonb;
  _grant jsonb;
BEGIN
  IF _proc IS NOT NULL AND (
    SELECT p.proargnames IS DISTINCT FROM ARRAY['batch', 'key']::text[]
      FROM pg_catalog.pg_proc AS p WHERE p.oid = _proc
  ) THEN
    SELECT r.rolname::text, COALESCE((SELECT pg_catalog.jsonb_agg(
      pg_catalog.jsonb_build_object('role', g.role, 'grantable', g.grantable) ORDER BY g.role)
      FROM (SELECT r2.rolname::text AS role, pg_catalog.bool_or(a.is_grantable) AS grantable
        FROM pg_catalog.aclexplode(p.proacl) AS a
        JOIN pg_catalog.pg_roles AS r2 ON r2.oid = a.grantee
        WHERE a.privilege_type = 'EXECUTE' AND a.grantee <> 0 AND a.grantee <> p.proowner
        GROUP BY r2.rolname) AS g), '[]'::jsonb)
      INTO _owner, _grants
      FROM pg_catalog.pg_proc AS p
      JOIN pg_catalog.pg_roles AS r ON r.oid = p.proowner
      WHERE p.oid = _proc;
    DROP FUNCTION "pgorm_personal"."sweep"(integer, bytea);
  END IF;
  CREATE OR REPLACE FUNCTION "pgorm_personal"."sweep"("batch" integer, "key" bytea DEFAULT NULL)
RETURNS jsonb
LANGUAGE plpgsql
VOLATILE
SECURITY DEFINER
SET search_path = pg_catalog, pg_temp
AS $pgorm$
#variable_conflict use_variable
DECLARE
  _tables jsonb := '[]';
  _cats jsonb;
  _rows bigint;
  _choices bigint := 0;
  _disclosures bigint := 0;
  _more boolean := FALSE;
BEGIN
  IF "batch" IS NULL THEN
    RAISE EXCEPTION USING ERRCODE = '22004', MESSAGE = 'pgorm: sweep was given no batch size';
  END IF;
  IF "batch" <= 0 THEN
    RAISE EXCEPTION USING ERRCODE = '22023', MESSAGE = 'pgorm: sweep requires a positive batch size';
  END IF;
  IF TRUE THEN
    _cats := '[]';
    WITH _pick AS (
      SELECT r."id" AS _k0
        FROM "public"."invoice" AS r
        WHERE (r."issued_at" IS NOT NULL AND r."issued_at" + '5 years'::interval <= pg_catalog.now()) AND (r."total_cents" IS NOT NULL)
        ORDER BY r."id"
        LIMIT "batch"
    )
    UPDATE "public"."invoice" AS r
      SET "total_cents" = CASE WHEN r."total_cents" IS NOT NULL THEN NULL ELSE r."total_cents" END
      FROM _pick
      WHERE r."id" = _pick._k0;
    GET DIAGNOSTICS _rows = ROW_COUNT;
    IF _rows > 0 THEN
      _cats := _cats || pg_catalog.jsonb_build_array(pg_catalog.jsonb_build_object('category', 'invoice', 'erasure', 'null', 'rows', _rows));
    END IF;
    IF _rows = "batch" THEN
      IF EXISTS (SELECT FROM "public"."invoice" AS r WHERE (r."issued_at" IS NOT NULL AND r."issued_at" + '5 years'::interval <= pg_catalog.now()) AND (r."total_cents" IS NOT NULL)) THEN
        _more := TRUE;
      END IF;
    END IF;
    IF _cats <> '[]' THEN
      _tables := _tables || pg_catalog.jsonb_build_array(pg_catalog.jsonb_build_object('schema', 'public', 'table', 'invoice', 'categories', _cats));
    END IF;
  END IF;
  WITH _pick AS (
    SELECT c."seq" AS _seq
      FROM "pgorm_personal"."choices_customer" AS c
      WHERE (c."at" + '3 years'::interval <= pg_catalog.now()) AND (NOT EXISTS (SELECT FROM "pgorm_personal"."choices_customer" AS latest WHERE (latest."id" = c."id") AND (latest."activity" IS NOT DISTINCT FROM c."activity") AND (latest."at" + '3 years'::interval > pg_catalog.now())))
      ORDER BY c."seq"
      LIMIT "batch"
  )
  DELETE FROM "pgorm_personal"."choices_customer" AS c
    USING _pick
    WHERE c."seq" = _pick._seq;
  GET DIAGNOSTICS _rows = ROW_COUNT;
  _choices := _choices + _rows;
  IF _rows = "batch" THEN
    IF EXISTS (SELECT FROM "pgorm_personal"."choices_customer" AS c WHERE (c."at" + '3 years'::interval <= pg_catalog.now()) AND (NOT EXISTS (SELECT FROM "pgorm_personal"."choices_customer" AS latest WHERE (latest."id" = c."id") AND (latest."activity" IS NOT DISTINCT FROM c."activity") AND (latest."at" + '3 years'::interval > pg_catalog.now())))) THEN
      _more := TRUE;
    END IF;
  END IF;
  WITH _pick AS (
    SELECT d."seq" AS _seq
      FROM "pgorm_personal"."disclosed_customer" AS d
      WHERE d."at" + '3 years'::interval <= pg_catalog.now()
      ORDER BY d."seq"
      LIMIT "batch"
  )
  DELETE FROM "pgorm_personal"."disclosed_customer" AS d
    USING _pick
    WHERE d."seq" = _pick._seq;
  GET DIAGNOSTICS _rows = ROW_COUNT;
  _disclosures := _disclosures + _rows;
  IF _rows = "batch" THEN
    IF EXISTS (SELECT FROM "pgorm_personal"."disclosed_customer" AS d WHERE d."at" + '3 years'::interval <= pg_catalog.now()) THEN
      _more := TRUE;
    END IF;
  END IF;
  RETURN pg_catalog.jsonb_build_object(
    'digest', (SELECT l."digest" FROM "pgorm_personal"."layer" AS l),
    'tables', _tables,
    'records', pg_catalog.jsonb_build_object('choices', _choices, 'disclosures', _disclosures),
    'more', _more
  );
END;
$pgorm$;
  IF _owner IS NOT NULL THEN
    IF _owner IS DISTINCT FROM current_user::text THEN
      EXECUTE pg_catalog.format('ALTER FUNCTION %s OWNER TO %I', '"pgorm_personal"."sweep"(integer, bytea)', _owner);
    END IF;
    REVOKE ALL ON FUNCTION "pgorm_personal"."sweep"(integer, bytea) FROM PUBLIC;
    FOR _grant IN SELECT e.v FROM pg_catalog.jsonb_array_elements(_grants) AS e(v) LOOP
      EXECUTE pg_catalog.format('GRANT EXECUTE ON FUNCTION %s TO %I%s', '"pgorm_personal"."sweep"(integer, bytea)', _grant ->> 'role',
        CASE WHEN (_grant ->> 'grantable')::boolean THEN ' WITH GRANT OPTION' ELSE '' END);
    END LOOP;
  END IF;
END;
$pgorm1$;
REVOKE ALL ON FUNCTION "pgorm_personal"."sweep"(integer, bytea) FROM PUBLIC;
COMMENT ON FUNCTION "pgorm_personal"."sweep"(integer, bytea) IS 'pgorm: personal-data layer: the retention sweep of expired data and records';
-- the layer's functions it does not declare
DO $pgorm$
DECLARE
  _function regprocedure;
BEGIN
  FOR _function IN
    SELECT p.oid::regprocedure
      FROM pg_catalog.pg_proc AS p
      JOIN pg_catalog.pg_description AS d
        ON d.objoid = p.oid AND d.classoid = 'pg_catalog.pg_proc'::regclass AND d.objsubid = 0
      WHERE p.pronamespace = '"pgorm_personal"'::regnamespace
        AND pg_catalog.starts_with(d.description, 'pgorm: personal-data layer')
        AND p.oid <> ALL (ARRAY['"pgorm_personal"."export_customer"(bigint)', '"pgorm_personal"."erase_customer"(bigint, bytea)', '"pgorm_personal"."opt_out_customer"(bigint, text, text, text)', '"pgorm_personal"."opt_in_customer"(bigint, text, text, text)', '"pgorm_personal"."disclose_customer"(bigint, text, text, text[], text, text)', '"pgorm_personal"."recipients_customer"(bigint)', '"pgorm_personal"."sweep"(integer, bytea)']::regprocedure[]::oid[])
      ORDER BY p.oid::regprocedure::text
  LOOP
    EXECUTE pg_catalog.format('DROP FUNCTION %s', _function);
  END LOOP;
END;
$pgorm$;
UPDATE "pgorm_personal"."layer" SET "digest" = 'a0011bcc653e136646202324ddd984743fdebcc4d54c68588e10df09bcf4aff9';
