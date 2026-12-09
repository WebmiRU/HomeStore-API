// Package backup provides versioned, single-file logical backups.
package backup

import (
	"archive/zip"
	"compress/flate"
	"context"
	"crypto/rand"
	"crypto/sha256"
	"database/sql"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"path"
	"regexp"
	"strconv"
	"strings"
	"time"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/appconfig"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/media"
)

const MaxArchive int64 = 4 << 30
const maxTable int64 = 64 << 20
const maxJSON int64 = 256 << 20
const maxEntries = 100000
const Format = "homestore-backup-v1"

var identifier = regexp.MustCompile("^[a-z_][a-z0-9_]*$")
var tables = []string{"image", "user", "unit", "property_group", "dictionary", "dictionary_value", "warehouse", "category", "vendor", "store", "property", "item", "font", "label_preset", "label_list", "code", "option", "access_grant", "item_property", "item_partial_property", "item_partial_remaining", "image_m2m_warehouse", "image_m2m_category", "image_m2m_store", "image_m2m_item", "image_m2m_label_preset", "label_list_m2m_item", "label_list_m2m_store", "stock_operation", "stock_operation_item", "thumbnail", "user_token", "audit_log", "file"}
var ignored = map[string]bool{"homestore_go_migrations": true, "migrations": true, "users": true, "password_reset_tokens": true, "sessions": true, "cache": true, "cache_locks": true, "jobs": true, "job_batches": true, "failed_jobs": true}

type Options struct {
	IncludeImages        bool `json:"include_images"`
	IncludeConfig        bool `json:"include_config"`
	IncludeDBCredentials bool `json:"include_db_credentials"`
	IncludeS3Credentials bool `json:"include_s3_credentials"`
}
type Manifest struct {
	Format     string           `json:"format"`
	Dialect    string           `json:"dialect"`
	Created    time.Time        `json:"created"`
	Options    Options          `json:"options"`
	Tables     []string         `json:"tables"`
	Sequences  map[string]int64 `json:"sequences"`
	ImageCount int              `json:"image_count"`
}
type Table struct {
	Columns []string    `json:"columns"`
	Rows    [][]*string `json:"rows"`
}
type col struct{ Name, Kind string }
type queryer interface {
	QueryContext(context.Context, string, ...any) (*sql.Rows, error)
	QueryRowContext(context.Context, string, ...any) *sql.Row
}
type dbtx interface {
	queryer
	ExecContext(context.Context, string, ...any) (sql.Result, error)
}

