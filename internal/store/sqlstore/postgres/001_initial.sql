-- HomeStore PostgreSQL migration 1.
-- Source: schema-only export of frozen Laravel revision 591cf04ef98add424de5de6218d27267239c2093,
-- replayed on PostgreSQL 19 in Actions run 48872485327. No user data.
-- Session settings are transaction-local; missing Hunspell files use built-in Russian stemming.
--
-- PostgreSQL database dump
--



SET LOCAL statement_timeout = 0;
SET LOCAL lock_timeout = 0;
SET LOCAL idle_in_transaction_session_timeout = 0;
SET LOCAL transaction_timeout = 0;
SET LOCAL client_encoding = 'UTF8';
SET LOCAL standard_conforming_strings = on;
SELECT pg_catalog.set_config('search_path', '', true);
SET LOCAL check_function_bodies = false;
SET LOCAL xmloption = content;
SET LOCAL client_min_messages = warning;
SET LOCAL row_security = off;

--
-- Name: pg_trgm; Type: EXTENSION; Schema: -; Owner: -
--

CREATE EXTENSION IF NOT EXISTS pg_trgm WITH SCHEMA public;


--
-- Name: audit_action; Type: TYPE; Schema: public; Owner: -
--

CREATE TYPE public.audit_action AS ENUM (
    'item.created',
    'item.updated',
    'item.deleted',
    'store.created',
    'store.updated',
    'store.deleted',
    'warehouse.created',
    'warehouse.updated',
    'warehouse.deleted',
    'label_preset.created',
    'label_preset.updated',
    'label_preset.deleted',
    'label_list.created',
    'label_list.updated',
    'label_list.deleted',
    'access_grant.created',
    'access_grant.updated',
    'access_grant.deleted',
    'user.created',
    'user.updated',
    'user.deleted',
    'operation.replenish',
    'operation.writeoff',
    'image.attached',
    'image.detached',
    'image.alt_updated',
    'image.reordered',
    'label.generate',
    'auth.login',
    'auth.logout',
    'category.created',
    'category.updated',
    'category.deleted',
    'property.created',
    'property.updated',
    'property.deleted',
    'property_group.created',
    'property_group.updated',
    'property_group.deleted',
    'dictionary.created',
    'dictionary.updated',
    'dictionary.deleted',
    'dictionary_value.created',
    'dictionary_value.updated',
    'dictionary_value.deleted',
    'unit.created',
    'unit.updated',
    'unit.deleted',
    'vendor.created',
    'vendor.updated',
    'vendor.deleted',
    'item.restored',
    'store.restored',
    'warehouse.restored',
    'label_preset.restored',
    'label_list.restored',
    'user.restored',
    'category.restored',
    'property.restored',
    'property_group.restored',
    'dictionary.restored',
    'dictionary_value.restored',
    'unit.restored',
    'vendor.restored',
    'option.updated'
);


--
-- Name: image_crop; Type: TYPE; Schema: public; Owner: -
--

CREATE TYPE public.image_crop AS ENUM (
    'cover',
    'contain'
);


--
-- Name: image_format; Type: TYPE; Schema: public; Owner: -
--

CREATE TYPE public.image_format AS ENUM (
    'webp',
    'avif',
    'jpeg'
);


--
-- Name: morph_root_vector(text); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.morph_root_vector(v text) RETURNS tsvector
    LANGUAGE plpgsql IMMUTABLE STRICT
    AS $$
DECLARE
  suffixes text[] := ARRAY[
    'ованный','ованная','ованное','ованные',
    'еванный','еванная','еванное','еванные',
    'анный','анная','анное','анные',
    'янный','янная','янное','янные',
    'енный','енная','енное','енные',
    'ующий','ующая','ующее','ующие',
    'авший','авшая','авшее','авшие',
    'явший','явшая','явшее','явшие',
    'вший','вшая','вшее','вшие',
    'вшись','ший','щая','щее','щие',
    'овый','овая','овое','овые',
    'овка','ование','ость','есть','ство','ация','яция','ение','ание','ота','его',
    'ый','ая','ое','ые','ий','ия','ие','ую','юю','ой','их','ым','ом','ах','ям','ами','ями',
    'овать','ывать','ать','ять','еть','ить',
    'ова','ева',
    'ер','ик','чик','щик','ка','ок','ек',
    'ов','ев','ин','ын',
    'ь','а','я','е','у','ю','ы','и','о','ё','й'
  ];
  prefixes text[] := ARRAY['о','об','обо','у','в','во','вы','на','за','до','по','при','про','пред','пере','от','ото','над','под','подо','с','со','из','изо','раз','рас','вз','без'];
  word text;
  tokens text[] := '{}'::text[];
  cur text;
  stem text;
  i int;
  j int;
  c int;
  uniq text[] := '{}'::text[];
BEGIN
  FOR word IN SELECT x FROM regexp_split_to_table(lower(v), '[^а-яёa-z0-9]+') x WHERE length(x) > 0
  LOOP
    IF word ~ '[0-9]' OR length(word) < 3 THEN
      tokens := tokens || word;
      CONTINUE;
    END IF;
    cur := word;
    tokens := tokens || cur;
    FOR c IN 1..4 LOOP
      stem := NULL;
      FOR i IN 1..array_length(suffixes,1) LOOP
        IF length(cur) > length(suffixes[i]) AND right(cur, length(suffixes[i])) = suffixes[i] AND length(cur) - length(suffixes[i]) >= 3 THEN
          stem := left(cur, length(cur) - length(suffixes[i]));
          EXIT;
        END IF;
      END LOOP;
      IF stem IS NULL THEN EXIT; END IF;
      cur := stem;
      tokens := tokens || cur;
      FOR j IN 1..array_length(prefixes,1) LOOP
        IF left(cur, length(prefixes[j])) = prefixes[j] AND length(cur) - length(prefixes[j]) >= 3 THEN
          tokens := tokens || substr(cur, length(prefixes[j]) + 1);
        END IF;
      END LOOP;
    END LOOP;
  END LOOP;
  SELECT array_agg(DISTINCT x) INTO uniq FROM unnest(tokens) x;
  RETURN to_tsvector('simple'::regconfig, array_to_string(uniq, ' '));
END
$$;


--
-- Name: morph_tsquery(text); Type: FUNCTION; Schema: public; Owner: -
--

CREATE FUNCTION public.morph_tsquery(v text) RETURNS tsquery
    LANGUAGE sql IMMUTABLE STRICT
    AS $$
  SELECT to_tsquery('simple', array_to_string(tsvector_to_array(public.morph_root_vector(v)), ' | '))
$$;


--
-- Name: russian_hunspell; Type: TEXT SEARCH DICTIONARY; Schema: public; Owner: -
--

-- Prefer the original dictionary when installed on the PostgreSQL host.
-- Managed/remote servers may not allow installing custom tsearch_data files.
DO $homestore_dictionary$
BEGIN
    CREATE TEXT SEARCH DICTIONARY public.russian_hunspell (
        TEMPLATE = pg_catalog.ispell,
        dictfile = 'ru_ru', afffile = 'ru_ru', stopwords = 'russian');
EXCEPTION WHEN undefined_file OR SQLSTATE 'F0000' THEN
    CREATE TEXT SEARCH DICTIONARY public.russian_hunspell (
        TEMPLATE = pg_catalog.snowball,
        language = 'russian', stopwords = 'russian');
END
$homestore_dictionary$;


--
-- Name: russian_hunspell; Type: TEXT SEARCH CONFIGURATION; Schema: public; Owner: -
--

CREATE TEXT SEARCH CONFIGURATION public.russian_hunspell (
    PARSER = pg_catalog."default" );

ALTER TEXT SEARCH CONFIGURATION public.russian_hunspell
    ADD MAPPING FOR asciiword WITH english_stem;

ALTER TEXT SEARCH CONFIGURATION public.russian_hunspell
    ADD MAPPING FOR word WITH public.russian_hunspell, russian_stem;

ALTER TEXT SEARCH CONFIGURATION public.russian_hunspell
    ADD MAPPING FOR numword WITH simple;

ALTER TEXT SEARCH CONFIGURATION public.russian_hunspell
    ADD MAPPING FOR email WITH simple;

ALTER TEXT SEARCH CONFIGURATION public.russian_hunspell
    ADD MAPPING FOR url WITH simple;

ALTER TEXT SEARCH CONFIGURATION public.russian_hunspell
    ADD MAPPING FOR host WITH simple;

ALTER TEXT SEARCH CONFIGURATION public.russian_hunspell
    ADD MAPPING FOR sfloat WITH simple;

ALTER TEXT SEARCH CONFIGURATION public.russian_hunspell
    ADD MAPPING FOR version WITH simple;

ALTER TEXT SEARCH CONFIGURATION public.russian_hunspell
    ADD MAPPING FOR hword_numpart WITH simple;

ALTER TEXT SEARCH CONFIGURATION public.russian_hunspell
    ADD MAPPING FOR hword_part WITH public.russian_hunspell, russian_stem;

ALTER TEXT SEARCH CONFIGURATION public.russian_hunspell
    ADD MAPPING FOR hword_asciipart WITH english_stem;

ALTER TEXT SEARCH CONFIGURATION public.russian_hunspell
    ADD MAPPING FOR numhword WITH simple;

ALTER TEXT SEARCH CONFIGURATION public.russian_hunspell
    ADD MAPPING FOR asciihword WITH english_stem;

ALTER TEXT SEARCH CONFIGURATION public.russian_hunspell
    ADD MAPPING FOR hword WITH public.russian_hunspell, russian_stem;

ALTER TEXT SEARCH CONFIGURATION public.russian_hunspell
    ADD MAPPING FOR url_path WITH simple;

ALTER TEXT SEARCH CONFIGURATION public.russian_hunspell
    ADD MAPPING FOR file WITH simple;

