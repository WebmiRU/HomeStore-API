package sqlstore

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"github.com/jackc/pgx/v5/pgconn"
	"modernc.org/sqlite"
	"net"
	"strings"
	"time"
)

var _ store.DictionaryRepository = (*DB)(nil)

type rowQuerier interface {
	queryer
	QueryContext(context.Context, string, ...any) (*sql.Rows, error)
}

const dictSelect = "SELECT d.id,d.user_id,d.title,(SELECT count(*) FROM dictionary_value v WHERE v.dictionary_id=d.id AND v.deleted_at IS NULL),d.created_at,d.updated_at,u.id,u.name,u.email FROM dictionary d JOIN \"user\" u ON u.id=d.user_id WHERE d.deleted_at IS NULL AND u.deleted_at IS NULL AND d.user_id="

func timePtr(t sql.NullTime) *string {
	if !t.Valid {
		return nil
	}
	s := store.LaravelTime(t.Time)
	return &s
}
func scanDictionary(s scanner) (store.Dictionary, error) {
	var d store.Dictionary
	var u store.UserBrief
	var c, m sql.NullTime
	err := s.Scan(&d.ID, &d.UserID, &d.Title, &d.ValuesCount, &c, &m, &u.ID, &u.Name, &u.Email)
	if errors.Is(err, sql.ErrNoRows) {
		return d, store.ErrNotFound
	}
	if err != nil {
		return d, err
	}
	d.User = &u
	d.CreatedAt = timePtr(c)
	d.UpdatedAt = timePtr(m)
	return d, nil
}
func scanDictionaryValue(s scanner) (store.DictionaryValue, error) {
	var v store.DictionaryValue
	var c, m sql.NullTime
	err := s.Scan(&v.ID, &v.DictionaryID, &v.Title, &c, &m)
	if errors.Is(err, sql.ErrNoRows) {
		return v, store.ErrNotFound
	}
	if err != nil {
		return v, err
	}
	v.CreatedAt = timePtr(c)
	v.UpdatedAt = timePtr(m)
	return v, nil
}
func (d *DB) dictionary(ctx context.Context, q queryer, owner, id int64, lock bool) (store.Dictionary, error) {
	stmt := dictSelect + d.Placeholder(1) + " AND d.id=" + d.Placeholder(2)
	if lock && d.dialect == store.Postgres {
		stmt += " FOR UPDATE OF d"
	}
	return scanDictionary(q.QueryRowContext(ctx, stmt, owner, id))
}

const valueSelect = "SELECT id,dictionary_id,title,created_at,updated_at FROM dictionary_value WHERE deleted_at IS NULL AND dictionary_id="

