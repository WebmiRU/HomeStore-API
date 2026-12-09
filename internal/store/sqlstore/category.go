package sqlstore

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"reflect"
	"slices"
	"strings"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"github.com/jackc/pgx/v5/pgconn"
	"modernc.org/sqlite"
)

var _ store.CategoryRepository = (*DB)(nil)

func (d *DB) numbered(n int) string {
	if d.dialect == store.SQLite {
		return fmt.Sprintf("?%d", n)
	}
	return d.Placeholder(n)
}
func (d *DB) visibleStore(alias string, n int) string {
	p := d.numbered(n)
	return "(" + alias + ".user_id=" + p + " OR EXISTS(SELECT 1 FROM warehouse w WHERE w.id=" + alias + ".warehouse_root_id AND " + d.visibleWarehouse("w", n) + "))"
}
func (d *DB) visibleItem(alias string, n int) string {
	p := d.numbered(n)
	return "(" + alias + ".user_id=" + p + " OR EXISTS(SELECT 1 FROM store s WHERE s.id=" + alias + ".store_id AND " + d.visibleStore("s", n) + "))"
}
func (d *DB) categorySelect() string {
	return "SELECT c.id,c.user_id,c.title,c.parent_id,c.created_at,c.updated_at,u.id,u.name,u.email,p.id,p.title,p.deleted_at,(SELECT count(*) FROM item i WHERE i.category_id=c.id AND i.deleted_at IS NULL AND " + d.visibleItem("i", 1) + ") FROM category c JOIN \"user\" u ON u.id=c.user_id LEFT JOIN category p ON p.id=c.parent_id AND p.user_id=c.user_id WHERE c.deleted_at IS NULL AND u.deleted_at IS NULL AND c.user_id=" + d.numbered(1)
}
func scanCategory(s scanner) (store.Category, error) {
	var c store.Category
	var u store.UserBrief
	var parent, related sql.NullInt64
	var title sql.NullString
	var created, updated, deleted sql.NullTime
	err := s.Scan(&c.ID, &c.UserID, &c.Title, &parent, &created, &updated, &u.ID, &u.Name, &u.Email, &related, &title, &deleted, &c.ItemsCount)
	if errors.Is(err, sql.ErrNoRows) {
		return c, store.ErrNotFound
	}
	if err != nil {
		return c, err
	}
	c.User = &u
	c.ParentID = intPtr(parent)
	c.CreatedAt = timePtr(created)
	c.UpdatedAt = timePtr(updated)
	if related.Valid {
		c.Parent = map[string]any{"id": related.Int64, "title": title.String, "deleted": deleted.Valid}
	}
	return c, nil
}
func (d *DB) category(ctx context.Context, q rowQuerier, owner, id int64) (store.Category, error) {
	c, err := scanCategory(q.QueryRowContext(ctx, d.categorySelect()+" AND c.id="+d.numbered(2), owner, id))
	if err != nil {
		return c, err
	}
	c.Images, err = d.imagesFor(ctx, q, "category", id)
	return c, err
}
func (d *DB) Category(ctx context.Context, owner, id int64) (store.Category, error) {
	return d.category(ctx, d.SQL, owner, id)
}
func (d *DB) Categories(ctx context.Context, owner, limit, offset int64) ([]store.Category, int64, error) {
	var total int64
	if err := d.SQL.QueryRowContext(ctx, "SELECT count(*) FROM category WHERE user_id="+d.Placeholder(1)+" AND deleted_at IS NULL", owner).Scan(&total); err != nil {
		return nil, 0, err
	}
	stmt := d.categorySelect() + " ORDER BY c.id"
	args := []any{owner}
	if limit > 0 {
		stmt += " LIMIT " + d.numbered(2) + " OFFSET " + d.numbered(3)
		args = append(args, limit, offset)
	}
	rows, err := d.SQL.QueryContext(ctx, stmt, args...)
	if err != nil {
		return nil, 0, err
	}
	defer rows.Close()
	result := []store.Category{}
	for rows.Next() {
		c, err := scanCategory(rows)
		if err != nil {
			return nil, 0, err
		}
		if limit == 0 {
			c.User = nil
		}
		result = append(result, c)
	}
	if err = rows.Err(); err != nil {
		return nil, 0, err
	}
	rows.Close()
	for i := range result {
		result[i].Images, err = d.imagesFor(ctx, d.SQL, "category", result[i].ID)
		if err != nil {
			return nil, 0, err
		}
	}
	return result, total, nil
}
func duplicateCategory(err error) error {
	var pg *pgconn.PgError
	if errors.As(err, &pg) && pg.Code == "23505" && pg.ConstraintName == "category_user_parent_title_unique" {
		return store.ErrDuplicateCategory
	}
	var sq *sqlite.Error
	if errors.As(err, &sq) && sq.Code() == 2067 && strings.Contains(err.Error(), "category_user_parent_title_unique") {
		return store.ErrDuplicateCategory
	}
	return err
}
func (d *DB) lockCategoryOwner(ctx context.Context, tx *sql.Tx, owner int64) error {
	stmt := "SELECT id FROM \"user\" WHERE id=" + d.Placeholder(1) + " AND deleted_at IS NULL"
	if d.dialect == store.Postgres {
		stmt += " FOR UPDATE"
	}
	var id int64
	return tx.QueryRowContext(ctx, stmt, owner).Scan(&id)
}
func (d *DB) categoryDescendants(ctx context.Context, q rowQuerier, owner, id int64, activeOnly bool) ([]int64, error) {
	stmt := "SELECT id,parent_id FROM category WHERE user_id=" + d.Placeholder(1)
	if activeOnly {
		stmt += " AND deleted_at IS NULL"
	}
	stmt += " ORDER BY id"
	rows, err := q.QueryContext(ctx, stmt, owner)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	children := map[int64][]int64{}
	for rows.Next() {
		var child int64
		var p sql.NullInt64
		if err = rows.Scan(&child, &p); err != nil {
			return nil, err
		}
		if p.Valid {
			children[p.Int64] = append(children[p.Int64], child)
		}
	}
	if err = rows.Err(); err != nil {
		return nil, err
	}
	seen := map[int64]bool{id: true}
	queue := []int64{id}
	for i := 0; i < len(queue); i++ {
		for _, child := range children[queue[i]] {
			if !seen[child] {
				seen[child] = true
				queue = append(queue, child)
			}
		}
	}
	return queue[1:], nil
}
func categorySnapshot(c store.Category, deleted bool) map[string]any {
	m := map[string]any{"id": c.ID, "user_id": c.UserID, "title": c.Title, "parent_id": c.ParentID, "created_at": dbTimestamp(c.CreatedAt), "updated_at": dbTimestamp(c.UpdatedAt)}
	if deleted {
		m["deleted_at"] = nil
	}
	return m
}
func (d *DB) SaveCategory(ctx context.Context, owner, id int64, patch store.CategoryPatch, ip, agent string) (store.Category, error) {
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return store.Category{}, err
	}
	defer tx.Rollback()
	if err = d.lockCategoryOwner(ctx, tx, owner); err != nil {
		return store.Category{}, err
	}
	p := d.Placeholder
	now := nowSQL()
	var before store.Category
	if id != 0 {
		before, err = d.category(ctx, tx, owner, id)
		if err != nil {
			return before, err
		}
	}
	c := before
	if patch.Title != nil {
		c.Title = *patch.Title
	}
	if patch.Parent.Present {
		c.ParentID = patch.Parent.Value
	}
	if c.ParentID != nil {
		if id != 0 && *c.ParentID == id {
			return c, store.ErrCategorySelf
		}
		var n int64
		err = tx.QueryRowContext(ctx, "SELECT id FROM category WHERE id="+p(1)+" AND user_id="+p(2), *c.ParentID, owner).Scan(&n)
		if errors.Is(err, sql.ErrNoRows) {
			return c, &store.ReferenceError{Field: "parent_id", ID: *c.ParentID}
		}
		if err != nil {
			return c, err
		}
		if id != 0 {
			desc, err := d.categoryDescendants(ctx, tx, owner, id, false)
			if err != nil {
				return c, err
			}
			if slices.Contains(desc, *c.ParentID) {
				return c, store.ErrCategoryCycle
			}
		}
	}
	if id == 0 {
		if patch.Title == nil {
			return c, errors.New("missing title")
		}
		stmt := "INSERT INTO category(user_id,title,parent_id,created_at,updated_at) VALUES (" + p(1) + "," + p(2) + "," + p(3) + "," + p(4) + "," + p(5) + ") RETURNING id"
		if err = tx.QueryRowContext(ctx, stmt, owner, c.Title, c.ParentID, now, now).Scan(&id); err != nil {
			return c, duplicateCategory(err)
		}
		c, err = d.category(ctx, tx, owner, id)
		if err != nil {
			return c, err
		}
		if err = d.entityAudit(ctx, tx, "category", "created", owner, &owner, id, ip, agent, map[string]any{"snapshot": categorySnapshot(c, false)}); err != nil {
			return c, err
		}
	} else {
		changes := map[string]any{}
		if c.Title != before.Title {
			changes["title"] = []any{before.Title, c.Title}
		}
		if !reflect.DeepEqual(c.ParentID, before.ParentID) {
			changes["parent_id"] = []any{before.ParentID, c.ParentID}
		}
		if len(changes) > 0 {
			stmt := "UPDATE category SET title=" + p(1) + ",parent_id=" + p(2) + ",updated_at=" + p(3) + " WHERE id=" + p(4) + " AND user_id=" + p(5)
			if _, err = tx.ExecContext(ctx, stmt, c.Title, c.ParentID, now, id, owner); err != nil {
				return c, duplicateCategory(err)
			}
			c, err = d.category(ctx, tx, owner, id)
			if err != nil {
				return c, err
			}
			if dbTimestamp(before.UpdatedAt) != dbTimestamp(c.UpdatedAt) {
				changes["updated_at"] = []any{dbTimestamp(before.UpdatedAt), dbTimestamp(c.UpdatedAt)}
			}
			if err = d.entityAudit(ctx, tx, "category", "updated", owner, &owner, id, ip, agent, map[string]any{"changes": changes}); err != nil {
				return c, err
			}
		}
	}
	if err = d.attachImages(ctx, tx, "category", id, patch.Images); err != nil {
		return c, err
	}
	c, err = d.category(ctx, tx, owner, id)
	if err != nil {
		return c, err
	}
	return c, tx.Commit()
}
func (d *DB) DeleteCategory(ctx context.Context, owner, id int64, ip, agent string) error {
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if err = d.lockCategoryOwner(ctx, tx, owner); err != nil {
		return err
	}
	if _, err = d.category(ctx, tx, owner, id); err != nil {
		return err
	}
	desc, err := d.categoryDescendants(ctx, tx, owner, id, true)
	if err != nil {
		return err
	}
	ids := append([]int64{id}, desc...)
	slices.Reverse(ids)
	now := nowSQL()
	p := d.Placeholder
	for _, child := range ids {
		c, err := d.category(ctx, tx, owner, child)
		if err != nil {
			return err
		}
		if _, err = tx.ExecContext(ctx, "UPDATE category SET deleted_at="+p(1)+",updated_at="+p(2)+" WHERE id="+p(3)+" AND user_id="+p(4), now, now, child, owner); err != nil {
			return err
		}
		if err = d.entityAudit(ctx, tx, "category", "deleted", owner, &owner, child, ip, agent, map[string]any{"snapshot": categorySnapshot(c, true)}); err != nil {
			return err
		}
	}
	return tx.Commit()
}

