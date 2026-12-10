package sqlstore

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"reflect"
	"strings"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"github.com/google/uuid"
)

var _ store.LabelListRepository = (*DB)(nil)

const labelListSelect = "SELECT l.id,l.user_id,l.title,l.label_preset_id,l.print_all_codes,l.created_at,l.updated_at,u.id,u.name,u.email FROM label_list l LEFT JOIN \"user\" u ON u.id=l.user_id AND u.deleted_at IS NULL WHERE l.deleted_at IS NULL AND l.user_id="

func scanLabelList(s scanner) (store.LabelList, error) {
	var out store.LabelList
	var id int64
	var owner, preset, user sql.NullInt64
	var title string
	var show bool
	var created, updated sql.NullTime
	var name, email sql.NullString
	err := s.Scan(&id, &owner, &title, &preset, &show, &created, &updated, &user, &name, &email)
	if errors.Is(err, sql.ErrNoRows) {
		return out, store.ErrNotFound
	}
	if err != nil {
		return out, err
	}
	out.Data = map[string]any{"id": id, "user_id": intPtr(owner), "title": title, "label_preset_id": intPtr(preset), "print_all_codes": show, "created_at": timePtr(created), "updated_at": timePtr(updated), "label_preset": nil}
	if user.Valid {
		out.Data["user"] = store.UserBrief{ID: user.Int64, Name: name.String, Email: email.String}
	}
	return out, nil
}
func (d *DB) labelList(ctx context.Context, q queryer, actor, id int64) (store.LabelList, error) {
	p := d.numbered
	return scanLabelList(q.QueryRowContext(ctx, labelListSelect+p(1)+" AND l.id="+p(2), actor, id))
}
func (d *DB) hydrateLabelList(ctx context.Context, q rowQuerier, actor int64, x store.LabelList, relations, count, all bool) (store.LabelList, error) {
	var err error
	id := x.Data["id"].(int64)
	x.Relations = relations
	x.All = all
	if ref := x.Data["label_preset_id"].(*int64); ref != nil {
		p := d.numbered
		preset, err := scanPreset(q.QueryRowContext(ctx, strings.Replace(presetSelect(), "p.deleted_at IS NULL AND ", "", 1)+p(1)+" OR p.is_system=true) AND p.id="+p(2), actor, *ref))
		if err == nil {
			var deleted sql.NullTime
			if err = q.QueryRowContext(ctx, "SELECT deleted_at FROM label_preset WHERE id="+d.Placeholder(1), *ref).Scan(&deleted); err != nil {
				return x, err
			}
			preset["deleted"] = deleted.Valid
			delete(preset, "font")
			x.Data["label_preset"] = preset
		} else if !errors.Is(err, store.ErrNotFound) {
			return x, err
		}
	}
	if count {
		var n int64
		if err = q.QueryRowContext(ctx, "SELECT count(*) FROM code WHERE label_list_id="+d.numbered(2)+" AND "+d.visibleCode("code", 1), actor, id).Scan(&n); err != nil {
			return x, err
		}
		x.Data["codes_count"] = n
	}
	if !relations {
		return x, nil
	}
	x.Items = []store.ItemView{}
	x.Stores = []store.Storage{}
	p := d.numbered
	rows, err := q.QueryContext(ctx, itemSelect+"i.deleted_at IS NULL AND "+d.visibleItem("i", 1)+" AND EXISTS(SELECT 1 FROM label_list_m2m_item t WHERE t.item_id=i.id AND t.label_list_id="+p(2)+") ORDER BY i.id", actor, id)
	if err != nil {
		return x, err
	}
	for rows.Next() {
		i, err := scanItem(rows)
		if err != nil {
			rows.Close()
			return x, err
		}
		x.Items = append(x.Items, i)
	}
	err = rows.Err()
	rows.Close()
	if err != nil {
		return x, err
	}
	for n := range x.Items {
		x.Items[n], err = d.hydrateItem(ctx, q, actor, x.Items[n], false)
		if err != nil {
			return x, err
		}
	}
	rows, err = q.QueryContext(ctx, storageSelect+"s.deleted_at IS NULL AND "+d.visibleStore("s", 1)+" AND EXISTS(SELECT 1 FROM label_list_m2m_store t WHERE t.store_id=s.id AND t.label_list_id="+p(2)+") ORDER BY s.id", actor, id)
	if err != nil {
		return x, err
	}
	for rows.Next() {
		s, err := scanStorage(rows)
		if err != nil {
			rows.Close()
			return x, err
		}
		x.Stores = append(x.Stores, s)
	}
	err = rows.Err()
	rows.Close()
	if err != nil {
		return x, err
	}
	for n := range x.Stores {
		x.Stores[n], err = d.hydrateStorage(ctx, q, actor, x.Stores[n])
		if err != nil {
			return x, err
		}
	}
	return x, nil
}
func (d *DB) LabelList(ctx context.Context, actor, id int64) (store.LabelList, error) {
	x, err := d.labelList(ctx, d.SQL, actor, id)
	if err != nil {
		return x, err
	}
	return d.hydrateLabelList(ctx, d.SQL, actor, x, true, true, false)
}
func (d *DB) LabelLists(ctx context.Context, actor, limit, offset int64, all bool) ([]store.LabelList, int64, error) {
	p := d.numbered
	var total int64
	if err := d.SQL.QueryRowContext(ctx, "SELECT count(*) FROM label_list WHERE deleted_at IS NULL AND user_id="+p(1), actor).Scan(&total); err != nil {
		return nil, 0, err
	}
	query := labelListSelect + p(1) + " ORDER BY l.id DESC"
	args := []any{actor}
	if limit > 0 {
		query += " LIMIT " + p(2) + " OFFSET " + p(3)
		args = append(args, limit, offset)
	}
	rows, err := d.SQL.QueryContext(ctx, query, args...)
	if err != nil {
		return nil, 0, err
	}
	defer rows.Close()
	out := []store.LabelList{}
	for rows.Next() {
		x, err := scanLabelList(rows)
		if err != nil {
			return nil, 0, err
		}
		out = append(out, x)
	}
	if err = rows.Err(); err != nil {
		return nil, 0, err
	}
	rows.Close()
	for n := range out {
		out[n], err = d.hydrateLabelList(ctx, d.SQL, actor, out[n], true, true, all)
		if err != nil {
			return nil, 0, err
		}
	}
	return out, total, nil
}
func labelListSnapshot(x store.LabelList) map[string]any {
	m := x.Data
	return map[string]any{"id": m["id"], "user_id": m["user_id"], "title": m["title"], "label_preset_id": m["label_preset_id"], "print_all_codes": m["print_all_codes"], "created_at": dbTimestamp(m["created_at"].(*string)), "updated_at": dbTimestamp(m["updated_at"].(*string)), "deleted_at": nil}
}
func (d *DB) SaveLabelList(ctx context.Context, actor, id int64, patch store.LabelListPatch, ip, agent string) (store.LabelList, error) {
	var empty store.LabelList
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return empty, err
	}
	defer tx.Rollback()
	if err = d.lockStoreTree(ctx, tx); err != nil {
		return empty, err
	}
	p := d.numbered
	created := id == 0
	var before store.LabelList
	if !created {
		before, err = d.labelList(ctx, tx, actor, id)
		if err != nil {
			return empty, err
		}
	}
	if patch.Title != nil {
		var n int64
		if err = tx.QueryRowContext(ctx, "SELECT count(*) FROM label_list WHERE user_id="+p(1)+" AND title="+p(2)+" AND id<>"+p(3)+" AND deleted_at IS NULL", actor, *patch.Title, id).Scan(&n); err != nil {
			return empty, err
		}
		if n > 0 {
			return empty, store.ErrLabelListTitle
		}
	}
	if patch.Preset.Present && patch.Preset.Value != nil {
		if _, err = d.labelPreset(ctx, tx, actor, *patch.Preset.Value); err != nil {
			if errors.Is(err, store.ErrNotFound) {
				return empty, &store.ReferenceError{Field: "label_preset_id", ID: *patch.Preset.Value}
			}
			return empty, err
		}
	}
	if created {
		if patch.Title == nil || patch.Preset.Value == nil {
			return empty, errors.New("missing label list fields")
		}
		show := false
		if patch.PrintAll != nil {
			show = *patch.PrintAll
		}
		query := "INSERT INTO label_list(user_id,title,label_preset_id,print_all_codes,created_at,updated_at) VALUES(" + p(1) + "," + p(2) + "," + p(3) + "," + p(4) + ",CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) RETURNING id"
		if err = tx.QueryRowContext(ctx, query, actor, *patch.Title, *patch.Preset.Value, show).Scan(&id); err != nil {
			return empty, err
		}
	} else {
		fields := []string{}
		args := []any{}
		add := func(k string, v any) { args = append(args, v); fields = append(fields, k+"="+p(len(args))) }
		if patch.Title != nil {
			add("title", *patch.Title)
		}
		if patch.Preset.Present {
			add("label_preset_id", patch.Preset.Value)
		}
		if patch.PrintAll != nil {
			add("print_all_codes", *patch.PrintAll)
		}
		if len(args) > 0 {
			args = append(args, id)
			if _, err = tx.ExecContext(ctx, "UPDATE label_list SET "+strings.Join(fields, ",")+",updated_at=CURRENT_TIMESTAMP WHERE id="+p(len(args)), args...); err != nil {
				return empty, err
			}
		}
	}
	x, err := d.labelList(ctx, tx, actor, id)
	if err != nil {
		return empty, err
	}
	if created {
		if err = d.entityAudit(ctx, tx, "label_list", "created", actor, &actor, id, ip, agent, map[string]any{"snapshot": labelListSnapshot(x)}); err != nil {
			return empty, err
		}
	} else {
		a, b := labelListSnapshot(before), labelListSnapshot(x)
		changes := map[string]any{}
		for _, k := range []string{"title", "label_preset_id", "print_all_codes"} {
			if !reflect.DeepEqual(a[k], b[k]) {
				changes[k] = []any{a[k], b[k]}
			}
		}
		if len(changes) > 0 {
			if a["updated_at"] != b["updated_at"] {
				changes["updated_at"] = []any{a["updated_at"], b["updated_at"]}
			}
			if err = d.entityAudit(ctx, tx, "label_list", "updated", actor, &actor, id, ip, agent, map[string]any{"changes": changes}); err != nil {
				return empty, err
			}
		}
	}
	x, err = d.hydrateLabelList(ctx, tx, actor, x, true, !created, false)
	if err != nil {
		return empty, err
	}
	return x, tx.Commit()
}
func (d *DB) BlankLabelList(ctx context.Context, actor, presetID int64, ip, agent string) (store.LabelList, error) {
	var empty store.LabelList
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return empty, err
	}
	defer tx.Rollback()
	if err = d.lockStoreTree(ctx, tx); err != nil {
		return empty, err
	}
	preset, err := d.labelPreset(ctx, tx, actor, presetID)
	if err != nil {
		return empty, err
	}
	count := preset["labels_per_sheet"].(int64)
	if count < 1 || count > 10000 {
		return empty, store.ErrLabelCount
	}
	p := d.numbered
	var id int64
	tmp, err := uuid.NewRandom()
	if err != nil {
		return empty, err
	}
	stmt := "INSERT INTO label_list(user_id,title,label_preset_id,created_at,updated_at) VALUES(" + p(1) + "," + p(2) + "," + p(3) + ",CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) RETURNING id"
	if err = tx.QueryRowContext(ctx, stmt, actor, "tmp-"+tmp.String(), presetID).Scan(&id); err != nil {
		return empty, err
	}
	for start := int64(0); start < count; start += 200 {
		args := []any{}
		values := []string{}
		for n := start; n < min(start+200, count); n++ {
			u, err := uuid.NewV7()
			if err != nil {
				return empty, err
			}
			i := len(args)
			args = append(args, strings.ReplaceAll(u.String(), "-", ""), actor, id)
			values = append(values, "("+p(i+1)+","+p(i+2)+","+p(i+3)+",CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)")
		}
		if _, err = tx.ExecContext(ctx, "INSERT INTO code(code,user_id,label_list_id,created_at,updated_at) VALUES "+strings.Join(values, ","), args...); err != nil {
			return empty, err
		}
	}
	title := fmt.Sprintf("Безымянные этикетки %d", id)
	if _, err = tx.ExecContext(ctx, "UPDATE label_list SET title="+p(1)+",updated_at=CURRENT_TIMESTAMP WHERE id="+p(2), title, id); err != nil {
		return empty, err
	}
	x, err := d.labelList(ctx, tx, actor, id)
	if err != nil {
		return empty, err
	}
	if err = d.entityAudit(ctx, tx, "label_list", "created", actor, &actor, id, ip, agent, map[string]any{"snapshot": labelListSnapshot(x)}); err != nil {
		return empty, err
	}
	x, err = d.hydrateLabelList(ctx, tx, actor, x, false, true, false)
	if err != nil {
		return empty, err
	}
	return x, tx.Commit()
}
func (d *DB) DeleteLabelList(ctx context.Context, actor, id int64, ip, agent string) error {
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if err = d.lockStoreTree(ctx, tx); err != nil {
		return err
	}
	x, err := d.labelList(ctx, tx, actor, id)
	if err != nil {
		return err
	}
	if _, err = tx.ExecContext(ctx, "UPDATE label_list SET deleted_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE id="+d.Placeholder(1), id); err != nil {
		return err
	}
	if err = d.entityAudit(ctx, tx, "label_list", "deleted", actor, &actor, id, ip, agent, map[string]any{"snapshot": labelListSnapshot(x)}); err != nil {
		return err
	}
	return tx.Commit()
}
func (d *DB) ChangeLabelListLink(ctx context.Context, actor, id int64, entity string, entityID int64, attach bool) error {
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if err = d.lockStoreTree(ctx, tx); err != nil {
		return err
	}
	if _, err = d.labelList(ctx, tx, actor, id); err != nil {
		return err
	}
	switch entity {
	case "item":
		_, err = d.item(ctx, tx, actor, entityID)
	case "store":
		_, err = d.storage(ctx, tx, actor, entityID, false)
	default:
		return errors.New("invalid label entity")
	}
	if err != nil {
		return err
	}
	p := d.numbered
	table := "label_list_m2m_" + entity
	key := entity + "_id"
	query := "DELETE FROM " + table + " WHERE label_list_id=" + p(1) + " AND " + key + "=" + p(2)
	if attach {
		query = "INSERT INTO " + table + "(label_list_id," + key + ",created_at,updated_at) VALUES(" + p(1) + "," + p(2) + ",CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) ON CONFLICT(label_list_id," + key + ") DO NOTHING"
	}
	if _, err = tx.ExecContext(ctx, query, id, entityID); err != nil {
		return err
	}
	return tx.Commit()
}