ALTER TEXT SEARCH CONFIGURATION public.russian_hunspell
    ADD MAPPING FOR "float" WITH simple;

ALTER TEXT SEARCH CONFIGURATION public.russian_hunspell
    ADD MAPPING FOR "int" WITH simple;

ALTER TEXT SEARCH CONFIGURATION public.russian_hunspell
    ADD MAPPING FOR uint WITH simple;


SET LOCAL default_tablespace = '';

SET LOCAL default_table_access_method = heap;

--
-- Name: access_grant; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.access_grant (
    id bigint NOT NULL,
    owner_id bigint NOT NULL,
    user_id bigint NOT NULL,
    entity_type character varying(50) DEFAULT 'warehouse'::character varying NOT NULL,
    entity_id bigint,
    rights jsonb NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone
);


--
-- Name: access_grant_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.access_grant_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: access_grant_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.access_grant_id_seq OWNED BY public.access_grant.id;


--
-- Name: audit_log; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.audit_log (
    id bigint NOT NULL,
    actor_id bigint,
    owner_id bigint,
    item_id bigint,
    store_id bigint,
    warehouse_id bigint,
    label_preset_id bigint,
    label_list_id bigint,
    access_grant_id bigint,
    target_user_id bigint,
    payload jsonb,
    user_agent character varying(512),
    created_at timestamp(0) without time zone,
    action public.audit_action NOT NULL,
    client_ip inet,
    category_id bigint,
    property_id bigint,
    property_group_id bigint,
    dictionary_id bigint,
    dictionary_value_id bigint,
    unit_id bigint,
    vendor_id bigint,
    CONSTRAINT audit_log_single_target CHECK ((num_nonnulls(item_id, store_id, warehouse_id, label_preset_id, label_list_id, access_grant_id, target_user_id, category_id, property_id, property_group_id, dictionary_id, dictionary_value_id, unit_id, vendor_id) <= 1))
);


--
-- Name: audit_log_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.audit_log_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: audit_log_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.audit_log_id_seq OWNED BY public.audit_log.id;


--
-- Name: category; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.category (
    id bigint NOT NULL,
    user_id bigint NOT NULL,
    title text NOT NULL,
    parent_id bigint,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    deleted_at timestamp(0) without time zone
);


--
-- Name: category_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.category_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: category_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.category_id_seq OWNED BY public.category.id;


--
-- Name: code; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.code (
    id bigint NOT NULL,
    code text NOT NULL,
    item_id bigint,
    store_id bigint,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    user_id bigint,
    label_list_id bigint,
    sort integer DEFAULT 0 NOT NULL,
    CONSTRAINT code_xor_check CHECK (((store_id IS NULL) OR (item_id IS NULL)))
);


--
-- Name: code_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.code_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: code_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.code_id_seq OWNED BY public.code.id;


--
-- Name: dictionary; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.dictionary (
    id bigint NOT NULL,
    user_id bigint NOT NULL,
    title text NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    deleted_at timestamp(0) without time zone
);


--
-- Name: dictionary_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.dictionary_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: dictionary_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.dictionary_id_seq OWNED BY public.dictionary.id;


--
-- Name: dictionary_value; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.dictionary_value (
    id bigint NOT NULL,
    dictionary_id bigint NOT NULL,
    title text NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    deleted_at timestamp(0) without time zone
);


--
-- Name: dictionary_value_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.dictionary_value_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: dictionary_value_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.dictionary_value_id_seq OWNED BY public.dictionary_value.id;


--
-- Name: file; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.file (
    id bigint NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone
);


--
-- Name: file_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.file_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: file_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.file_id_seq OWNED BY public.file.id;


--
-- Name: font; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.font (
    id bigint NOT NULL,
    name character varying(255) NOT NULL,
    key character varying(255) NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone
);


--
-- Name: font_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.font_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: font_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.font_id_seq OWNED BY public.font.id;


--
-- Name: image; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.image (
    id bigint NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    path text,
    original_name text,
    mime character varying(255),
    sha256 character varying(64),
    width integer,
    height integer,
    size integer
);


--
-- Name: image_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.image_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: image_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.image_id_seq OWNED BY public.image.id;


--
-- Name: image_m2m_category; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.image_m2m_category (
    id bigint NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    image_id bigint,
    category_id bigint,
    alt character varying(255),
    weight integer DEFAULT 0
);


--
-- Name: image_m2m_category_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.image_m2m_category_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: image_m2m_category_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.image_m2m_category_id_seq OWNED BY public.image_m2m_category.id;


--
-- Name: image_m2m_item; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.image_m2m_item (
    id bigint NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    image_id bigint,
    item_id bigint,
    alt character varying(255),
    weight integer DEFAULT 0
);


--
-- Name: image_m2m_item_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.image_m2m_item_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: image_m2m_item_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.image_m2m_item_id_seq OWNED BY public.image_m2m_item.id;


--
-- Name: image_m2m_label_preset; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.image_m2m_label_preset (
    id bigint NOT NULL,
    image_id bigint NOT NULL,
    label_preset_id bigint NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone
);


--
-- Name: image_m2m_label_preset_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.image_m2m_label_preset_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: image_m2m_label_preset_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.image_m2m_label_preset_id_seq OWNED BY public.image_m2m_label_preset.id;


--
-- Name: image_m2m_store; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.image_m2m_store (
    id bigint NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    image_id bigint,
    store_id bigint,
    alt character varying(255),
    weight integer DEFAULT 0
);


--
-- Name: image_m2m_store_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.image_m2m_store_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: image_m2m_store_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.image_m2m_store_id_seq OWNED BY public.image_m2m_store.id;


--
-- Name: image_m2m_warehouse; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.image_m2m_warehouse (
    id bigint NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    image_id bigint,
    warehouse_id bigint,
    alt character varying(255),
    weight integer DEFAULT 0
);


--
-- Name: image_m2m_warehouse_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.image_m2m_warehouse_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: image_m2m_warehouse_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.image_m2m_warehouse_id_seq OWNED BY public.image_m2m_warehouse.id;


--
-- Name: item; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.item (
    id bigint NOT NULL,
    title text NOT NULL,
    title_print text,
    store_id bigint,
    quantity bigint,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    search_vector tsvector GENERATED ALWAYS AS ((setweight(to_tsvector('public.russian_hunspell'::regconfig, COALESCE(title, ''::text)), 'A'::"char") || setweight(to_tsvector('public.russian_hunspell'::regconfig, COALESCE(title_print, ''::text)), 'B'::"char"))) STORED NOT NULL,
    user_id bigint,
    morph_vector tsvector GENERATED ALWAYS AS (public.morph_root_vector(((COALESCE(title, ''::text) || ' '::text) || COALESCE(title_print, ''::text)))) STORED,
    category_id bigint,
    vendor_id bigint,
    deleted_at timestamp(0) without time zone,
    release_code_on_writeoff boolean DEFAULT false NOT NULL,
    partial_writeoff boolean DEFAULT false NOT NULL
);


--
-- Name: item_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.item_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: item_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.item_id_seq OWNED BY public.item.id;


--
-- Name: item_partial_property; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.item_partial_property (
    id bigint NOT NULL,
    item_id bigint NOT NULL,
    property_id bigint NOT NULL,
    step double precision DEFAULT '1'::double precision NOT NULL,
    is_full_reason boolean DEFAULT true NOT NULL,
    sort integer DEFAULT 0 NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone
);


--
-- Name: item_partial_property_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.item_partial_property_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: item_partial_property_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.item_partial_property_id_seq OWNED BY public.item_partial_property.id;


--
-- Name: item_partial_remaining; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.item_partial_remaining (
    id bigint NOT NULL,
    item_id bigint NOT NULL,
    property_id bigint NOT NULL,
    remaining double precision DEFAULT '0'::double precision NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone
);


--
-- Name: item_partial_remaining_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.item_partial_remaining_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: item_partial_remaining_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.item_partial_remaining_id_seq OWNED BY public.item_partial_remaining.id;


--
-- Name: item_property; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.item_property (
    id bigint NOT NULL,
    item_id bigint NOT NULL,
    property_id bigint NOT NULL,
    value text,
    dictionary_value_id bigint,
    sort integer DEFAULT 0 NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    value_text text GENERATED ALWAYS AS (NULLIF(btrim(replace(value, chr(160), ' '::text)), ''::text)) STORED,
    value_int bigint GENERATED ALWAYS AS (
CASE
    WHEN (regexp_replace(replace(replace(value, chr(160), ' '::text), ' '::text, ''::text), ','::text, '.'::text, 'g'::text) ~ '^[+-]?[0-9]{1,18}$'::text) THEN (regexp_replace(replace(replace(value, chr(160), ' '::text), ' '::text, ''::text), ','::text, '.'::text, 'g'::text))::bigint
    ELSE NULL::bigint
END) STORED,
    value_float double precision GENERATED ALWAYS AS (
CASE
    WHEN (regexp_replace(replace(replace(value, chr(160), ' '::text), ' '::text, ''::text), ','::text, '.'::text, 'g'::text) ~ '^[+-]?[0-9]+([.][0-9]+)?$'::text) THEN (regexp_replace(replace(replace(value, chr(160), ' '::text), ' '::text, ''::text), ','::text, '.'::text, 'g'::text))::double precision
    ELSE NULL::double precision
END) STORED,
    value_bool boolean GENERATED ALWAYS AS (
CASE lower(btrim(replace(value, chr(160), ' '::text)))
    WHEN 'да'::text THEN true
    WHEN 'yes'::text THEN true
    WHEN 'true'::text THEN true
    WHEN '1'::text THEN true
    WHEN 'on'::text THEN true
    WHEN 'нет'::text THEN false
    WHEN 'no'::text THEN false
    WHEN 'false'::text THEN false
    WHEN '0'::text THEN false
    WHEN 'off'::text THEN false
    ELSE NULL::boolean
END) STORED
);


