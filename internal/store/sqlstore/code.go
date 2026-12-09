package sqlstore

import (
	"context"
	"database/sql"
	"fmt"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"strings"
	"time"
)

var _ store.CodeRepository = (*DB)(nil)

func (d *DB) orphanWhere(n int) string {
	return "user_id=" + d.numbered(n) + " AND item_id IS NULL AND store_id IS NULL AND label_list_id IS NULL"
}
func ageCutoff(now time.Time, days int) string {
	return now.UTC().AddDate(0, 0, -days).Format("2006-01-02 15:04:05.000000")
}
func (d *DB) OrphanCodes(ctx context.Context, actor int64, now time.Time) (store.OrphanCodeSummary, error) {
	var out store.OrphanCodeSummary
	var oldest, newest sql.NullString
	fields := "count(*),CAST(min(created_at) AS text),CAST(max(created_at) AS text)"
	args := []any{actor}
	days := []int{7, 30, 90, 365}
	counts := make([]int64, len(days))
	for i, n := range days {
		fields += ",count(CASE WHEN created_at<" + d.numbered(i+2) + " THEN 1 END)"
		args = append(args, ageCutoff(now, n))
	}
	dest := []any{&out.Total, &oldest, &newest}
	for i := range counts {
		dest = append(dest, &counts[i])
	}
	err := d.SQL.QueryRowContext(ctx, "SELECT "+fields+" FROM code WHERE "+d.orphanWhere(1), args...).Scan(dest...)
	if err != nil {
		return out, err
	}
	out.Oldest = stringPtr(oldest)
	out.Newest = stringPtr(newest)
	out.Buckets = []store.CodeAgeBucket{}
	for i, n := range days {
		out.Buckets = append(out.Buckets, store.CodeAgeBucket{Days: n, Label: fmt.Sprintf("старше %d дн.", n), Count: counts[i]})
	}
	out.Buckets = append(out.Buckets, store.CodeAgeBucket{Days: 0, Label: "все, независимо от возраста", Count: out.Total})
	return out, nil
}
func (d *DB) DeleteOrphanCodes(ctx context.Context, actor int64, days int, now time.Time) (int64, error) {
	if days < 0 || days > 36500 {
		return 0, fmt.Errorf("invalid age")
	}
	stmt := "DELETE FROM code WHERE " + d.orphanWhere(1)
	args := []any{actor}
	if days > 0 {
		stmt += " AND created_at<" + d.numbered(2)
		args = append(args, ageCutoff(now, days))
	}
	res, err := d.SQL.ExecContext(ctx, stmt, args...)
	if err != nil {
		return 0, err
	}
	return res.RowsAffected()
}
func (d *DB) CodeConflicts(ctx context.Context, actor, limit, offset int64) ([]store.CodeConflict, int64, error) {
	// Group only active visible items. A caller-owned code attached to a
	// hidden item must not expose that item or inflate a conflict count.
	condition := " FROM code c JOIN item i ON i.id=c.item_id WHERE i.deleted_at IS NULL AND " + d.visibleItem("i", 1)
	grouped := "SELECT c.code" + condition + " GROUP BY c.code HAVING count(DISTINCT c.item_id)>1"
	var total int64
	if err := d.SQL.QueryRowContext(ctx, "SELECT count(*) FROM ("+grouped+") groups", actor).Scan(&total); err != nil {
		return nil, 0, err
	}
	stmt := grouped + " ORDER BY c.code LIMIT " + d.numbered(2) + " OFFSET " + d.numbered(3)
	rows, err := d.SQL.QueryContext(ctx, stmt, actor, limit, offset)
	if err != nil {
		return nil, 0, err
	}
	result := []store.CodeConflict{}
	for rows.Next() {
		var x store.CodeConflict
		if err = rows.Scan(&x.Code); err != nil {
			rows.Close()
			return nil, 0, err
		}
		x.Items = []store.CodeConflictItem{}
		result = append(result, x)
	}
	err = rows.Err()
	rows.Close()
	if err != nil {
		return nil, 0, err
	}
	if len(result) == 0 {
		return result, total, nil
	}
	args := []any{actor}
	params := []string{}
	indices := map[string]int{}
	for i, x := range result {
		params = append(params, d.numbered(i+2))
		args = append(args, x.Code)
		indices[x.Code] = i
	}
	stmt = "SELECT c.code,i.id,i.title" + condition + " AND c.code IN (" + strings.Join(params, ",") + ") GROUP BY c.code,i.id,i.title ORDER BY c.code,min(c.id)"
	rows, err = d.SQL.QueryContext(ctx, stmt, args...)
	if err != nil {
		return nil, 0, err
	}
	defer rows.Close()
	for rows.Next() {
		var code string
		var item store.CodeConflictItem
		if err = rows.Scan(&code, &item.ID, &item.Title); err != nil {
			return nil, 0, err
		}
		i := indices[code]
		result[i].Items = append(result[i].Items, item)
	}
	return result, total, rows.Err()
}
