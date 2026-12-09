package sqlstore

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"github.com/jackc/pgx/v5/pgconn"
	"modernc.org/sqlite"
	"strings"
)

var _ store.TrashRepository = (*DB)(nil)
var trashTables = map[string]string{"warehouse": "warehouse", "store": "store", "item": "item", "category": "category", "vendor": "vendor", "unit": "unit", "property": "property", "property-group": "property_group", "dictionary": "dictionary", "dictionary-value": "dictionary_value", "label-preset": "label_preset", "label-list": "label_list", "user": "\"user\""}

func (d *DB) trashOwner(section string, n int) string {
	p := d.numbered(n)
	switch section {
	case "user":
		return "x.id=" + p
	case "dictionary-value":
		return "x.dictionary_id IN (SELECT id FROM dictionary WHERE user_id=" + p + ")"
	case "label-preset":
		return "x.user_id=" + p + " AND NOT x.is_system"
	default:
		return "x.user_id=" + p
	}
}
func trashTitle(section string) string {
	switch section {
	case "unit":
		return "x.title_short || ' — ' || x.title_full"
	case "user":
		return "'#' || CAST(x.id AS text)"
	default:
		return "COALESCE(x.title,'#' || CAST(x.id AS text))"
	}
}
func (d *DB) TrashCounts(ctx context.Context, actor int64) (map[string]int64, error) {
	parts := []string{}
	for section, table := range trashTables {
		parts = append(parts, "SELECT '"+section+"' AS section,count(*) AS total FROM "+table+" x WHERE x.deleted_at IS NOT NULL AND "+d.trashOwner(section, 1))
	}
	rows, err := d.SQL.QueryContext(ctx, strings.Join(parts, " UNION ALL "), actor)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	result := map[string]int64{}
	for rows.Next() {
		var section string
		var total int64
		if err = rows.Scan(&section, &total); err != nil {
			return nil, err
		}
		result[section] = total
	}
	return result, rows.Err()
}
func (d *DB) TrashList(ctx context.Context, actor int64, section string, limit, offset int64) ([]store.TrashEntry, int64, error) {
	table, ok := trashTables[section]
	if !ok {
		return nil, 0, store.ErrNotFound
	}
	where := " FROM " + table + " x WHERE x.deleted_at IS NOT NULL AND " + d.trashOwner(section, 1)
	var total int64
	if err := d.SQL.QueryRowContext(ctx, "SELECT count(*)"+where, actor).Scan(&total); err != nil {
		return nil, 0, err
	}
	rows, err := d.SQL.QueryContext(ctx, "SELECT x.id,"+trashTitle(section)+",x.deleted_at"+where+" ORDER BY x.deleted_at DESC,x.id DESC LIMIT "+d.numbered(2)+" OFFSET "+d.numbered(3), actor, limit, offset)
	if err != nil {
		return nil, 0, err
	}
	defer rows.Close()
	out := []store.TrashEntry{}
	for rows.Next() {
		var x store.TrashEntry
		var deleted sql.NullTime
		if err = rows.Scan(&x.ID, &x.Title, &deleted); err != nil {
			return nil, 0, err
		}
		if deleted.Valid {
			x.DeletedAt = store.LaravelTime(deleted.Time)
			x.DeletedDate = deleted.Time.UTC().Format("02.01.2006 15:04")
		}
		out = append(out, x)
	}
	return out, total, rows.Err()
}
func trashUnique(err error) bool {
	var pg *pgconn.PgError
	if errors.As(err, &pg) && pg.Code == "23505" {
		return true
	}
	var sq *sqlite.Error
	return errors.As(err, &sq) && (sq.Code() == 2067 || sq.Code() == 1555)
}
func (d *DB) restoreTrashEntry(ctx context.Context, actor int64, section string, id int64) (bool, string, error) {
	table := trashTables[section]
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return false, "", err
	}
	defer tx.Rollback()
	if err = d.lockStoreTree(ctx, tx); err != nil {
		return false, "", err
	}
	where := "x.deleted_at IS NOT NULL AND " + d.trashOwner(section, 1) + " AND x.id=" + d.numbered(2)
	var title string
	err = tx.QueryRowContext(ctx, "SELECT "+trashTitle(section)+" FROM "+table+" x WHERE "+where, actor, id).Scan(&title)
	if errors.Is(err, sql.ErrNoRows) {
		return false, "", nil
	}
	if err != nil {
		return false, "", err
	}
	res, err := tx.ExecContext(ctx, "UPDATE "+table+" AS x SET deleted_at=NULL,updated_at=CURRENT_TIMESTAMP WHERE "+where, actor, id)
	if err != nil {
		return false, title, err
	}
	n, err := res.RowsAffected()
	if err != nil {
		return false, title, err
	}
	if err = tx.Commit(); err != nil {
		return false, title, err
	}
	return n > 0, title, nil
}
func (d *DB) TrashRestore(ctx context.Context, actor int64, section string, ids []int64) (int, map[string]string, error) {
	if _, ok := trashTables[section]; !ok {
		return 0, nil, store.ErrNotFound
	}
	restored := 0
	failed := map[string]string{}
	for _, id := range ids {
		ok, title, err := d.restoreTrashEntry(ctx, actor, section, id)
		if trashUnique(err) {
			failed[title] = "Название уже занято другой записью"
			continue
		}
		if err != nil {
			return restored, failed, fmt.Errorf("restore trash: %w", err)
		}
		if ok {
			restored++
		}
	}
	return restored, failed, nil
}