func (d *DB) CategoryProperties(ctx context.Context, owner, id int64) ([]store.Property, error) {
	var exists int64
	if err := d.SQL.QueryRowContext(ctx, "SELECT id FROM category WHERE user_id="+d.numbered(1)+" AND id="+d.numbered(2)+" AND deleted_at IS NULL", owner, id).Scan(&exists); err != nil {
		if errors.Is(err, sql.ErrNoRows) {
			return nil, store.ErrNotFound
		}
		return nil, err
	}
	// UNION (not UNION ALL) makes traversal safe even with cyclic legacy data.
	// Use a single recursive query to avoid giant IN lists and SQL parameter limits.
	query := "WITH RECURSIVE tree(id) AS (SELECT id FROM category WHERE user_id=" + d.numbered(1) + " AND id=" + d.numbered(2) + " AND deleted_at IS NULL UNION SELECT c.id FROM category c JOIN tree t ON t.id=c.parent_id WHERE c.user_id=" + d.numbered(1) + " AND c.deleted_at IS NULL) " + propSelect + d.numbered(1) + " AND EXISTS (SELECT 1 FROM item_property ip JOIN item i ON i.id=ip.item_id JOIN tree t ON t.id=i.category_id WHERE ip.property_id=p.id AND i.deleted_at IS NULL AND " + d.visibleItem("i", 1) + ") ORDER BY p.id"
	rows, err := d.SQL.QueryContext(ctx, query, owner, id)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	result := []store.Property{}
	for rows.Next() {
		x, err := scanProperty(rows)
		if err != nil {
			return nil, err
		}
		x.User = nil
		x.ValuesCount = nil
		result = append(result, x)
	}
	return result, rows.Err()
}