func (d *DB) dictionaryValues(ctx context.Context, q rowQuerier, id int64) ([]store.DictionaryValue, error) {
	rows, err := q.QueryContext(ctx, valueSelect+d.Placeholder(1)+" ORDER BY id", id)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	result := []store.DictionaryValue{}
	for rows.Next() {
		v, err := scanDictionaryValue(rows)
		if err != nil {
			return nil, err
		}
		result = append(result, v)
	}
	return result, rows.Err()
}
func (d *DB) dictionaryValue(ctx context.Context, q queryer, id, value int64) (store.DictionaryValue, error) {
	return scanDictionaryValue(q.QueryRowContext(ctx, valueSelect+d.Placeholder(1)+" AND id="+d.Placeholder(2), id, value))
}
func (d *DB) loadDictionary(ctx context.Context, q rowQuerier, owner, id int64) (store.Dictionary, error) {
	x, err := d.dictionary(ctx, q, owner, id, false)
	if err != nil {
		return x, err
	}
	v, err := d.dictionaryValues(ctx, q, id)
	if err != nil {
		return x, err
	}
	x.Values = &v
	x.ValuesCount = int64(len(v))
	return x, nil
}
func (d *DB) Dictionary(ctx context.Context, owner, id int64) (store.Dictionary, error) {
	return d.loadDictionary(ctx, d.SQL, owner, id)
}
func (d *DB) DictionaryValues(ctx context.Context, owner, id int64) ([]store.DictionaryValue, error) {
	if _, err := d.dictionary(ctx, d.SQL, owner, id, false); err != nil {
		return nil, err
	}
	return d.dictionaryValues(ctx, d.SQL, id)
}
func (d *DB) Dictionaries(ctx context.Context, owner, limit, offset int64) ([]store.Dictionary, int64, error) {
	p := d.Placeholder
	var total int64
	if err := d.SQL.QueryRowContext(ctx, "SELECT count(*) FROM dictionary WHERE user_id="+p(1)+" AND deleted_at IS NULL", owner).Scan(&total); err != nil {
		return nil, 0, err
	}
	q := dictSelect + p(1) + " ORDER BY d.id"
	args := []any{owner}
	if limit > 0 {
		q += " LIMIT " + p(2) + " OFFSET " + p(3)
		args = append(args, limit, offset)
	}
	rows, err := d.SQL.QueryContext(ctx, q, args...)
	if err != nil {
		return nil, 0, err
	}
	defer rows.Close()
	result := []store.Dictionary{}
	for rows.Next() {
		x, err := scanDictionary(rows)
		if err != nil {
			return nil, 0, err
		}
		result = append(result, x)
	}
	if err = rows.Err(); err != nil {
		return nil, 0, err
	}
	rows.Close()
	if limit == 0 {
		for i := range result {
			v, err := d.dictionaryValues(ctx, d.SQL, result[i].ID)
			if err != nil {
				return nil, 0, err
			}
			result[i].User = nil
			result[i].Values = &v
			result[i].ValuesCount = int64(len(v))
		}
	}
	return result, total, nil
}
func dictionaryDuplicate(err error) error {
	var pg *pgconn.PgError
	if errors.As(err, &pg) && pg.Code == "23505" {
		switch pg.ConstraintName {
		case "dictionary_user_id_title_unique":
			return store.ErrDuplicateDictionary
		case "dictionary_value_dictionary_id_title_unique":
			return store.ErrDuplicateValue
		}
	}
	var sq *sqlite.Error
	if errors.As(err, &sq) && sq.Code() == 2067 {
		if strings.Contains(err.Error(), "dictionary.user_id, dictionary.title") {
			return store.ErrDuplicateDictionary
		}
		if strings.Contains(err.Error(), "dictionary_value.dictionary_id, dictionary_value.title") {
			return store.ErrDuplicateValue
		}
	}
	return err
}
func dictSnapshot(x store.Dictionary, deleted bool) map[string]any {
	m := map[string]any{"id": x.ID, "user_id": x.UserID, "title": x.Title, "created_at": dbTimestamp(x.CreatedAt), "updated_at": dbTimestamp(x.UpdatedAt)}
	if deleted {
		m["deleted_at"] = nil
	}
	return m
}
func valueSnapshot(x store.DictionaryValue, deleted bool) map[string]any {
	m := map[string]any{"id": x.ID, "dictionary_id": x.DictionaryID, "title": x.Title, "created_at": dbTimestamp(x.CreatedAt), "updated_at": dbTimestamp(x.UpdatedAt)}
	if deleted {
		m["deleted_at"] = nil
	}
	return m
}
func titleChanges(old, new string, oldTime, newTime *string) map[string]any {
	m := map[string]any{"title": []any{old, new}}
	if dbTimestamp(oldTime) != dbTimestamp(newTime) {
		m["updated_at"] = []any{dbTimestamp(oldTime), dbTimestamp(newTime)}
	}
	return m
}
func (d *DB) dictionaryAudit(ctx context.Context, tx *sql.Tx, entity, action string, owner, id int64, ip, agent string, payload map[string]any) error {
	if entity != "dictionary" && entity != "dictionary_value" {
		return errors.New("invalid dictionary audit entity")
	}
	payload["entity_type"] = entity
	payload["entity_id"] = id
	data, err := json.Marshal(payload)
	if err != nil {
		return err
	}
	var address any
	if net.ParseIP(ip) != nil {
		address = ip
	}
	r := []rune(agent)
	if len(r) > 512 {
		agent = string(r[:512])
	}
	p := d.Placeholder
	ipParam := p(6)
	if d.dialect == store.Postgres {
		ipParam = "CAST(" + ipParam + " AS text)::inet"
	}
	q := "INSERT INTO audit_log(actor_id,owner_id," + entity + "_id,action,payload,client_ip,user_agent,created_at) VALUES (" + p(1) + "," + p(2) + "," + p(3) + "," + p(4) + "," + p(5) + "," + ipParam + "," + p(7) + ",CURRENT_TIMESTAMP)"
	_, err = tx.ExecContext(ctx, q, owner, owner, id, entity+"."+action, string(data), address, agent)
	return err
}
func nowSQL() string { return time.Now().UTC().Truncate(time.Second).Format("2006-01-02 15:04:05") }
func (d *DB) SaveDictionary(ctx context.Context, owner, id int64, title *string, values []string, ip, agent string) (store.Dictionary, error) {
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return store.Dictionary{}, err
	}
	defer tx.Rollback()
	p := d.Placeholder
	now := nowSQL()
	if id == 0 {
		if title == nil {
			return store.Dictionary{}, errors.New("missing dictionary title")
		}
		q := "INSERT INTO dictionary(user_id,title,created_at,updated_at) VALUES (" + p(1) + "," + p(2) + "," + p(3) + "," + p(4) + ") RETURNING id"
		if err = tx.QueryRowContext(ctx, q, owner, *title, now, now).Scan(&id); err != nil {
			return store.Dictionary{}, dictionaryDuplicate(err)
		}
		x, err := d.dictionary(ctx, tx, owner, id, false)
		if err != nil {
			return x, err
		}
		if err = d.dictionaryAudit(ctx, tx, "dictionary", "created", owner, id, ip, agent, map[string]any{"snapshot": dictSnapshot(x, false)}); err != nil {
			return x, err
		}
		for _, v := range values {
			if _, err = d.insertDictionaryValue(ctx, tx, owner, id, v, ip, agent); err != nil {
				return x, err
			}
		}
	} else {
		before, err := d.dictionary(ctx, tx, owner, id, true)
		if err != nil {
			return before, err
		}
		if title != nil && *title != before.Title {
			if _, err = tx.ExecContext(ctx, "UPDATE dictionary SET title="+p(1)+",updated_at="+p(2)+" WHERE user_id="+p(3)+" AND id="+p(4)+" AND deleted_at IS NULL", *title, now, owner, id); err != nil {
				return before, dictionaryDuplicate(err)
			}
			after, err := d.dictionary(ctx, tx, owner, id, false)
			if err != nil {
				return after, err
			}
			if err = d.dictionaryAudit(ctx, tx, "dictionary", "updated", owner, id, ip, agent, map[string]any{"changes": titleChanges(before.Title, after.Title, before.UpdatedAt, after.UpdatedAt)}); err != nil {
				return after, err
			}
		}
	}
	x, err := d.loadDictionary(ctx, tx, owner, id)
	if err != nil {
		return x, err
	}
	return x, tx.Commit()
}
func (d *DB) insertDictionaryValue(ctx context.Context, tx *sql.Tx, owner, id int64, title, ip, agent string) (store.DictionaryValue, error) {
	p := d.Placeholder
	now := nowSQL()
	var value int64
	q := "INSERT INTO dictionary_value(dictionary_id,title,created_at,updated_at) VALUES (" + p(1) + "," + p(2) + "," + p(3) + "," + p(4) + ") RETURNING id"
	if err := tx.QueryRowContext(ctx, q, id, title, now, now).Scan(&value); err != nil {
		return store.DictionaryValue{}, dictionaryDuplicate(err)
	}
	x, err := d.dictionaryValue(ctx, tx, id, value)
	if err != nil {
		return x, err
	}
	if err = d.dictionaryAudit(ctx, tx, "dictionary_value", "created", owner, value, ip, agent, map[string]any{"snapshot": valueSnapshot(x, false)}); err != nil {
		return x, err
	}
	return x, nil
}
func (d *DB) SaveDictionaryValue(ctx context.Context, owner, id, value int64, title *string, ip, agent string) (store.DictionaryValue, error) {
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return store.DictionaryValue{}, err
	}
	defer tx.Rollback()
	if _, err = d.dictionary(ctx, tx, owner, id, true); err != nil {
		return store.DictionaryValue{}, err
	}
	if value == 0 {
		if title == nil {
			return store.DictionaryValue{}, errors.New("missing value title")
		}
		x, err := d.insertDictionaryValue(ctx, tx, owner, id, *title, ip, agent)
		if err != nil {
			return x, err
		}
		return x, tx.Commit()
	}
	before, err := d.dictionaryValue(ctx, tx, id, value)
	if err != nil {
		return before, err
	}
	if title == nil || *title == before.Title {
		return before, tx.Commit()
	}
	p := d.Placeholder
	if _, err = tx.ExecContext(ctx, "UPDATE dictionary_value SET title="+p(1)+",updated_at="+p(2)+" WHERE dictionary_id="+p(3)+" AND id="+p(4)+" AND deleted_at IS NULL", *title, nowSQL(), id, value); err != nil {
		return before, dictionaryDuplicate(err)
	}
	after, err := d.dictionaryValue(ctx, tx, id, value)
	if err != nil {
		return after, err
	}
	if err = d.dictionaryAudit(ctx, tx, "dictionary_value", "updated", owner, value, ip, agent, map[string]any{"changes": titleChanges(before.Title, after.Title, before.UpdatedAt, after.UpdatedAt)}); err != nil {
		return after, err
	}
	return after, tx.Commit()
}
func (d *DB) deleteDictionaryValue(ctx context.Context, tx *sql.Tx, owner int64, x store.DictionaryValue, ip, agent string) error {
	p := d.Placeholder
	now := nowSQL()
	if _, err := tx.ExecContext(ctx, "UPDATE dictionary_value SET deleted_at="+p(1)+",updated_at="+p(2)+" WHERE dictionary_id="+p(3)+" AND id="+p(4)+" AND deleted_at IS NULL", now, now, x.DictionaryID, x.ID); err != nil {
		return err
	}
	return d.dictionaryAudit(ctx, tx, "dictionary_value", "deleted", owner, x.ID, ip, agent, map[string]any{"snapshot": valueSnapshot(x, true)})
}
func (d *DB) DeleteDictionaryValue(ctx context.Context, owner, id, value int64, ip, agent string) error {
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if _, err = d.dictionary(ctx, tx, owner, id, true); err != nil {
		return err
	}
	x, err := d.dictionaryValue(ctx, tx, id, value)
	if err != nil {
		return err
	}
	if err = d.deleteDictionaryValue(ctx, tx, owner, x, ip, agent); err != nil {
		return err
	}
	return tx.Commit()
}
func (d *DB) DeleteDictionary(ctx context.Context, owner, id int64, ip, agent string) error {
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	x, err := d.dictionary(ctx, tx, owner, id, true)
	if err != nil {
		return err
	}
	values, err := d.dictionaryValues(ctx, tx, id)
	if err != nil {
		return err
	}
	for _, v := range values {
		if err = d.deleteDictionaryValue(ctx, tx, owner, v, ip, agent); err != nil {
			return err
		}
	}
	p := d.Placeholder
	now := nowSQL()
	if _, err = tx.ExecContext(ctx, "UPDATE dictionary SET deleted_at="+p(1)+",updated_at="+p(2)+" WHERE user_id="+p(3)+" AND id="+p(4)+" AND deleted_at IS NULL", now, now, owner, id); err != nil {
		return err
	}
	if err = d.dictionaryAudit(ctx, tx, "dictionary", "deleted", owner, id, ip, agent, map[string]any{"snapshot": dictSnapshot(x, true)}); err != nil {
		return err
	}
	return tx.Commit()
}
