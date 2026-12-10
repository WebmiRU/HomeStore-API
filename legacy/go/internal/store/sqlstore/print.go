package sqlstore

import (
	"context"
	"encoding/json"
	"errors"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/labelpdf"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"net"
	"strings"
	"time"
)

var _ store.PrintRepository = (*DB)(nil)

func (d *DB) LabelPrintJob(ctx context.Context, actor, id int64) (store.PrintJob, error) {
	var out store.PrintJob
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return out, err
	}
	defer tx.Rollback()
	if err = d.lockStoreTree(ctx, tx); err != nil {
		return out, err
	}
	l, err := d.labelList(ctx, tx, actor, id)
	if err != nil {
		return out, err
	}
	ref := l.Data["label_preset_id"].(*int64)
	if ref == nil {
		return out, store.ErrPrintPreset
	}
	p := d.numbered
	out.Options, err = scanPreset(tx.QueryRowContext(ctx, strings.Replace(presetSelect(), "p.deleted_at IS NULL AND ", "", 1)+p(1)+" OR p.is_system=true) AND p.id="+p(2), actor, *ref))
	if errors.Is(err, store.ErrNotFound) {
		return out, store.ErrPrintPreset
	}
	if err != nil {
		return out, err
	}
	out.Title = l.Data["title"].(string)
	all := l.Data["print_all_codes"].(bool)
	// Query the codes directly, so printing does not hydrate image or stock
	// details for thousands of selected items.
	q := "SELECT c.code,COALESCE(NULLIF(i.title_print,''),i.title) FROM item i JOIN label_list_m2m_item t ON t.item_id=i.id JOIN code c ON c.item_id=i.id WHERE t.label_list_id=" + p(2) + " AND i.deleted_at IS NULL AND " + d.visibleItem("i", 1)
	if !all {
		q += " AND c.id=(SELECT c2.id FROM code c2 WHERE c2.item_id=i.id ORDER BY c2.sort,c2.id LIMIT 1)"
	}
	q += " ORDER BY i.id,c.sort,c.id LIMIT 10001"
	read := func(q string, args ...any) error {
		rows, err := tx.QueryContext(ctx, q, args...)
		if err != nil {
			return err
		}
		defer rows.Close()
		for rows.Next() {
			var l labelpdf.Label
			if err = rows.Scan(&l.Code, &l.Title); err != nil {
				return err
			}
			out.Labels = append(out.Labels, l)
			if len(out.Labels) > 10000 {
				return store.ErrLabelCount
			}
		}
		return rows.Err()
	}
	if err = read(q, actor, id); err != nil {
		return out, err
	}
	q = "SELECT c.code,COALESCE(NULLIF(s.title_print,''),s.title) FROM store s JOIN label_list_m2m_store t ON t.store_id=s.id JOIN code c ON c.id=(SELECT c2.id FROM code c2 WHERE c2.store_id=s.id ORDER BY c2.sort,c2.id LIMIT 1) WHERE t.label_list_id=" + p(2) + " AND s.deleted_at IS NULL AND " + d.visibleStore("s", 1) + " ORDER BY s.id LIMIT 10001"
	if err = read(q, actor, id); err != nil {
		return out, err
	}
	if err = read("SELECT c.code,'' FROM code c WHERE c.label_list_id="+p(2)+" AND "+d.visibleCode("c", 1)+" ORDER BY c.id LIMIT 10001", actor, id); err != nil {
		return out, err
	}
	if len(out.Labels) == 0 {
		return out, store.ErrPrintEmpty
	}
	return out, tx.Commit()
}
func (d *DB) OrphanPrintJob(ctx context.Context, actor int64, days int, now time.Time) (store.PrintJob, error) {
	var out store.PrintJob
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return out, err
	}
	defer tx.Rollback()
	p := d.numbered
	where := d.orphanWhere(1)
	args := []any{actor}
	if days > 0 {
		where += " AND created_at<" + p(2)
		args = append(args, ageCutoff(now, days))
	}
	if err = tx.QueryRowContext(ctx, "SELECT count(*) FROM code WHERE "+where, args...).Scan(&out.Total); err != nil {
		return out, err
	}
	rows, err := tx.QueryContext(ctx, "SELECT code FROM code WHERE "+where+" ORDER BY id LIMIT 2000", args...)
	if err != nil {
		return out, err
	}
	for rows.Next() {
		var l labelpdf.Label
		if err = rows.Scan(&l.Code); err != nil {
			rows.Close()
			return out, err
		}
		out.Labels = append(out.Labels, l)
	}
	err = rows.Err()
	rows.Close()
	if err != nil {
		return out, err
	}
	if len(out.Labels) == 0 {
		return out, store.ErrPrintEmpty
	}
	out.Options, err = scanPreset(tx.QueryRowContext(ctx, presetSelect()+p(1)+" OR p.is_system=true) ORDER BY p.is_system DESC,p.id LIMIT 1", actor))
	if errors.Is(err, store.ErrNotFound) {
		out.Options = nil
	} else if err != nil {
		return out, err
	}
	return out, tx.Commit()
}
func (d *DB) RecordLabelPrint(ctx context.Context, actor int64, count int, ip, agent string) error {
	data, err := json.Marshal(map[string]int{"count": count})
	if err != nil {
		return err
	}
	var address any
	if net.ParseIP(ip) != nil {
		address = ip
	}
	runes := []rune(agent)
	if len(runes) > 512 {
		agent = string(runes[:512])
	}
	p := d.numbered
	ipParam := p(3)
	if d.dialect == store.Postgres {
		ipParam = "CAST(" + ipParam + " AS text)::inet"
	}
	_, err = d.SQL.ExecContext(ctx, "INSERT INTO audit_log(actor_id,owner_id,action,payload,client_ip,user_agent,created_at) VALUES ("+p(1)+","+p(1)+",'label.generate',"+p(2)+","+ipParam+","+p(4)+",CURRENT_TIMESTAMP)", actor, string(data), address, agent)
	return err
}
