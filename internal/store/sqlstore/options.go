package sqlstore

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"net"
	"slices"
	"strings"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
)

var _ store.OptionRepository = (*DB)(nil)

func cleanKeys(raw string) ([]string, error) {
	var values []any
	if err := json.Unmarshal([]byte(raw), &values); err != nil {
		return nil, err
	}
	out := []string{}
	for _, x := range values {
		if s, ok := x.(string); ok {
			v := strings.TrimSpace(s)
			if v != "" && !slices.Contains(out, v) {
				out = append(out, v)
			}
		}
	}
	return out, nil
}
func (d *DB) options(ctx context.Context, q queryer, owner int64) (store.Options, error) {
	o := store.Defaults()
	var order, hidden string
	err := q.QueryRowContext(ctx, "SELECT menu_order,menu_hidden,operation_mode,locale,link_click,remember_operation_mode,theme,accent FROM option WHERE user_id="+d.Placeholder(1), owner).Scan(&order, &hidden, &o.OperationMode, &o.Locale, &o.LinkClick, &o.RememberOperationMode, &o.Theme, &o.Accent)
	if errors.Is(err, sql.ErrNoRows) {
		return o, nil
	}
	if err != nil {
		return o, err
	}
	if o.MenuOrder, err = cleanKeys(order); err != nil {
		return o, err
	}
	if o.MenuHidden, err = cleanKeys(hidden); err != nil {
		return o, err
	}
	if o.OperationMode == "" {
		o.OperationMode = "search"
	}
	if !slices.Contains([]string{"ru", "en"}, o.Locale) {
		o.Locale = "ru"
	}
	if !slices.Contains([]string{"navigate", "filter"}, o.LinkClick) {
		o.LinkClick = "navigate"
	}
	if !slices.Contains([]string{"dark", "light", "system"}, o.Theme) {
		o.Theme = "dark"
	}
	if !slices.Contains([]string{"green", "purple", "blue", "amber", "red", "teal", "pink", "slate"}, o.Accent) {
		o.Accent = "green"
	}
	return o, nil
}
func (d *DB) Options(ctx context.Context, owner int64) (store.Options, error) {
	return d.options(ctx, d.SQL, owner)
}
func (d *DB) SaveOptions(ctx context.Context, owner int64, patch store.OptionPatch, ip, agent string) (store.Options, error) {
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return store.Options{}, err
	}
	defer tx.Rollback()
	p := d.Placeholder
	// Serialize changes for this owner on PostgreSQL. SQLite has one writer;
	// concurrent callers of this process use its single database connection.
	if d.dialect == store.Postgres {
		var id int64
		if err = tx.QueryRowContext(ctx, "SELECT id FROM \"user\" WHERE id="+p(1)+" AND deleted_at IS NULL FOR UPDATE", owner).Scan(&id); err != nil {
			return store.Options{}, err
		}
	}
	before, err := d.options(ctx, tx, owner)
	if err != nil {
		return before, err
	}
	after := before.Merge(patch)
	order, err := json.Marshal(after.MenuOrder)
	if err != nil {
		return after, err
	}
	hidden, err := json.Marshal(after.MenuHidden)
	if err != nil {
		return after, err
	}
	q := "INSERT INTO option (user_id,menu_order,menu_hidden,operation_mode,locale,link_click,remember_operation_mode,theme,accent,created_at,updated_at) VALUES (" + p(1) + "," + p(2) + "," + p(3) + "," + p(4) + "," + p(5) + "," + p(6) + "," + p(7) + "," + p(8) + "," + p(9) + ",CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) ON CONFLICT(user_id) DO UPDATE SET menu_order=excluded.menu_order,menu_hidden=excluded.menu_hidden,operation_mode=excluded.operation_mode,locale=excluded.locale,link_click=excluded.link_click,remember_operation_mode=excluded.remember_operation_mode,theme=excluded.theme,accent=excluded.accent,updated_at=CURRENT_TIMESTAMP"
	if _, err = tx.ExecContext(ctx, q, owner, string(order), string(hidden), after.OperationMode, after.Locale, after.LinkClick, after.RememberOperationMode, after.Theme, after.Accent); err != nil {
		return after, err
	}
	changed := before.Changed(after)
	if len(changed) > 0 {
		data, err := json.Marshal(map[string]any{"changed": changed, "entity_type": "user", "entity_id": owner})
		if err != nil {
			return after, err
		}
		var address any
		if net.ParseIP(ip) != nil {
			address = ip
		}
		r := []rune(agent)
		if len(r) > 512 {
			agent = string(r[:512])
		}
		ipParam := p(6)
		if d.dialect == store.Postgres {
			ipParam = "CAST(" + ipParam + " AS text)::inet"
		}
		q = "INSERT INTO audit_log(actor_id,owner_id,target_user_id,action,payload,client_ip,user_agent,created_at) VALUES (" + p(1) + "," + p(2) + "," + p(3) + "," + p(4) + "," + p(5) + "," + ipParam + "," + p(7) + ",CURRENT_TIMESTAMP)"
		if _, err = tx.ExecContext(ctx, q, owner, owner, owner, "option.updated", string(data), address, agent); err != nil {
			return after, err
		}
	}
	return after, tx.Commit()
}