--
-- Name: item_property_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.item_property_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: item_property_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.item_property_id_seq OWNED BY public.item_property.id;


--
-- Name: label_list; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.label_list (
    id bigint NOT NULL,
    title character varying(255) NOT NULL,
    label_preset_id bigint,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    search_vector tsvector GENERATED ALWAYS AS (setweight(to_tsvector('public.russian_hunspell'::regconfig, (COALESCE(title, (''::text)::character varying))::text), 'A'::"char")) STORED NOT NULL,
    user_id bigint,
    print_all_codes boolean DEFAULT false NOT NULL,
    deleted_at timestamp(0) without time zone
);


--
-- Name: label_list_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.label_list_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: label_list_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.label_list_id_seq OWNED BY public.label_list.id;


--
-- Name: label_list_m2m_item; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.label_list_m2m_item (
    id bigint NOT NULL,
    label_list_id bigint NOT NULL,
    item_id bigint NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone
);


--
-- Name: label_list_m2m_item_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.label_list_m2m_item_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: label_list_m2m_item_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.label_list_m2m_item_id_seq OWNED BY public.label_list_m2m_item.id;


--
-- Name: label_list_m2m_store; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.label_list_m2m_store (
    id bigint NOT NULL,
    label_list_id bigint NOT NULL,
    store_id bigint NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone
);


--
-- Name: label_list_m2m_store_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.label_list_m2m_store_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: label_list_m2m_store_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.label_list_m2m_store_id_seq OWNED BY public.label_list_m2m_store.id;


--
-- Name: label_preset; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.label_preset (
    id bigint NOT NULL,
    title character varying(255) NOT NULL,
    page_width double precision DEFAULT '210'::double precision NOT NULL,
    page_height double precision DEFAULT '297'::double precision NOT NULL,
    page_margin_top double precision DEFAULT '10'::double precision NOT NULL,
    page_margin_right double precision DEFAULT '10'::double precision NOT NULL,
    page_margin_bottom double precision DEFAULT '10'::double precision NOT NULL,
    page_margin_left double precision DEFAULT '10'::double precision NOT NULL,
    cell_width double precision DEFAULT '78'::double precision NOT NULL,
    cell_height double precision DEFAULT '23'::double precision NOT NULL,
    cell_pad_top double precision DEFAULT '3'::double precision NOT NULL,
    cell_pad_right double precision DEFAULT '5'::double precision NOT NULL,
    cell_pad_bottom double precision DEFAULT '5'::double precision NOT NULL,
    cell_pad_left double precision DEFAULT '5'::double precision NOT NULL,
    barcode_position character varying(255) DEFAULT 'left'::character varying NOT NULL,
    barcode_text_gap double precision DEFAULT '2'::double precision NOT NULL,
    barcode_size double precision DEFAULT '13'::double precision NOT NULL,
    font_id bigint,
    font_size_min double precision DEFAULT '5'::double precision NOT NULL,
    font_size_max double precision DEFAULT '24'::double precision NOT NULL,
    font_size_step double precision DEFAULT '0.5'::double precision NOT NULL,
    line_height_factor double precision DEFAULT '1.25'::double precision NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    user_id bigint,
    is_system boolean DEFAULT false NOT NULL,
    show_text boolean DEFAULT true NOT NULL,
    deleted_at timestamp(0) without time zone
);


--
-- Name: label_preset_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.label_preset_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: label_preset_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.label_preset_id_seq OWNED BY public.label_preset.id;


--
-- Name: option; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.option (
    id bigint NOT NULL,
    user_id bigint NOT NULL,
    menu_order jsonb DEFAULT '[]'::jsonb NOT NULL,
    menu_hidden jsonb DEFAULT '[]'::jsonb NOT NULL,
    operation_mode character varying(16) DEFAULT 'search'::character varying NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    remember_operation_mode boolean DEFAULT true NOT NULL,
    locale character varying(5) DEFAULT 'ru'::character varying NOT NULL,
    theme character varying(16) DEFAULT 'system'::character varying NOT NULL,
    accent character varying(16) DEFAULT 'blue'::character varying NOT NULL,
    link_click character varying(16) DEFAULT 'navigate'::character varying NOT NULL,
    CONSTRAINT option_locale_check CHECK (((locale)::text = ANY ((ARRAY['ru'::character varying, 'en'::character varying])::text[]))),
    CONSTRAINT option_menu_hidden_check CHECK ((jsonb_typeof(menu_hidden) = 'array'::text)),
    CONSTRAINT option_menu_order_check CHECK ((jsonb_typeof(menu_order) = 'array'::text)),
    CONSTRAINT option_operation_mode_check CHECK (((operation_mode)::text = ANY ((ARRAY['search'::character varying, 'replenish'::character varying, 'writeoff'::character varying])::text[])))
);


--
-- Name: option_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.option_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: option_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.option_id_seq OWNED BY public.option.id;


--
-- Name: property; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.property (
    id bigint NOT NULL,
    user_id bigint NOT NULL,
    title text NOT NULL,
    type character varying(16) DEFAULT 'string'::character varying NOT NULL,
    group_id bigint,
    unit_id bigint,
    dictionary_id bigint,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    deleted_at timestamp(0) without time zone
);


--
-- Name: property_group; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.property_group (
    id bigint NOT NULL,
    user_id bigint NOT NULL,
    title text NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    deleted_at timestamp(0) without time zone
);


--
-- Name: property_group_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.property_group_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: property_group_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.property_group_id_seq OWNED BY public.property_group.id;


--
-- Name: property_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.property_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: property_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.property_id_seq OWNED BY public.property.id;


--
-- Name: stock_operation; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.stock_operation (
    id bigint NOT NULL,
    user_id bigint,
    direction character varying(16) NOT NULL,
    comment text,
    reversed_operation_id bigint,
    reversed_at timestamp(0) without time zone,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    CONSTRAINT stock_operation_direction_check CHECK (((direction)::text = ANY ((ARRAY['writeoff'::character varying, 'replenish'::character varying])::text[])))
);


--
-- Name: stock_operation_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.stock_operation_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: stock_operation_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.stock_operation_id_seq OWNED BY public.stock_operation.id;


--
-- Name: stock_operation_item; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.stock_operation_item (
    id bigint NOT NULL,
    operation_id bigint NOT NULL,
    item_id bigint,
    owner_id bigint,
    item_title text NOT NULL,
    source_row_id bigint,
    quantity bigint NOT NULL,
    reversed_quantity bigint DEFAULT '0'::bigint NOT NULL,
    before bigint,
    after bigint,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    released_code_id bigint,
    property_id bigint,
    property_title character varying(255),
    amount double precision,
    property_before double precision,
    property_after double precision,
    reversed_amount double precision DEFAULT '0'::double precision NOT NULL,
    CONSTRAINT stock_operation_item_quantity_check CHECK ((((quantity > 0) AND (amount IS NULL)) OR ((quantity >= 0) AND (amount > (0)::double precision)))),
    CONSTRAINT stock_operation_item_reversed_check CHECK (((reversed_quantity >= 0) AND (reversed_quantity <= quantity) AND (reversed_amount >= (0)::double precision) AND ((amount IS NULL) OR (reversed_amount <= amount))))
);


--
-- Name: stock_operation_item_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.stock_operation_item_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: stock_operation_item_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.stock_operation_item_id_seq OWNED BY public.stock_operation_item.id;


--
-- Name: store; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.store (
    id bigint NOT NULL,
    title text NOT NULL,
    title_print text,
    parent_id bigint,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    search_vector tsvector GENERATED ALWAYS AS ((setweight(to_tsvector('public.russian_hunspell'::regconfig, COALESCE(title, ''::text)), 'A'::"char") || setweight(to_tsvector('public.russian_hunspell'::regconfig, COALESCE(title_print, ''::text)), 'B'::"char"))) STORED NOT NULL,
    user_id bigint,
    warehouse_id bigint,
    warehouse_root_id bigint,
    morph_vector tsvector GENERATED ALWAYS AS (public.morph_root_vector(((COALESCE(title, ''::text) || ' '::text) || COALESCE(title_print, ''::text)))) STORED,
    deleted_at timestamp(0) without time zone
);


--
-- Name: store_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.store_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: store_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.store_id_seq OWNED BY public.store.id;


--
-- Name: thumbnail; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.thumbnail (
    id bigint NOT NULL,
    format public.image_format NOT NULL,
    width integer NOT NULL,
    height integer NOT NULL,
    crop public.image_crop NOT NULL,
    key character varying(255) NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone
);


--
-- Name: thumbnail_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.thumbnail_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: thumbnail_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.thumbnail_id_seq OWNED BY public.thumbnail.id;


--
-- Name: unit; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.unit (
    id bigint NOT NULL,
    user_id bigint NOT NULL,
    title_short character varying(16) NOT NULL,
    title_full character varying(255) NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    deleted_at timestamp(0) without time zone
);


--
-- Name: unit_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.unit_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: unit_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.unit_id_seq OWNED BY public.unit.id;


--
-- Name: user; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public."user" (
    id bigint NOT NULL,
    name character varying(255) NOT NULL,
    email character varying(255) NOT NULL,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    password character varying(255),
    avatar_id bigint,
    deleted_at timestamp(0) without time zone
);


--
-- Name: user_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.user_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: user_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.user_id_seq OWNED BY public."user".id;


--
-- Name: user_token; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.user_token (
    id bigint NOT NULL,
    user_id bigint NOT NULL,
    name character varying(255),
    token character varying(128) NOT NULL,
    abilities json,
    expires_at timestamp(0) without time zone,
    last_used_at timestamp(0) without time zone,
    last_used_ip inet,
    user_agent character varying(512),
    revoked_at timestamp(0) without time zone,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone
);


--
-- Name: user_token_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.user_token_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: user_token_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.user_token_id_seq OWNED BY public.user_token.id;