func qi(s string) string { return "\"" + strings.ReplaceAll(s, "\"", "\"\"") + "\"" }
func tableName(driver, t string) string {
	if driver == "postgres" {
		return "public." + qi(t)
	}
	return qi(t)
}
func schema(ctx context.Context, q queryer, driver string) ([]string, error) {
	var stmt string
	switch driver {
	case "sqlite":
		stmt = "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'"
	case "postgres":
		stmt = "SELECT table_name FROM information_schema.tables WHERE table_schema='public' AND table_type='BASE TABLE'"
	default:
		return nil, errors.New("unsupported backup dialect")
	}
	rows, e := q.QueryContext(ctx, stmt)
	if e != nil {
		return nil, e
	}
	defer rows.Close()
	found := map[string]bool{}
	known := map[string]bool{}
	for _, t := range tables {
		known[t] = true
	}
	for rows.Next() {
		var t string
		if e = rows.Scan(&t); e != nil {
			return nil, e
		}
		if ignored[t] {
			continue
		}
		if !known[t] {
			return nil, fmt.Errorf("unknown application table %q: backup refused to avoid data loss", t)
		}
		found[t] = true
	}
	if e = rows.Err(); e != nil {
		return nil, e
	}
	if !found["user"] || !found["item"] || !found["store"] || !found["image"] || !found["user_token"] {
		return nil, errors.New("incomplete application schema")
	}
	out := []string{}
	for _, t := range tables {
		if found[t] {
			out = append(out, t)
		}
	}
	return out, nil
}
func columns(ctx context.Context, q queryer, driver, t string) ([]col, error) {
	var rows *sql.Rows
	var e error
	if driver == "sqlite" {
		rows, e = q.QueryContext(ctx, "SELECT name,type FROM pragma_table_xinfo(?) WHERE hidden=0 ORDER BY cid", t)
	} else {
		rows, e = q.QueryContext(ctx, "SELECT a.attname,pg_catalog.format_type(a.atttypid,a.atttypmod) FROM pg_catalog.pg_attribute a JOIN pg_catalog.pg_class c ON c.oid=a.attrelid JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname='public' AND c.relname=$1 AND a.attnum>0 AND NOT a.attisdropped AND a.attgenerated='' ORDER BY a.attnum", t)
	}
	if e != nil {
		return nil, e
	}
	defer rows.Close()
	out := []col{}
	for rows.Next() {
		var c col
		if e = rows.Scan(&c.Name, &c.Kind); e != nil {
			return nil, e
		}
		if !identifier.MatchString(c.Name) {
			return nil, errors.New("unsupported database column")
		}
		out = append(out, c)
	}
	if e = rows.Err(); e != nil {
		return nil, e
	}
	if len(out) == 0 {
		return nil, errors.New("missing table columns")
	}
	return out, nil
}
func toString(v any) (*string, error) {
	if v == nil {
		return nil, nil
	}
	var s string
	switch x := v.(type) {
	case string:
		s = x
	case []byte:
		s = string(x)
	case int64:
		s = strconv.FormatInt(x, 10)
	case float64:
		s = strconv.FormatFloat(x, 'g', -1, 64)
	case bool:
		s = strconv.FormatBool(x)
	case time.Time:
		s = x.UTC().Format("2006-01-02 15:04:05.999999999")
	default:
		return nil, fmt.Errorf("unsupported backup value type %T", v)
	}
	return &s, nil
}
func readTable(ctx context.Context, q queryer, driver, t string) (Table, error) {
	cols, e := columns(ctx, q, driver, t)
	if e != nil {
		return Table{}, e
	}
	out := Table{Rows: [][]*string{}}
	sel := []string{}
	for _, c := range cols {
		out.Columns = append(out.Columns, c.Name)
		s := qi(c.Name)
		if driver == "postgres" {
			s = "CAST(" + s + " AS text)"
		}
		sel = append(sel, s)
	}
	rows, e := q.QueryContext(ctx, "SELECT "+strings.Join(sel, ",")+" FROM "+tableName(driver, t)+" ORDER BY id")
	if e != nil {
		return out, e
	}
	defer rows.Close()
	var total int64
	for rows.Next() {
		v := make([]any, len(cols))
		p := make([]any, len(cols))
		for i := range v {
			p[i] = &v[i]
		}
		if e = rows.Scan(p...); e != nil {
			return out, e
		}
		r := make([]*string, len(cols))
		for i, x := range v {
			r[i], e = toString(x)
			if e != nil {
				return out, e
			}
			if r[i] != nil {
				total += int64(len(*r[i])) + 16
			} else {
				total += 8
			}
		}
		if total > maxTable {
			return out, errors.New("backup table exceeds size limit")
		}
		if t == "user_token" {
			if e = revoke(out.Columns, r); e != nil {
				return out, e
			}
		}
		out.Rows = append(out.Rows, r)
	}
	return out, rows.Err()
}
func index(cols []string, name string) int {
	for i, c := range cols {
		if c == name {
			return i
		}
	}
	return -1
}
func revoke(cols []string, row []*string) error {
	ti, ri := index(cols, "token"), index(cols, "revoked_at")
	if ti < 0 || ri < 0 {
		return errors.New("invalid token schema")
	}
	b := make([]byte, 64)
	if _, e := rand.Read(b); e != nil {
		return e
	}
	s := hex.EncodeToString(b)
	row[ti] = &s
	if row[ri] == nil {
		v := time.Now().UTC().Format("2006-01-02 15:04:05")
		row[ri] = &v
	}
	return nil
}
func sequence(ctx context.Context, q queryer, driver, t string) (int64, error) {
	var v sql.NullInt64
	if driver == "sqlite" {
		e := q.QueryRowContext(ctx, "SELECT seq FROM sqlite_sequence WHERE name=?", t).Scan(&v)
		if errors.Is(e, sql.ErrNoRows) {
			return 0, nil
		}
		return v.Int64, e
	}
	e := q.QueryRowContext(ctx, "SELECT pg_sequence_last_value(pg_get_serial_sequence($1,'id')::regclass)", tableName(driver, t)).Scan(&v)
	return v.Int64, e
}
func writeJSON(z *zip.Writer, name string, v any) error {
	w, e := z.Create(name)
	if e != nil {
		return e
	}
	return json.NewEncoder(w).Encode(v)
}
func originalKeys(t Table) (map[string]string, error) {
	pi, hi := index(t.Columns, "path"), index(t.Columns, "sha256")
	if pi < 0 || hi < 0 {
		return nil, errors.New("image schema incomplete")
	}
	keys := map[string]string{}
	for _, r := range t.Rows {
		if len(r) != len(t.Columns) {
			return nil, errors.New("invalid image row")
		}
		if r[pi] == nil || *r[pi] == "" {
			continue
		}
		p := *r[pi]
		if !strings.HasPrefix(p, "images/src/") || !media.ValidPath(p) || r[hi] == nil || len(*r[hi]) != 64 || !strings.HasPrefix(path.Base(p), *r[hi]+".") {
			return nil, errors.New("invalid original image metadata")
		}
		keys[p] = *r[hi]
	}
	return keys, nil
}
func checkHash(b []byte, want string) bool {
	h := sha256.Sum256(b)
	return hex.EncodeToString(h[:]) == want
}
func Create(ctx context.Context, db *sql.DB, driver string, blobs media.Blobs, cfg appconfig.Config, opt Options, out io.Writer) (Manifest, error) {
	m := Manifest{Format: Format, Dialect: driver, Created: time.Now().UTC(), Options: opt, Sequences: map[string]int64{}}
	if !opt.IncludeConfig {
		m.Options.IncludeDBCredentials = false
		m.Options.IncludeS3Credentials = false
	}
	txOpts := &sql.TxOptions{ReadOnly: true}
	if driver == "postgres" {
		txOpts.Isolation = sql.LevelRepeatableRead
	}
	tx, e := db.BeginTx(ctx, txOpts)
	if e != nil {
		return m, e
	}
	defer tx.Rollback()
	m.Tables, e = schema(ctx, tx, driver)
	if e != nil {
		return m, e
	}
	z := zip.NewWriter(out)
	z.RegisterCompressor(zip.Deflate, func(w io.Writer) (io.WriteCloser, error) { return flate.NewWriter(w, flate.BestCompression) })
	var keys map[string]string
	for _, t := range m.Tables {
		v, e := readTable(ctx, tx, driver, t)
		if e != nil {
			return m, fmt.Errorf("backup table %s: %w", t, e)
		}
		if t == "image" && opt.IncludeImages {
			keys, e = originalKeys(v)
			if e != nil {
				return m, e
			}
		}
		m.Sequences[t], e = sequence(ctx, tx, driver, t)
		if e != nil {
			return m, e
		}
		if e = writeJSON(z, "data/"+t+".json", v); e != nil {
			return m, e
		}
	}
	if opt.IncludeImages {
		if blobs == nil {
			return m, errors.New("image storage unavailable")
		}
		for k, hash := range keys {
			b, e := blobs.Get(ctx, k)
			if e != nil {
				return m, errors.New("original image missing or unreadable; use backup without images or repair storage")
			}
			if !checkHash(b, hash) {
				return m, errors.New("image checksum mismatch")
			}
			w, e := z.Create(k)
			if e != nil {
				return m, e
			}
			if _, e = w.Write(b); e != nil {
				return m, e
			}
			m.ImageCount++
		}
	}
	if opt.IncludeConfig {
		if e = writeJSON(z, "config.json", cfg.ForBackup(opt.IncludeDBCredentials, opt.IncludeS3Credentials)); e != nil {
			return m, e
		}
	}
	if e = writeJSON(z, "manifest.json", m); e != nil {
		return m, e
	}
	if e = z.Close(); e != nil {
		return m, e
	}
	return m, tx.Commit()
}

