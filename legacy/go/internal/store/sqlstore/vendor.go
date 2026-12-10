package sqlstore

import (
	"context"
	"database/sql"
	"errors"
	"reflect"
	"strings"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"github.com/jackc/pgx/v5/pgconn"
	"modernc.org/sqlite"
)

var _ store.VendorRepository = (*DB)(nil)

const vendorSelect = "SELECT v.id,v.user_id,v.title,v.description,v.logo_id,v.created_at,v.updated_at,u.id,u.name,u.email,i.path,i.sha256,i.width,i.height,i.mime FROM vendor v JOIN \"user\" u ON u.id=v.user_id LEFT JOIN image i ON i.id=v.logo_id WHERE v.deleted_at IS NULL AND u.deleted_at IS NULL AND v.user_id="

func scanVendor(s scanner) (store.Vendor, error) {
	var v store.Vendor
	var u store.UserBrief
	var description, path, sha, mime sql.NullString
	var logo, width, height sql.NullInt64
	var created, updated sql.NullTime
	err := s.Scan(&v.ID, &v.UserID, &v.Title, &description, &logo, &created, &updated, &u.ID, &u.Name, &u.Email, &path, &sha, &width, &height, &mime)
	if errors.Is(err, sql.ErrNoRows) {
		return v, store.ErrNotFound
	}
	if err != nil {
		return v, err
	}
	v.User = &u
	v.Description = stringPtr(description)
	v.LogoID = intPtr(logo)
	v.CreatedAt = timePtr(created)
	v.UpdatedAt = timePtr(updated)
	v.LogoSHA = stringPtr(sha)
	v.LogoWidth = intPtr(width)
	v.LogoHeight = intPtr(height)
	if path.Valid {
		x := imageURL(path.String)
		v.LogoURL = &x
	}
	if width.Valid && height.Valid && mime.String != "image/svg+xml" {
		v.LogoThumbs = map[string]int64{"cover": min(width.Int64, height.Int64), "contain": max(width.Int64, height.Int64)}
	}
	return v, nil
}
func (d *DB) vendor(ctx context.Context, q queryer, owner, id int64, lock bool) (store.Vendor, error) {
	stmt := vendorSelect + d.Placeholder(1) + " AND v.id=" + d.Placeholder(2)
	if lock && d.dialect == store.Postgres {
		stmt += " FOR UPDATE OF v"
	}
	return scanVendor(q.QueryRowContext(ctx, stmt, owner, id))
}
func (d *DB) Vendor(ctx context.Context, owner, id int64) (store.Vendor, error) {
	return d.vendor(ctx, d.SQL, owner, id, false)
}
func (d *DB) Vendors(ctx context.Context, owner, limit, offset int64) ([]store.Vendor, int64, error) {
	p := d.Placeholder
	var total int64
	if err := d.SQL.QueryRowContext(ctx, "SELECT count(*) FROM vendor WHERE user_id="+p(1)+" AND deleted_at IS NULL", owner).Scan(&total); err != nil {
		return nil, 0, err
	}
	stmt := vendorSelect + p(1) + " ORDER BY v.title,v.id"
	args := []any{owner}
	if limit > 0 {
		stmt += " LIMIT " + p(2) + " OFFSET " + p(3)
		args = append(args, limit, offset)
	}
	rows, err := d.SQL.QueryContext(ctx, stmt, args...)
	if err != nil {
		return nil, 0, err
	}
	defer rows.Close()
	result := []store.Vendor{}
	for rows.Next() {
		v, err := scanVendor(rows)
		if err != nil {
			return nil, 0, err
		}
		if limit == 0 {
			v.User = nil
		}
		result = append(result, v)
	}
	return result, total, rows.Err()
}
func duplicateVendor(err error) error {
	var pg *pgconn.PgError
	if errors.As(err, &pg) && pg.Code == "23505" && pg.ConstraintName == "vendor_user_id_title_unique" {
		return store.ErrDuplicateVendor
	}
	var sq *sqlite.Error
	if errors.As(err, &sq) && sq.Code() == 2067 && strings.Contains(err.Error(), "vendor.user_id, vendor.title") {
		return store.ErrDuplicateVendor
	}
	return err
}
func vendorSnapshot(v store.Vendor, deleted bool) map[string]any {
	m := map[string]any{"id": v.ID, "user_id": v.UserID, "title": v.Title, "description": v.Description, "logo_id": v.LogoID, "created_at": dbTimestamp(v.CreatedAt), "updated_at": dbTimestamp(v.UpdatedAt)}
	if deleted {
		m["deleted_at"] = nil
	}
	return m
}
func (d *DB) SaveVendor(ctx context.Context, owner, id int64, patch store.VendorPatch, ip, agent string) (store.Vendor, error) {
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return store.Vendor{}, err
	}
	defer tx.Rollback()
	p := d.Placeholder
	now := nowSQL()
	if id == 0 {
		if patch.Title == nil {
			return store.Vendor{}, errors.New("missing title")
		}
		q := "INSERT INTO vendor(user_id,title,description,created_at,updated_at) VALUES (" + p(1) + "," + p(2) + "," + p(3) + "," + p(4) + "," + p(5) + ") RETURNING id"
		if err = tx.QueryRowContext(ctx, q, owner, *patch.Title, patch.Description, now, now).Scan(&id); err != nil {
			return store.Vendor{}, duplicateVendor(err)
		}
		v, err := d.vendor(ctx, tx, owner, id, false)
		if err != nil {
			return v, err
		}
		if err = d.entityAudit(ctx, tx, "vendor", "created", owner, &owner, id, ip, agent, map[string]any{"snapshot": vendorSnapshot(v, false)}); err != nil {
			return v, err
		}
		return v, tx.Commit()
	}
	before, err := d.vendor(ctx, tx, owner, id, true)
	if err != nil {
		return before, err
	}
	v := before
	if patch.Title != nil {
		v.Title = *patch.Title
	}
	if patch.DescriptionPresent {
		v.Description = patch.Description
	}
	changes := map[string]any{}
	if v.Title != before.Title {
		changes["title"] = []any{before.Title, v.Title}
	}
	if !reflect.DeepEqual(v.Description, before.Description) {
		changes["description"] = []any{before.Description, v.Description}
	}
	if len(changes) == 0 {
		return before, tx.Commit()
	}
	q := "UPDATE vendor SET title=" + p(1) + ",description=" + p(2) + ",updated_at=" + p(3) + " WHERE id=" + p(4) + " AND user_id=" + p(5) + " AND deleted_at IS NULL"
	if _, err = tx.ExecContext(ctx, q, v.Title, v.Description, now, id, owner); err != nil {
		return v, duplicateVendor(err)
	}
	v, err = d.vendor(ctx, tx, owner, id, false)
	if err != nil {
		return v, err
	}
	if dbTimestamp(v.UpdatedAt) != dbTimestamp(before.UpdatedAt) {
		changes["updated_at"] = []any{dbTimestamp(before.UpdatedAt), dbTimestamp(v.UpdatedAt)}
	}
	if err = d.entityAudit(ctx, tx, "vendor", "updated", owner, &owner, id, ip, agent, map[string]any{"changes": changes}); err != nil {
		return v, err
	}
	return v, tx.Commit()
}
func (d *DB) DeleteVendor(ctx context.Context, owner, id int64, ip, agent string) error {
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	v, err := d.vendor(ctx, tx, owner, id, true)
	if err != nil {
		return err
	}
	now := nowSQL()
	p := d.Placeholder
	if _, err = tx.ExecContext(ctx, "UPDATE vendor SET deleted_at="+p(1)+",updated_at="+p(2)+" WHERE id="+p(3)+" AND user_id="+p(4), now, now, id, owner); err != nil {
		return err
	}
	if err = d.entityAudit(ctx, tx, "vendor", "deleted", owner, &owner, id, ip, agent, map[string]any{"snapshot": vendorSnapshot(v, true)}); err != nil {
		return err
	}
	// Keep the referenced blob until the shared image lifecycle is ported.
	return tx.Commit()
}