--
-- Name: vendor; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.vendor (
    id bigint NOT NULL,
    user_id bigint NOT NULL,
    title text NOT NULL,
    description text,
    logo_id bigint,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    deleted_at timestamp(0) without time zone
);


--
-- Name: vendor_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.vendor_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: vendor_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.vendor_id_seq OWNED BY public.vendor.id;


--
-- Name: warehouse; Type: TABLE; Schema: public; Owner: -
--

CREATE TABLE public.warehouse (
    id bigint NOT NULL,
    title text NOT NULL,
    user_id bigint,
    created_at timestamp(0) without time zone,
    updated_at timestamp(0) without time zone,
    deleted_at timestamp(0) without time zone
);


--
-- Name: warehouse_id_seq; Type: SEQUENCE; Schema: public; Owner: -
--

CREATE SEQUENCE public.warehouse_id_seq
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;


--
-- Name: warehouse_id_seq; Type: SEQUENCE OWNED BY; Schema: public; Owner: -
--

ALTER SEQUENCE public.warehouse_id_seq OWNED BY public.warehouse.id;


--
-- Name: access_grant id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.access_grant ALTER COLUMN id SET DEFAULT nextval('public.access_grant_id_seq'::regclass);


--
-- Name: audit_log id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.audit_log ALTER COLUMN id SET DEFAULT nextval('public.audit_log_id_seq'::regclass);


--
-- Name: category id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.category ALTER COLUMN id SET DEFAULT nextval('public.category_id_seq'::regclass);


--
-- Name: code id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.code ALTER COLUMN id SET DEFAULT nextval('public.code_id_seq'::regclass);


--
-- Name: dictionary id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.dictionary ALTER COLUMN id SET DEFAULT nextval('public.dictionary_id_seq'::regclass);


--
-- Name: dictionary_value id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.dictionary_value ALTER COLUMN id SET DEFAULT nextval('public.dictionary_value_id_seq'::regclass);


--
-- Name: file id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.file ALTER COLUMN id SET DEFAULT nextval('public.file_id_seq'::regclass);


--
-- Name: font id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.font ALTER COLUMN id SET DEFAULT nextval('public.font_id_seq'::regclass);


--
-- Name: image id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.image ALTER COLUMN id SET DEFAULT nextval('public.image_id_seq'::regclass);


--
-- Name: image_m2m_category id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.image_m2m_category ALTER COLUMN id SET DEFAULT nextval('public.image_m2m_category_id_seq'::regclass);


--
-- Name: image_m2m_item id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.image_m2m_item ALTER COLUMN id SET DEFAULT nextval('public.image_m2m_item_id_seq'::regclass);


--
-- Name: image_m2m_label_preset id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.image_m2m_label_preset ALTER COLUMN id SET DEFAULT nextval('public.image_m2m_label_preset_id_seq'::regclass);


--
-- Name: image_m2m_store id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.image_m2m_store ALTER COLUMN id SET DEFAULT nextval('public.image_m2m_store_id_seq'::regclass);


--
-- Name: image_m2m_warehouse id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.image_m2m_warehouse ALTER COLUMN id SET DEFAULT nextval('public.image_m2m_warehouse_id_seq'::regclass);


--
-- Name: item id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.item ALTER COLUMN id SET DEFAULT nextval('public.item_id_seq'::regclass);


--
-- Name: item_partial_property id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.item_partial_property ALTER COLUMN id SET DEFAULT nextval('public.item_partial_property_id_seq'::regclass);


--
-- Name: item_partial_remaining id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.item_partial_remaining ALTER COLUMN id SET DEFAULT nextval('public.item_partial_remaining_id_seq'::regclass);


--
-- Name: item_property id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.item_property ALTER COLUMN id SET DEFAULT nextval('public.item_property_id_seq'::regclass);


--
-- Name: label_list id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.label_list ALTER COLUMN id SET DEFAULT nextval('public.label_list_id_seq'::regclass);


--
-- Name: label_list_m2m_item id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.label_list_m2m_item ALTER COLUMN id SET DEFAULT nextval('public.label_list_m2m_item_id_seq'::regclass);


--
-- Name: label_list_m2m_store id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.label_list_m2m_store ALTER COLUMN id SET DEFAULT nextval('public.label_list_m2m_store_id_seq'::regclass);


--
-- Name: label_preset id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.label_preset ALTER COLUMN id SET DEFAULT nextval('public.label_preset_id_seq'::regclass);


--
-- Name: option id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.option ALTER COLUMN id SET DEFAULT nextval('public.option_id_seq'::regclass);


--
-- Name: property id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.property ALTER COLUMN id SET DEFAULT nextval('public.property_id_seq'::regclass);


--
-- Name: property_group id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.property_group ALTER COLUMN id SET DEFAULT nextval('public.property_group_id_seq'::regclass);


--
-- Name: stock_operation id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.stock_operation ALTER COLUMN id SET DEFAULT nextval('public.stock_operation_id_seq'::regclass);


--
-- Name: stock_operation_item id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.stock_operation_item ALTER COLUMN id SET DEFAULT nextval('public.stock_operation_item_id_seq'::regclass);


--
-- Name: store id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.store ALTER COLUMN id SET DEFAULT nextval('public.store_id_seq'::regclass);


--
-- Name: thumbnail id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.thumbnail ALTER COLUMN id SET DEFAULT nextval('public.thumbnail_id_seq'::regclass);


--
-- Name: unit id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.unit ALTER COLUMN id SET DEFAULT nextval('public.unit_id_seq'::regclass);


--
-- Name: user id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public."user" ALTER COLUMN id SET DEFAULT nextval('public.user_id_seq'::regclass);


--
-- Name: user_token id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.user_token ALTER COLUMN id SET DEFAULT nextval('public.user_token_id_seq'::regclass);


--
-- Name: vendor id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.vendor ALTER COLUMN id SET DEFAULT nextval('public.vendor_id_seq'::regclass);


--
-- Name: warehouse id; Type: DEFAULT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.warehouse ALTER COLUMN id SET DEFAULT nextval('public.warehouse_id_seq'::regclass);


--
-- Name: access_grant access_grant_owner_id_entity_type_entity_id_user_id_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.access_grant
    ADD CONSTRAINT access_grant_owner_id_entity_type_entity_id_user_id_unique UNIQUE (owner_id, entity_type, entity_id, user_id);


--
-- Name: access_grant access_grant_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.access_grant
    ADD CONSTRAINT access_grant_pkey PRIMARY KEY (id);


--
-- Name: audit_log audit_log_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.audit_log
    ADD CONSTRAINT audit_log_pkey PRIMARY KEY (id);


--
-- Name: category category_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.category
    ADD CONSTRAINT category_pkey PRIMARY KEY (id);


--
-- Name: code code_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.code
    ADD CONSTRAINT code_pkey PRIMARY KEY (id);


--
-- Name: dictionary dictionary_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.dictionary
    ADD CONSTRAINT dictionary_pkey PRIMARY KEY (id);


--
-- Name: dictionary_value dictionary_value_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.dictionary_value
    ADD CONSTRAINT dictionary_value_pkey PRIMARY KEY (id);


--
-- Name: file file_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.file
    ADD CONSTRAINT file_pkey PRIMARY KEY (id);


--
-- Name: font font_key_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.font
    ADD CONSTRAINT font_key_unique UNIQUE (key);


--
-- Name: font font_name_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.font
    ADD CONSTRAINT font_name_unique UNIQUE (name);


--
-- Name: font font_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.font
    ADD CONSTRAINT font_pkey PRIMARY KEY (id);


--
-- Name: image_m2m_category image_m2m_category_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.image_m2m_category
    ADD CONSTRAINT image_m2m_category_pkey PRIMARY KEY (id);


--
-- Name: image_m2m_item image_m2m_item_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.image_m2m_item
    ADD CONSTRAINT image_m2m_item_pkey PRIMARY KEY (id);


--
-- Name: image_m2m_label_preset image_m2m_label_preset_image_id_label_preset_id_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.image_m2m_label_preset
    ADD CONSTRAINT image_m2m_label_preset_image_id_label_preset_id_unique UNIQUE (image_id, label_preset_id);


--
-- Name: image_m2m_label_preset image_m2m_label_preset_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.image_m2m_label_preset
    ADD CONSTRAINT image_m2m_label_preset_pkey PRIMARY KEY (id);


--
-- Name: image_m2m_store image_m2m_store_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.image_m2m_store
    ADD CONSTRAINT image_m2m_store_pkey PRIMARY KEY (id);


--
-- Name: image_m2m_warehouse image_m2m_warehouse_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.image_m2m_warehouse
    ADD CONSTRAINT image_m2m_warehouse_pkey PRIMARY KEY (id);


--
-- Name: image image_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.image
    ADD CONSTRAINT image_pkey PRIMARY KEY (id);


--
-- Name: image image_sha256_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.image
    ADD CONSTRAINT image_sha256_unique UNIQUE (sha256);


--
-- Name: item_partial_property item_partial_property_item_property_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.item_partial_property
    ADD CONSTRAINT item_partial_property_item_property_unique UNIQUE (item_id, property_id);


--
-- Name: item_partial_property item_partial_property_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.item_partial_property
    ADD CONSTRAINT item_partial_property_pkey PRIMARY KEY (id);


--
-- Name: item_partial_remaining item_partial_remaining_item_property_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.item_partial_remaining
    ADD CONSTRAINT item_partial_remaining_item_property_unique UNIQUE (item_id, property_id);


--
-- Name: item_partial_remaining item_partial_remaining_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.item_partial_remaining
    ADD CONSTRAINT item_partial_remaining_pkey PRIMARY KEY (id);


--
-- Name: item item_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.item
    ADD CONSTRAINT item_pkey PRIMARY KEY (id);