type Archive struct {
	Manifest Manifest
	Config   *appconfig.Config
	Data     map[string]Table
	files    map[string]*zip.File
	keys     map[string]string
}

func readJSON(f *zip.File, max int64, v any) error {
	if f == nil || f.UncompressedSize64 > uint64(max) {
		return errors.New("missing or oversized archive entry")
	}
	r, e := f.Open()
	if e != nil {
		return e
	}
	defer r.Close()
	d := json.NewDecoder(io.LimitReader(r, max+1))
	d.DisallowUnknownFields()
	if e = d.Decode(v); e != nil {
		return errors.New("invalid backup JSON")
	}
	var extra any
	if e = d.Decode(&extra); e != io.EOF {
		return errors.New("trailing or corrupt backup JSON")
	}
	return nil
}
func Open(reader io.ReaderAt, size int64) (*Archive, error) {
	if size <= 0 || size > MaxArchive {
		return nil, errors.New("invalid archive size")
	}
	z, e := zip.NewReader(reader, size)
	if e != nil {
		return nil, e
	}
	if len(z.File) > maxEntries {
		return nil, errors.New("too many backup entries")
	}
	a := &Archive{files: map[string]*zip.File{}, Data: map[string]Table{}}
	var total, jsonTotal uint64
	for _, f := range z.File {
		if a.files[f.Name] != nil || f.FileInfo().IsDir() || f.Mode()&os.ModeSymlink != 0 {
			return nil, errors.New("duplicate or invalid archive entry")
		}
		if f.UncompressedSize64 > uint64(MaxArchive) || total > uint64(MaxArchive)-f.UncompressedSize64 {
			return nil, errors.New("expanded backup too large")
		}
		total += f.UncompressedSize64
		if strings.HasSuffix(f.Name, ".json") {
			jsonTotal += f.UncompressedSize64
			if jsonTotal > uint64(maxJSON) {
				return nil, errors.New("backup JSON exceeds memory safety limit")
			}
		}
		a.files[f.Name] = f
	}
	if e = readJSON(a.files["manifest.json"], 1<<20, &a.Manifest); e != nil {
		return nil, e
	}
	m := a.Manifest
	if m.Format != Format || (m.Dialect != "sqlite" && m.Dialect != "postgres") || len(m.Tables) > len(tables) {
		return nil, errors.New("unsupported backup format")
	}
	known := map[string]bool{}
	for _, t := range tables {
		known[t] = true
	}
	expected := map[string]bool{"manifest.json": true}
	seen := map[string]bool{}
	for _, t := range m.Tables {
		if !known[t] || seen[t] {
			return nil, errors.New("unknown or duplicate backup table")
		}
		seen[t] = true
		n := "data/" + t + ".json"
		expected[n] = true
		var v Table
		if e = readJSON(a.files[n], maxTable, &v); e != nil {
			return nil, fmt.Errorf("invalid table %s: %w", t, e)
		}
		if len(v.Columns) == 0 || index(v.Columns, "id") < 0 {
			return nil, errors.New("missing table identifiers")
		}
		names := map[string]bool{}
		for _, c := range v.Columns {
			if !identifier.MatchString(c) || names[c] {
				return nil, errors.New("invalid archive column")
			}
			names[c] = true
		}
		for _, row := range v.Rows {
			if len(row) != len(v.Columns) {
				return nil, errors.New("invalid archive row")
			}
		}
		a.Data[t] = v
	}
	for _, t := range []string{"user", "item", "store", "image", "user_token"} {
		if !seen[t] {
			return nil, errors.New("incomplete backup")
		}
	}
	for t, n := range m.Sequences {
		if !seen[t] || n < 0 || n == int64(^uint64(0)>>1) {
			return nil, errors.New("invalid sequence metadata")
		}
	}
	if m.Options.IncludeImages {
		a.keys, e = originalKeys(a.Data["image"])
		if e != nil {
			return nil, e
		}
		if len(a.keys) != m.ImageCount {
			return nil, errors.New("image count mismatch")
		}
		for k, h := range a.keys {
			expected[k] = true
			b, e := a.image(k)
			if e != nil || !checkHash(b, h) {
				return nil, errors.New("missing or corrupt image in backup")
			}
		}
	} else if m.ImageCount != 0 {
		return nil, errors.New("invalid image count")
	}
	if m.Options.IncludeConfig {
		expected["config.json"] = true
		var c appconfig.Config
		if e = readJSON(a.files["config.json"], 1<<20, &c); e != nil {
			return nil, e
		}
		a.Config = &c
	}
	for name := range a.files {
		if !expected[name] {
			return nil, errors.New("unexpected archive entry")
		}
	}
	return a, nil
}
func (a *Archive) image(k string) ([]byte, error) {
	f := a.files[k]
	if f == nil || f.UncompressedSize64 > media.MaxOriginalBytes {
		return nil, errors.New("invalid archived image")
	}
	r, e := f.Open()
	if e != nil {
		return nil, e
	}
	defer r.Close()
	b, e := io.ReadAll(io.LimitReader(r, media.MaxOriginalBytes+1))
	if e != nil || len(b) > media.MaxOriginalBytes {
		return nil, errors.New("invalid archived image bytes")
	}
	return b, nil
}
func sameSet(a, b []string) bool {
	if len(a) != len(b) {
		return false
	}
	m := map[string]bool{}
	for _, v := range a {
		m[v] = true
	}
	for _, v := range b {
		if !m[v] {
			return false
		}
	}
	return true
}
func insertTable(ctx context.Context, tx dbtx, driver, t string, v Table) error {
	cols, e := columns(ctx, tx, driver, t)
	if e != nil {
		return e
	}
	cm := map[string]col{}
	names := []string{}
	for _, c := range cols {
		cm[c.Name] = c
		names = append(names, c.Name)
	}
	if !sameSet(names, v.Columns) {
		return fmt.Errorf("backup columns differ from destination table %s", t)
	}
	fields, ph := []string{}, []string{}
	for i, name := range v.Columns {
		fields = append(fields, qi(name))
		if driver == "postgres" {
			ph = append(ph, fmt.Sprintf("CAST(CAST($%d AS text) AS %s)", i+1, cm[name].Kind))
		} else {
			ph = append(ph, "?")
		}
	}
	stmt := "INSERT INTO " + tableName(driver, t) + "(" + strings.Join(fields, ",") + ") VALUES(" + strings.Join(ph, ",") + ")"
	for i, row := range v.Rows {
		args := make([]any, len(row))
		if t == "user_token" {
			if e = revoke(v.Columns, row); e != nil {
				return e
			}
		}
		for j, value := range row {
			if value == nil {
				continue
			}
			s := *value
			if driver == "sqlite" && strings.EqualFold(cm[v.Columns[j]].Kind, "boolean") {
				switch s {
				case "t", "true", "1":
					args[j] = 1
				case "f", "false", "0":
					args[j] = 0
				default:
					return errors.New("invalid boolean in backup")
				}
			} else {
				args[j] = s
			}
		}
		if _, e = tx.ExecContext(ctx, stmt, args...); e != nil {
			return fmt.Errorf("restore failed at table %s row %d (%T)", t, i+1, e)
		}
	}
	return nil
}