--
-- Name: item_property item_property_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.item_property
    ADD CONSTRAINT item_property_pkey PRIMARY KEY (id);


--
-- Name: label_list_m2m_item label_list_m2m_item_label_list_id_item_id_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.label_list_m2m_item
    ADD CONSTRAINT label_list_m2m_item_label_list_id_item_id_unique UNIQUE (label_list_id, item_id);


--
-- Name: label_list_m2m_item label_list_m2m_item_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.label_list_m2m_item
    ADD CONSTRAINT label_list_m2m_item_pkey PRIMARY KEY (id);


--
-- Name: label_list_m2m_store label_list_m2m_store_label_list_id_store_id_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.label_list_m2m_store
    ADD CONSTRAINT label_list_m2m_store_label_list_id_store_id_unique UNIQUE (label_list_id, store_id);


--
-- Name: label_list_m2m_store label_list_m2m_store_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.label_list_m2m_store
    ADD CONSTRAINT label_list_m2m_store_pkey PRIMARY KEY (id);


--
-- Name: label_list label_list_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.label_list
    ADD CONSTRAINT label_list_pkey PRIMARY KEY (id);


--
-- Name: label_preset label_preset_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.label_preset
    ADD CONSTRAINT label_preset_pkey PRIMARY KEY (id);


--
-- Name: option option_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.option
    ADD CONSTRAINT option_pkey PRIMARY KEY (id);


--
-- Name: option option_user_id_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.option
    ADD CONSTRAINT option_user_id_unique UNIQUE (user_id);


--
-- Name: property_group property_group_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.property_group
    ADD CONSTRAINT property_group_pkey PRIMARY KEY (id);


--
-- Name: property property_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.property
    ADD CONSTRAINT property_pkey PRIMARY KEY (id);


--
-- Name: stock_operation_item stock_operation_item_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.stock_operation_item
    ADD CONSTRAINT stock_operation_item_pkey PRIMARY KEY (id);


--
-- Name: stock_operation stock_operation_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.stock_operation
    ADD CONSTRAINT stock_operation_pkey PRIMARY KEY (id);


--
-- Name: store store_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.store
    ADD CONSTRAINT store_pkey PRIMARY KEY (id);


--
-- Name: thumbnail thumbnail_key_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.thumbnail
    ADD CONSTRAINT thumbnail_key_unique UNIQUE (key);


--
-- Name: thumbnail thumbnail_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.thumbnail
    ADD CONSTRAINT thumbnail_pkey PRIMARY KEY (id);


--
-- Name: unit unit_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.unit
    ADD CONSTRAINT unit_pkey PRIMARY KEY (id);


--
-- Name: user user_email_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public."user"
    ADD CONSTRAINT user_email_unique UNIQUE (email);


--
-- Name: user user_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public."user"
    ADD CONSTRAINT user_pkey PRIMARY KEY (id);


--
-- Name: user_token user_token_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.user_token
    ADD CONSTRAINT user_token_pkey PRIMARY KEY (id);


--
-- Name: user_token user_token_token_unique; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.user_token
    ADD CONSTRAINT user_token_token_unique UNIQUE (token);


--
-- Name: vendor vendor_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.vendor
    ADD CONSTRAINT vendor_pkey PRIMARY KEY (id);


--
-- Name: warehouse warehouse_pkey; Type: CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.warehouse
    ADD CONSTRAINT warehouse_pkey PRIMARY KEY (id);


--
-- Name: audit_log_access_grant_id_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX audit_log_access_grant_id_idx ON public.audit_log USING btree (access_grant_id);


--
-- Name: audit_log_action_created_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX audit_log_action_created_idx ON public.audit_log USING btree (action, created_at);


--
-- Name: audit_log_actor_id_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX audit_log_actor_id_idx ON public.audit_log USING btree (actor_id);


--
-- Name: audit_log_category_id_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX audit_log_category_id_idx ON public.audit_log USING btree (category_id);


--
-- Name: audit_log_dictionary_id_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX audit_log_dictionary_id_idx ON public.audit_log USING btree (dictionary_id);


--
-- Name: audit_log_dictionary_value_id_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX audit_log_dictionary_value_id_idx ON public.audit_log USING btree (dictionary_value_id);


--
-- Name: audit_log_item_id_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX audit_log_item_id_idx ON public.audit_log USING btree (item_id);


--
-- Name: audit_log_label_list_id_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX audit_log_label_list_id_idx ON public.audit_log USING btree (label_list_id);


--
-- Name: audit_log_label_preset_id_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX audit_log_label_preset_id_idx ON public.audit_log USING btree (label_preset_id);


--
-- Name: audit_log_owner_created_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX audit_log_owner_created_idx ON public.audit_log USING btree (owner_id, created_at);


--
-- Name: audit_log_payload_gin; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX audit_log_payload_gin ON public.audit_log USING gin (payload);


--
-- Name: audit_log_property_group_id_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX audit_log_property_group_id_idx ON public.audit_log USING btree (property_group_id);


--
-- Name: audit_log_property_id_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX audit_log_property_id_idx ON public.audit_log USING btree (property_id);


--
-- Name: audit_log_store_id_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX audit_log_store_id_idx ON public.audit_log USING btree (store_id);


--
-- Name: audit_log_target_user_id_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX audit_log_target_user_id_idx ON public.audit_log USING btree (target_user_id);


--
-- Name: audit_log_unit_id_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX audit_log_unit_id_idx ON public.audit_log USING btree (unit_id);


--
-- Name: audit_log_vendor_id_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX audit_log_vendor_id_idx ON public.audit_log USING btree (vendor_id);


--
-- Name: audit_log_warehouse_id_idx; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX audit_log_warehouse_id_idx ON public.audit_log USING btree (warehouse_id);


--
-- Name: category_parent_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX category_parent_id_index ON public.category USING btree (parent_id);


--
-- Name: category_user_parent_title_unique; Type: INDEX; Schema: public; Owner: -
--

CREATE UNIQUE INDEX category_user_parent_title_unique ON public.category USING btree (user_id, COALESCE(parent_id, (0)::bigint), title) WHERE (deleted_at IS NULL);


--
-- Name: code_code_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX code_code_index ON public.code USING btree (code);


--
-- Name: code_item_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX code_item_id_index ON public.code USING btree (item_id);


--
-- Name: code_item_sort_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX code_item_sort_index ON public.code USING btree (item_id, sort);


--
-- Name: code_label_list_code_unique; Type: INDEX; Schema: public; Owner: -
--

CREATE UNIQUE INDEX code_label_list_code_unique ON public.code USING btree (code) WHERE (label_list_id IS NOT NULL);


--
-- Name: code_label_list_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX code_label_list_id_index ON public.code USING btree (label_list_id);


--
-- Name: code_store_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX code_store_id_index ON public.code USING btree (store_id);


--
-- Name: code_store_sort_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX code_store_sort_index ON public.code USING btree (store_id, sort);


--
-- Name: code_user_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX code_user_id_index ON public.code USING btree (user_id);


--
-- Name: dictionary_user_id_title_unique; Type: INDEX; Schema: public; Owner: -
--

CREATE UNIQUE INDEX dictionary_user_id_title_unique ON public.dictionary USING btree (user_id, title) WHERE (deleted_at IS NULL);


--
-- Name: dictionary_value_dictionary_id_title_unique; Type: INDEX; Schema: public; Owner: -
--

CREATE UNIQUE INDEX dictionary_value_dictionary_id_title_unique ON public.dictionary_value USING btree (dictionary_id, title) WHERE (deleted_at IS NULL);


--
-- Name: idx_item_morph; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX idx_item_morph ON public.item USING gin (morph_vector);


--
-- Name: idx_item_search; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX idx_item_search ON public.item USING gin (search_vector);


--
-- Name: idx_item_title_trgm; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX idx_item_title_trgm ON public.item USING gin (title public.gin_trgm_ops);


--
-- Name: idx_store_morph; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX idx_store_morph ON public.store USING gin (morph_vector);


--
-- Name: idx_store_search; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX idx_store_search ON public.store USING gin (search_vector);


--
-- Name: idx_store_title_trgm; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX idx_store_title_trgm ON public.store USING gin (title public.gin_trgm_ops);


--
-- Name: image_m2m_category_category_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX image_m2m_category_category_id_index ON public.image_m2m_category USING btree (category_id);


--
-- Name: image_m2m_category_image_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX image_m2m_category_image_id_index ON public.image_m2m_category USING btree (image_id);


--
-- Name: image_m2m_item_image_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX image_m2m_item_image_id_index ON public.image_m2m_item USING btree (image_id);


--
-- Name: image_m2m_item_item_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX image_m2m_item_item_id_index ON public.image_m2m_item USING btree (item_id);


--
-- Name: image_m2m_store_image_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX image_m2m_store_image_id_index ON public.image_m2m_store USING btree (image_id);


--
-- Name: image_m2m_store_store_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX image_m2m_store_store_id_index ON public.image_m2m_store USING btree (store_id);


--
-- Name: image_m2m_warehouse_image_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX image_m2m_warehouse_image_id_index ON public.image_m2m_warehouse USING btree (image_id);


--
-- Name: image_m2m_warehouse_warehouse_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX image_m2m_warehouse_warehouse_id_index ON public.image_m2m_warehouse USING btree (warehouse_id);


--
-- Name: item_partial_property_property_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX item_partial_property_property_id_index ON public.item_partial_property USING btree (property_id);


--
-- Name: item_partial_remaining_property_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX item_partial_remaining_property_id_index ON public.item_partial_remaining USING btree (property_id);


--
-- Name: item_property_item_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX item_property_item_id_index ON public.item_property USING btree (item_id);


--
-- Name: item_property_property_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX item_property_property_id_index ON public.item_property USING btree (property_id);


--
-- Name: item_property_property_value_float_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX item_property_property_value_float_index ON public.item_property USING btree (property_id, value_float);


--
-- Name: item_property_property_value_int_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX item_property_property_value_int_index ON public.item_property USING btree (property_id, value_int);


--
-- Name: item_user_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX item_user_id_index ON public.item USING btree (user_id);


--
-- Name: label_list_user_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX label_list_user_id_index ON public.label_list USING btree (user_id);


--
-- Name: label_list_user_id_title_unique; Type: INDEX; Schema: public; Owner: -
--

CREATE UNIQUE INDEX label_list_user_id_title_unique ON public.label_list USING btree (user_id, title) WHERE (deleted_at IS NULL);


--
-- Name: label_preset_system_title_unique; Type: INDEX; Schema: public; Owner: -
--

CREATE UNIQUE INDEX label_preset_system_title_unique ON public.label_preset USING btree (title) WHERE is_system;


--
-- Name: label_preset_user_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX label_preset_user_id_index ON public.label_preset USING btree (user_id);


--
-- Name: label_preset_user_id_title_unique; Type: INDEX; Schema: public; Owner: -
--

CREATE UNIQUE INDEX label_preset_user_id_title_unique ON public.label_preset USING btree (user_id, title) WHERE (deleted_at IS NULL);


--
-- Name: property_group_user_id_title_unique; Type: INDEX; Schema: public; Owner: -
--

CREATE UNIQUE INDEX property_group_user_id_title_unique ON public.property_group USING btree (user_id, title) WHERE (deleted_at IS NULL);


--
-- Name: property_user_id_title_unique; Type: INDEX; Schema: public; Owner: -
--

CREATE UNIQUE INDEX property_user_id_title_unique ON public.property USING btree (user_id, title) WHERE (deleted_at IS NULL);


--
-- Name: stock_operation_item_item_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX stock_operation_item_item_index ON public.stock_operation_item USING btree (item_id);


--
-- Name: stock_operation_item_operation_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX stock_operation_item_operation_index ON public.stock_operation_item USING btree (operation_id);


--
-- Name: stock_operation_item_owner_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX stock_operation_item_owner_index ON public.stock_operation_item USING btree (owner_id);


--
-- Name: stock_operation_item_property_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX stock_operation_item_property_id_index ON public.stock_operation_item USING btree (property_id);


--
-- Name: stock_operation_item_source_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX stock_operation_item_source_index ON public.stock_operation_item USING btree (source_row_id);


--
-- Name: stock_operation_reversed_at_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX stock_operation_reversed_at_index ON public.stock_operation USING btree (reversed_at);


--
-- Name: stock_operation_reversed_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX stock_operation_reversed_index ON public.stock_operation USING btree (reversed_operation_id);


--
-- Name: stock_operation_user_created_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX stock_operation_user_created_index ON public.stock_operation USING btree (user_id, created_at);


--
-- Name: store_parent_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX store_parent_id_index ON public.store USING btree (parent_id);


--
-- Name: store_user_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX store_user_id_index ON public.store USING btree (user_id);


--
-- Name: store_warehouse_root_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX store_warehouse_root_id_index ON public.store USING btree (warehouse_root_id);


--
-- Name: unit_user_id_title_short_unique; Type: INDEX; Schema: public; Owner: -
--

CREATE UNIQUE INDEX unit_user_id_title_short_unique ON public.unit USING btree (user_id, title_short) WHERE (deleted_at IS NULL);


--
-- Name: user_token_user_id_index; Type: INDEX; Schema: public; Owner: -
--

CREATE INDEX user_token_user_id_index ON public.user_token USING btree (user_id);


--
-- Name: vendor_user_id_title_unique; Type: INDEX; Schema: public; Owner: -
--

CREATE UNIQUE INDEX vendor_user_id_title_unique ON public.vendor USING btree (user_id, title) WHERE (deleted_at IS NULL);


--
-- Name: access_grant access_grant_owner_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.access_grant
    ADD CONSTRAINT access_grant_owner_id_foreign FOREIGN KEY (owner_id) REFERENCES public."user"(id) ON DELETE CASCADE;


--
-- Name: access_grant access_grant_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.access_grant
    ADD CONSTRAINT access_grant_user_id_foreign FOREIGN KEY (user_id) REFERENCES public."user"(id) ON DELETE CASCADE;


--
-- Name: audit_log audit_log_access_grant_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.audit_log
    ADD CONSTRAINT audit_log_access_grant_id_foreign FOREIGN KEY (access_grant_id) REFERENCES public.access_grant(id) ON DELETE SET NULL;


--
-- Name: audit_log audit_log_actor_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.audit_log
    ADD CONSTRAINT audit_log_actor_id_foreign FOREIGN KEY (actor_id) REFERENCES public."user"(id) ON DELETE SET NULL;


--
-- Name: audit_log audit_log_category_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.audit_log
    ADD CONSTRAINT audit_log_category_id_foreign FOREIGN KEY (category_id) REFERENCES public.category(id) ON DELETE SET NULL;


--
-- Name: audit_log audit_log_dictionary_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.audit_log
    ADD CONSTRAINT audit_log_dictionary_id_foreign FOREIGN KEY (dictionary_id) REFERENCES public.dictionary(id) ON DELETE SET NULL;


--
-- Name: audit_log audit_log_dictionary_value_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.audit_log
    ADD CONSTRAINT audit_log_dictionary_value_id_foreign FOREIGN KEY (dictionary_value_id) REFERENCES public.dictionary_value(id) ON DELETE SET NULL;


--
-- Name: audit_log audit_log_item_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.audit_log
    ADD CONSTRAINT audit_log_item_id_foreign FOREIGN KEY (item_id) REFERENCES public.item(id) ON DELETE SET NULL;


--
-- Name: audit_log audit_log_label_list_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.audit_log
    ADD CONSTRAINT audit_log_label_list_id_foreign FOREIGN KEY (label_list_id) REFERENCES public.label_list(id) ON DELETE SET NULL;


--
-- Name: audit_log audit_log_label_preset_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.audit_log
    ADD CONSTRAINT audit_log_label_preset_id_foreign FOREIGN KEY (label_preset_id) REFERENCES public.label_preset(id) ON DELETE SET NULL;


--
-- Name: audit_log audit_log_owner_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.audit_log
    ADD CONSTRAINT audit_log_owner_id_foreign FOREIGN KEY (owner_id) REFERENCES public."user"(id) ON DELETE SET NULL;


--
-- Name: audit_log audit_log_property_group_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.audit_log
    ADD CONSTRAINT audit_log_property_group_id_foreign FOREIGN KEY (property_group_id) REFERENCES public.property_group(id) ON DELETE SET NULL;


--
-- Name: audit_log audit_log_property_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.audit_log
    ADD CONSTRAINT audit_log_property_id_foreign FOREIGN KEY (property_id) REFERENCES public.property(id) ON DELETE SET NULL;


--
-- Name: audit_log audit_log_store_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.audit_log
    ADD CONSTRAINT audit_log_store_id_foreign FOREIGN KEY (store_id) REFERENCES public.store(id) ON DELETE SET NULL;


--
-- Name: audit_log audit_log_target_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.audit_log
    ADD CONSTRAINT audit_log_target_user_id_foreign FOREIGN KEY (target_user_id) REFERENCES public."user"(id) ON DELETE SET NULL;


--
-- Name: audit_log audit_log_unit_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.audit_log
    ADD CONSTRAINT audit_log_unit_id_foreign FOREIGN KEY (unit_id) REFERENCES public.unit(id) ON DELETE SET NULL;


--
-- Name: audit_log audit_log_vendor_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.audit_log
    ADD CONSTRAINT audit_log_vendor_id_foreign FOREIGN KEY (vendor_id) REFERENCES public.vendor(id) ON DELETE SET NULL;


--
-- Name: audit_log audit_log_warehouse_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.audit_log
    ADD CONSTRAINT audit_log_warehouse_id_foreign FOREIGN KEY (warehouse_id) REFERENCES public.warehouse(id) ON DELETE SET NULL;


--
-- Name: category category_parent_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.category
    ADD CONSTRAINT category_parent_id_foreign FOREIGN KEY (parent_id) REFERENCES public.category(id) ON UPDATE CASCADE ON DELETE CASCADE;


--
-- Name: category category_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.category
    ADD CONSTRAINT category_user_id_foreign FOREIGN KEY (user_id) REFERENCES public."user"(id) ON UPDATE CASCADE ON DELETE CASCADE;


--
-- Name: code code_item_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.code
    ADD CONSTRAINT code_item_id_foreign FOREIGN KEY (item_id) REFERENCES public.item(id) ON UPDATE CASCADE ON DELETE CASCADE;


--
-- Name: code code_label_list_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.code
    ADD CONSTRAINT code_label_list_id_foreign FOREIGN KEY (label_list_id) REFERENCES public.label_list(id) ON DELETE SET NULL;


--
-- Name: code code_store_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.code
    ADD CONSTRAINT code_store_id_foreign FOREIGN KEY (store_id) REFERENCES public.store(id) ON UPDATE CASCADE ON DELETE CASCADE;


--
-- Name: code code_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.code
    ADD CONSTRAINT code_user_id_foreign FOREIGN KEY (user_id) REFERENCES public."user"(id) ON UPDATE CASCADE ON DELETE SET NULL;


--
-- Name: dictionary dictionary_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.dictionary
    ADD CONSTRAINT dictionary_user_id_foreign FOREIGN KEY (user_id) REFERENCES public."user"(id) ON UPDATE CASCADE ON DELETE CASCADE;


--
-- Name: dictionary_value dictionary_value_dictionary_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.dictionary_value
    ADD CONSTRAINT dictionary_value_dictionary_id_foreign FOREIGN KEY (dictionary_id) REFERENCES public.dictionary(id) ON UPDATE CASCADE ON DELETE CASCADE;