type constraint struct {
	table, name string
	deferred    bool
}

func deferPG(ctx context.Context, tx dbtx, names []string) ([]constraint, error) {
	// Lock all destination application tables before changing data.
	quoted := []string{}
	for _, t := range names {
		quoted = append(quoted, tableName("postgres", t))
	}
	if _, e := tx.ExecContext(ctx, "LOCK TABLE "+strings.Join(quoted, ",")+" IN ACCESS EXCLUSIVE MODE"); e != nil {
		return nil, e
	}
	rows, e := tx.QueryContext(ctx, "SELECT r.relname,c.conname,c.condeferrable,c.condeferred FROM pg_catalog.pg_constraint c JOIN pg_catalog.pg_class r ON r.oid=c.conrelid JOIN pg_catalog.pg_namespace n ON n.oid=r.relnamespace WHERE n.nspname='public' AND c.contype='f'")
	if e != nil {
		return nil, e
	}
	out := []constraint{}
	set := map[string]bool{}
	for _, t := range names {
		set[t] = true
	}
	for rows.Next() {
		var c constraint
		var def bool
		if e = rows.Scan(&c.table, &c.name, &def, &c.deferred); e != nil {
			rows.Close()
			return nil, e
		}
		if set[c.table] && !def {
			out = append(out, c)
		}
	}
	e = rows.Err()
	rows.Close()
	if e != nil {
		return nil, e
	}
	for _, c := range out {
		if _, e = tx.ExecContext(ctx, "ALTER TABLE "+tableName("postgres", c.table)+" ALTER CONSTRAINT "+qi(c.name)+" DEFERRABLE INITIALLY DEFERRED"); e != nil {
			return nil, e
		}
	}
	_, e = tx.ExecContext(ctx, "SET CONSTRAINTS ALL DEFERRED")
	return out, e
}
func resetSequence(ctx context.Context, tx dbtx, driver, t string, high int64) error {
	var max int64
	if e := tx.QueryRowContext(ctx, "SELECT COALESCE(MAX(id),0) FROM "+tableName(driver, t)).Scan(&max); e != nil {
		return e
	}
	if max > high {
		high = max
	}
	if high == int64(^uint64(0)>>1) {
		return errors.New("sequence overflow")
	}
	if driver == "sqlite" {
		res, e := tx.ExecContext(ctx, "UPDATE sqlite_sequence SET seq=? WHERE name=?", high, t)
		if e != nil {
			return e
		}
		n, e := res.RowsAffected()
		if e != nil {
			return e
		}
		if n == 0 {
			_, e = tx.ExecContext(ctx, "INSERT INTO sqlite_sequence(name,seq) VALUES(?,?)", t, high)
		}
		return e
	}
	var seq sql.NullString
	e := tx.QueryRowContext(ctx, "SELECT pg_get_serial_sequence($1,'id')", tableName(driver, t)).Scan(&seq)
	if e != nil || !seq.Valid {
		return e
	}
	// The sequence identifier comes from PostgreSQL, never from the archive.
	_, e = tx.ExecContext(ctx, "ALTER SEQUENCE "+seq.String+" RESTART WITH "+strconv.FormatInt(high+1, 10))
	return e
}
func Restore(ctx context.Context, db *sql.DB, driver string, blobs media.Blobs, a *Archive) error {
	// A compatible schema is mandatory. Restore does not execute archive SQL.
	tx, e := db.BeginTx(ctx, nil)
	if e != nil {
		return e
	}
	defer tx.Rollback()
	names, e := schema(ctx, tx, driver)
	if e != nil {
		return e
	}
	if driver == "sqlite" && a.Data["file"].Columns != nil && index(names, "file") < 0 {
		if _, e = tx.ExecContext(ctx, "CREATE TABLE file(id INTEGER PRIMARY KEY AUTOINCREMENT,created_at TIMESTAMP,updated_at TIMESTAMP)"); e != nil {
			return e
		}
		names, e = schema(ctx, tx, driver)
		if e != nil {
			return e
		}
	}
	if !sameSet(names, a.Manifest.Tables) {
		return errors.New("backup and destination schemas contain different tables")
	}
	for _, t := range names {
		cs, e := columns(ctx, tx, driver, t)
		if e != nil {
			return e
		}
		ns := []string{}
		for _, c := range cs {
			ns = append(ns, c.Name)
		}
		if !sameSet(ns, a.Data[t].Columns) {
			return fmt.Errorf("backup columns differ from destination table %s", t)
		}
	}
	var constraints []constraint
	if driver == "postgres" {
		constraints, e = deferPG(ctx, tx, names)
		if e != nil {
			return e
		}
		q := []string{}
		for _, t := range names {
			q = append(q, tableName(driver, t))
		}
		if _, e = tx.ExecContext(ctx, "TRUNCATE TABLE "+strings.Join(q, ",")); e != nil {
			return e
		}
	} else {
		if _, e = tx.ExecContext(ctx, "PRAGMA defer_foreign_keys=ON"); e != nil {
			return e
		}
		for i := len(names) - 1; i >= 0; i-- {
			if _, e = tx.ExecContext(ctx, "DELETE FROM "+tableName(driver, names[i])); e != nil {
				return e
			}
		}
	}
	for _, t := range names {
		if e = insertTable(ctx, tx, driver, t, a.Data[t]); e != nil {
			return e
		}
		if e = resetSequence(ctx, tx, driver, t, a.Manifest.Sequences[t]); e != nil {
			return e
		}
	}
	if driver == "postgres" {
		if _, e = tx.ExecContext(ctx, "SET CONSTRAINTS ALL IMMEDIATE"); e != nil {
			return e
		}
		for _, c := range constraints {
			if _, e = tx.ExecContext(ctx, "ALTER TABLE "+tableName(driver, c.table)+" ALTER CONSTRAINT "+qi(c.name)+" NOT DEFERRABLE INITIALLY IMMEDIATE"); e != nil {
				return e
			}
		}
	} else {
		r, e := tx.QueryContext(ctx, "PRAGMA foreign_key_check")
		if e != nil {
			return e
		}
		bad := r.Next()
		e = r.Err()
		r.Close()
		if e != nil {
			return e
		}
		if bad {
			return errors.New("restored database has broken foreign keys")
		}
	}
	for _, v := range [][3]string{{"store", "warehouse_root_id", "warehouse"}, {"code", "label_list_id", "label_list"}} {
		var n int64
		q := "SELECT count(*) FROM " + tableName(driver, v[0]) + " x WHERE x." + qi(v[1]) + " IS NOT NULL AND NOT EXISTS(SELECT 1 FROM " + tableName(driver, v[2]) + " y WHERE y.id=x." + qi(v[1]) + ")"
		if e = tx.QueryRowContext(ctx, q).Scan(&n); e != nil {
			return e
		}
		if n != 0 {
			return errors.New("restored database has invalid derived references")
		}
	}
	// Content-addressed originals can safely be written before commit. A failed
	// DB transaction can leave unused blobs, not references to missing content.
	if a.Manifest.Options.IncludeImages {
		if blobs == nil {
			return errors.New("image storage unavailable")
		}
		for k, h := range a.keys {
			b, e := a.image(k)
			if e != nil || !checkHash(b, h) {
				return errors.New("image checksum mismatch")
			}
			meta, e := media.Inspect(b)
			if e != nil {
				return errors.New("unsupported archived image")
			}
			if e = blobs.Put(ctx, k, b, meta.MIME); e != nil {
				return errors.New("cannot restore image storage")
			}
		}
	}
	return tx.Commit()
}