--
-- Name: image_m2m_category image_m2m_category_category_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.image_m2m_category
    ADD CONSTRAINT image_m2m_category_category_id_foreign FOREIGN KEY (category_id) REFERENCES public.category(id) ON UPDATE CASCADE ON DELETE CASCADE;


--
-- Name: image_m2m_category image_m2m_category_image_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.image_m2m_category
    ADD CONSTRAINT image_m2m_category_image_id_foreign FOREIGN KEY (image_id) REFERENCES public.image(id) ON UPDATE CASCADE ON DELETE CASCADE;


--
-- Name: image_m2m_item image_m2m_item_image_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.image_m2m_item
    ADD CONSTRAINT image_m2m_item_image_id_foreign FOREIGN KEY (image_id) REFERENCES public.image(id) ON UPDATE CASCADE ON DELETE CASCADE;


--
-- Name: image_m2m_item image_m2m_item_item_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.image_m2m_item
    ADD CONSTRAINT image_m2m_item_item_id_foreign FOREIGN KEY (item_id) REFERENCES public.item(id) ON UPDATE CASCADE ON DELETE CASCADE;


--
-- Name: image_m2m_label_preset image_m2m_label_preset_image_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.image_m2m_label_preset
    ADD CONSTRAINT image_m2m_label_preset_image_id_foreign FOREIGN KEY (image_id) REFERENCES public.image(id) ON UPDATE CASCADE ON DELETE CASCADE;


--
-- Name: image_m2m_label_preset image_m2m_label_preset_label_preset_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.image_m2m_label_preset
    ADD CONSTRAINT image_m2m_label_preset_label_preset_id_foreign FOREIGN KEY (label_preset_id) REFERENCES public.label_preset(id) ON UPDATE CASCADE ON DELETE CASCADE;


--
-- Name: image_m2m_store image_m2m_store_image_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.image_m2m_store
    ADD CONSTRAINT image_m2m_store_image_id_foreign FOREIGN KEY (image_id) REFERENCES public.image(id) ON UPDATE CASCADE ON DELETE CASCADE;


--
-- Name: image_m2m_store image_m2m_store_store_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.image_m2m_store
    ADD CONSTRAINT image_m2m_store_store_id_foreign FOREIGN KEY (store_id) REFERENCES public.store(id) ON UPDATE CASCADE ON DELETE CASCADE;


--
-- Name: image_m2m_warehouse image_m2m_warehouse_image_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.image_m2m_warehouse
    ADD CONSTRAINT image_m2m_warehouse_image_id_foreign FOREIGN KEY (image_id) REFERENCES public.image(id) ON UPDATE CASCADE ON DELETE CASCADE;


--
-- Name: image_m2m_warehouse image_m2m_warehouse_warehouse_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.image_m2m_warehouse
    ADD CONSTRAINT image_m2m_warehouse_warehouse_id_foreign FOREIGN KEY (warehouse_id) REFERENCES public.warehouse(id) ON UPDATE CASCADE ON DELETE CASCADE;


--
-- Name: item item_category_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.item
    ADD CONSTRAINT item_category_id_foreign FOREIGN KEY (category_id) REFERENCES public.category(id) ON UPDATE CASCADE ON DELETE SET NULL;


--
-- Name: item_partial_property item_partial_property_item_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.item_partial_property
    ADD CONSTRAINT item_partial_property_item_id_foreign FOREIGN KEY (item_id) REFERENCES public.item(id) ON UPDATE CASCADE ON DELETE CASCADE;


--
-- Name: item_partial_property item_partial_property_property_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.item_partial_property
    ADD CONSTRAINT item_partial_property_property_id_foreign FOREIGN KEY (property_id) REFERENCES public.property(id) ON UPDATE CASCADE ON DELETE CASCADE;


--
-- Name: item_partial_remaining item_partial_remaining_item_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.item_partial_remaining
    ADD CONSTRAINT item_partial_remaining_item_id_foreign FOREIGN KEY (item_id) REFERENCES public.item(id) ON UPDATE CASCADE ON DELETE CASCADE;


--
-- Name: item_partial_remaining item_partial_remaining_property_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.item_partial_remaining
    ADD CONSTRAINT item_partial_remaining_property_id_foreign FOREIGN KEY (property_id) REFERENCES public.property(id) ON UPDATE CASCADE ON DELETE CASCADE;


--
-- Name: item_property item_property_dictionary_value_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.item_property
    ADD CONSTRAINT item_property_dictionary_value_id_foreign FOREIGN KEY (dictionary_value_id) REFERENCES public.dictionary_value(id) ON UPDATE CASCADE ON DELETE CASCADE;


--
-- Name: item_property item_property_item_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.item_property
    ADD CONSTRAINT item_property_item_id_foreign FOREIGN KEY (item_id) REFERENCES public.item(id) ON UPDATE CASCADE ON DELETE CASCADE;


--
-- Name: item_property item_property_property_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.item_property
    ADD CONSTRAINT item_property_property_id_foreign FOREIGN KEY (property_id) REFERENCES public.property(id) ON UPDATE CASCADE ON DELETE CASCADE;


--
-- Name: item item_store_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.item
    ADD CONSTRAINT item_store_id_foreign FOREIGN KEY (store_id) REFERENCES public.store(id) ON UPDATE CASCADE ON DELETE SET NULL;


--
-- Name: item item_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.item
    ADD CONSTRAINT item_user_id_foreign FOREIGN KEY (user_id) REFERENCES public."user"(id) ON UPDATE CASCADE ON DELETE SET NULL;


--
-- Name: item item_vendor_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.item
    ADD CONSTRAINT item_vendor_id_foreign FOREIGN KEY (vendor_id) REFERENCES public.vendor(id) ON UPDATE CASCADE ON DELETE SET NULL;


--
-- Name: label_list label_list_label_preset_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.label_list
    ADD CONSTRAINT label_list_label_preset_id_foreign FOREIGN KEY (label_preset_id) REFERENCES public.label_preset(id) ON UPDATE CASCADE ON DELETE SET NULL;


--
-- Name: label_list_m2m_item label_list_m2m_item_item_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.label_list_m2m_item
    ADD CONSTRAINT label_list_m2m_item_item_id_foreign FOREIGN KEY (item_id) REFERENCES public.item(id) ON DELETE CASCADE;


--
-- Name: label_list_m2m_item label_list_m2m_item_label_list_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.label_list_m2m_item
    ADD CONSTRAINT label_list_m2m_item_label_list_id_foreign FOREIGN KEY (label_list_id) REFERENCES public.label_list(id) ON DELETE CASCADE;


--
-- Name: label_list_m2m_store label_list_m2m_store_label_list_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.label_list_m2m_store
    ADD CONSTRAINT label_list_m2m_store_label_list_id_foreign FOREIGN KEY (label_list_id) REFERENCES public.label_list(id) ON DELETE CASCADE;


--
-- Name: label_list_m2m_store label_list_m2m_store_store_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.label_list_m2m_store
    ADD CONSTRAINT label_list_m2m_store_store_id_foreign FOREIGN KEY (store_id) REFERENCES public.store(id) ON DELETE CASCADE;


--
-- Name: label_list label_list_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.label_list
    ADD CONSTRAINT label_list_user_id_foreign FOREIGN KEY (user_id) REFERENCES public."user"(id) ON UPDATE CASCADE ON DELETE SET NULL;


--
-- Name: label_preset label_preset_font_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.label_preset
    ADD CONSTRAINT label_preset_font_id_foreign FOREIGN KEY (font_id) REFERENCES public.font(id) ON DELETE SET NULL;


--
-- Name: label_preset label_preset_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.label_preset
    ADD CONSTRAINT label_preset_user_id_foreign FOREIGN KEY (user_id) REFERENCES public."user"(id) ON UPDATE CASCADE ON DELETE SET NULL;


--
-- Name: option option_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.option
    ADD CONSTRAINT option_user_id_foreign FOREIGN KEY (user_id) REFERENCES public."user"(id) ON UPDATE CASCADE ON DELETE CASCADE;


--
-- Name: property property_dictionary_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.property
    ADD CONSTRAINT property_dictionary_id_foreign FOREIGN KEY (dictionary_id) REFERENCES public.dictionary(id) ON UPDATE CASCADE ON DELETE SET NULL;


--
-- Name: property property_group_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.property
    ADD CONSTRAINT property_group_id_foreign FOREIGN KEY (group_id) REFERENCES public.property_group(id) ON UPDATE CASCADE ON DELETE SET NULL;


--
-- Name: property_group property_group_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.property_group
    ADD CONSTRAINT property_group_user_id_foreign FOREIGN KEY (user_id) REFERENCES public."user"(id) ON UPDATE CASCADE ON DELETE CASCADE;


--
-- Name: property property_unit_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.property
    ADD CONSTRAINT property_unit_id_foreign FOREIGN KEY (unit_id) REFERENCES public.unit(id) ON UPDATE CASCADE ON DELETE SET NULL;


--
-- Name: property property_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.property
    ADD CONSTRAINT property_user_id_foreign FOREIGN KEY (user_id) REFERENCES public."user"(id) ON UPDATE CASCADE ON DELETE CASCADE;


--
-- Name: stock_operation_item stock_operation_item_item_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.stock_operation_item
    ADD CONSTRAINT stock_operation_item_item_id_foreign FOREIGN KEY (item_id) REFERENCES public.item(id) ON UPDATE CASCADE ON DELETE SET NULL;


--
-- Name: stock_operation_item stock_operation_item_operation_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.stock_operation_item
    ADD CONSTRAINT stock_operation_item_operation_id_foreign FOREIGN KEY (operation_id) REFERENCES public.stock_operation(id) ON UPDATE CASCADE ON DELETE CASCADE;


--
-- Name: stock_operation_item stock_operation_item_owner_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.stock_operation_item
    ADD CONSTRAINT stock_operation_item_owner_id_foreign FOREIGN KEY (owner_id) REFERENCES public."user"(id) ON UPDATE CASCADE ON DELETE SET NULL;


--
-- Name: stock_operation_item stock_operation_item_property_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.stock_operation_item
    ADD CONSTRAINT stock_operation_item_property_id_foreign FOREIGN KEY (property_id) REFERENCES public.property(id) ON UPDATE CASCADE ON DELETE SET NULL;


--
-- Name: stock_operation_item stock_operation_item_released_code_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.stock_operation_item
    ADD CONSTRAINT stock_operation_item_released_code_id_foreign FOREIGN KEY (released_code_id) REFERENCES public.code(id) ON DELETE SET NULL;


--
-- Name: stock_operation_item stock_operation_item_source_row_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.stock_operation_item
    ADD CONSTRAINT stock_operation_item_source_row_id_foreign FOREIGN KEY (source_row_id) REFERENCES public.stock_operation_item(id) ON UPDATE CASCADE ON DELETE SET NULL;


--
-- Name: stock_operation stock_operation_reversed_operation_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.stock_operation
    ADD CONSTRAINT stock_operation_reversed_operation_id_foreign FOREIGN KEY (reversed_operation_id) REFERENCES public.stock_operation(id) ON UPDATE CASCADE ON DELETE SET NULL;


--
-- Name: stock_operation stock_operation_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.stock_operation
    ADD CONSTRAINT stock_operation_user_id_foreign FOREIGN KEY (user_id) REFERENCES public."user"(id) ON UPDATE CASCADE ON DELETE SET NULL;


--
-- Name: store store_parent_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.store
    ADD CONSTRAINT store_parent_id_foreign FOREIGN KEY (parent_id) REFERENCES public.store(id) ON UPDATE CASCADE ON DELETE CASCADE;


--
-- Name: store store_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.store
    ADD CONSTRAINT store_user_id_foreign FOREIGN KEY (user_id) REFERENCES public."user"(id) ON UPDATE CASCADE ON DELETE SET NULL;


--
-- Name: store store_warehouse_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.store
    ADD CONSTRAINT store_warehouse_id_foreign FOREIGN KEY (warehouse_id) REFERENCES public.warehouse(id) ON DELETE SET NULL;


--
-- Name: unit unit_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.unit
    ADD CONSTRAINT unit_user_id_foreign FOREIGN KEY (user_id) REFERENCES public."user"(id) ON UPDATE CASCADE ON DELETE CASCADE;


--
-- Name: user user_avatar_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public."user"
    ADD CONSTRAINT user_avatar_id_foreign FOREIGN KEY (avatar_id) REFERENCES public.image(id) ON UPDATE CASCADE ON DELETE SET NULL;


--
-- Name: user_token user_token_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.user_token
    ADD CONSTRAINT user_token_user_id_foreign FOREIGN KEY (user_id) REFERENCES public."user"(id) ON UPDATE CASCADE ON DELETE CASCADE;


--
-- Name: vendor vendor_logo_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.vendor
    ADD CONSTRAINT vendor_logo_id_foreign FOREIGN KEY (logo_id) REFERENCES public.image(id) ON UPDATE CASCADE ON DELETE SET NULL;


--
-- Name: vendor vendor_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.vendor
    ADD CONSTRAINT vendor_user_id_foreign FOREIGN KEY (user_id) REFERENCES public."user"(id) ON UPDATE CASCADE ON DELETE CASCADE;


--
-- Name: warehouse warehouse_user_id_foreign; Type: FK CONSTRAINT; Schema: public; Owner: -
--

ALTER TABLE ONLY public.warehouse
    ADD CONSTRAINT warehouse_user_id_foreign FOREIGN KEY (user_id) REFERENCES public."user"(id) ON UPDATE CASCADE ON DELETE SET NULL;


--
-- PostgreSQL database dump complete
--

SET LOCAL search_path = public, pg_catalog;

-- Deterministic system catalog, shared with the SQLite migration.
INSERT INTO font(name,key) VALUES ('Courier','courier'),('Courier Bold','courierb'),('Courier Bold Italic','courierbi'),('Courier Italic','courieri'),('Helvetica','helvetica'),('Helvetica Bold','helveticab'),('Helvetica Bold Italic','helveticabi'),('Helvetica Italic','helveticai'),('Symbol','symbol'),('Times','times'),('Times Bold','timesb'),('Times Bold Italic','timesbi'),('Times Italic','timesi'),('Zapf Dingbats','zapfdingbats'),('CID0 CS','cid0cs'),('CID0 CT','cid0ct'),('CID0 JP','cid0jp'),('CID0 KR','cid0kr'),('PDFA Courier','pdfacourier'),('PDFA Courier Bold','pdfacourierb'),('PDFA Courier Bold Italic','pdfacourierbi'),('PDFA Courier Italic','pdfacourieri'),('PDFA Helvetica','pdfahelvetica'),('PDFA Helvetica Bold','pdfahelveticab'),('PDFA Helvetica Bold Italic','pdfahelveticabi'),('PDFA Helvetica Italic','pdfahelveticai'),('PDFA Symbol','pdfasymbol'),('PDFA Times','pdfatimes'),('PDFA Times Bold','pdfatimesb'),('PDFA Times Bold Italic','pdfatimesbi'),('PDFA Times Italic','pdfatimesi'),('PDFA Zapf Dingbats','pdfazapfdingbats'),('DejaVu Math TeX Gyre','dejavumathtexgyre'),('DejaVu Sans','dejavusans'),('DejaVu Sans Bold','dejavusansb'),('DejaVu Sans Bold Italic','dejavusansbi'),('DejaVu Sans Condensed','dejavusanscondensed'),('DejaVu Sans Condensed Bold','dejavusanscondensedb'),('DejaVu Sans Condensed Bold Italic','dejavusanscondensedbi'),('DejaVu Sans Condensed Italic','dejavusanscondensedi'),('DejaVu Sans Extra Light','dejavusansextralight'),('DejaVu Sans Italic','dejavusansi'),('DejaVu Sans Mono','dejavusansmono'),('DejaVu Sans Mono Bold','dejavusansmonob'),('DejaVu Sans Mono Bold Italic','dejavusansmonobi'),('DejaVu Sans Mono Italic','dejavusansmonoi'),('DejaVu Serif','dejavuserif'),('DejaVu Serif Bold','dejavuserifb'),('DejaVu Serif Bold Italic','dejavuserifbi'),('DejaVu Serif Condensed','dejavuserifcondensed'),('DejaVu Serif Condensed Bold','dejavuserifcondensedb'),('DejaVu Serif Condensed Bold Italic','dejavuserifcondensedbi'),('DejaVu Serif Condensed Italic','dejavuserifcondensedi'),('DejaVu Serif Italic','dejavuserifi'),('Free Mono','freemono'),('Free Mono Bold','freemonob'),('Free Mono Bold Italic','freemonobi'),('Free Mono Italic','freemonoi'),('Free Sans','freesans'),('Free Sans Bold','freesansb'),('Free Sans Bold Italic','freesansbi'),('Free Sans Italic','freesansi'),('Free Serif','freeserif'),('Free Serif Bold','freeserifb'),('Free Serif Bold Italic','freeserifbi'),('Free Serif Italic','freeserifi'),('Roboto','roboto'),('Roboto Bold','robotob'),('Roboto Condensed Bold','robotocondensedb'),('Ubuntu','ubuntu'),('Ubuntu Bold','ubuntub'),('Unifont','unifont'),('Unifont CSUR','unifont_csur'),('Unifont JP','unifont_jp'),('Unifont T','unifont_t'),('Unifont Upper','unifont_upper') ON CONFLICT(key) DO NOTHING;
INSERT INTO label_preset(title,is_system,cell_width,cell_height,cell_pad_top,cell_pad_right,cell_pad_bottom,cell_pad_left,barcode_text_gap,barcode_size,show_text,font_id) VALUES('Мини-этикетки 16×16 (без текста)',true,16,16,3,3,3,3,0,10,false,(SELECT id FROM font WHERE key='dejavusanscondensedb'));
INSERT INTO thumbnail(key,width,height,crop,format) VALUES ('22x22_cover',22,22,'cover','avif'),('28x28_cover',28,28,'cover','avif'),('33x33_cover',33,33,'cover','avif'),('38x38_cover',38,38,'cover','avif'),('42x42_cover',42,42,'cover','avif'),('44x44_cover',44,44,'cover','avif'),('48x48_cover',48,48,'cover','avif'),('56x56_cover',56,56,'cover','avif'),('57x57_cover',57,57,'cover','avif'),('70x70_cover',70,70,'cover','avif'),('76x76_cover',76,76,'cover','avif'),('84x84_cover',84,84,'cover','avif'),('96x96_cover',96,96,'cover','avif'),('105x105_cover',105,105,'cover','avif'),('112x112_cover',112,112,'cover','avif'),('120x120_cover',120,120,'cover','avif'),('126x126_cover',126,126,'cover','avif'),('140x140_cover',140,140,'cover','avif'),('168x168_cover',168,168,'cover','avif'),('180x180_cover',180,180,'cover','avif'),('200x200_cover',200,200,'cover','avif'),('240x240_cover',240,240,'cover','avif'),('300x300_cover',300,300,'cover','avif'),('400x400_cover',400,400,'cover','avif'),('38x38_contain',38,38,'contain','avif'),('57x57_contain',57,57,'contain','avif'),('76x76_contain',76,76,'contain','avif'),('80x80_contain',80,80,'contain','avif'),('120x120_contain',120,120,'contain','avif'),('160x160_contain',160,160,'contain','avif'),('180x180_contain',180,180,'contain','avif'),('240x240_contain',240,240,'contain','avif'),('800x800_contain',800,800,'contain','avif'),('1200x1200_contain',1200,1200,'contain','avif'),('1600x1600_contain',1600,1600,'contain','avif');
