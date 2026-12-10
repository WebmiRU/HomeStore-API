package sqlstore

import (
	"context"
	"database/sql"
	"slices"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
)

var _ store.ContentsRepository = (*DB)(nil)

func contentsImage(images []store.Image) map[string]any {
	if len(images) == 0 {
		return nil
	}
	x := images[0]
	return map[string]any{"id": x.ID, "url": x.URL, "sha256": x.SHA256, "alt": x.Alt, "original_name": x.OriginalName, "mime": x.MIME, "width": x.Width, "height": x.Height, "thumbs": x.Thumbs}
}
func contentsNode(id int64, title, kind string, deleted bool) store.ContentsNode {
	return store.ContentsNode{ID: id, Title: title, Kind: kind, Deleted: deleted, Items: []store.ContentsItem{}, Children: []store.ContentsNode{}}
}

// Load first images for all visible nodes in one query. A window function
// selects the first pivot by weight, then image id, matching legacy ordering.
func (d *DB) contentsImages(ctx context.Context, q rowQuerier, entity, selection string, args ...any) (map[int64]map[string]any, error) {
	table := "image_m2m_" + entity
	key := entity + "_id"
	query := "WITH targets AS (" + selection + "), ranked AS (SELECT p.*,row_number() OVER(PARTITION BY p." + key + " ORDER BY p.weight,p.image_id) AS rn FROM " + table + " p JOIN targets t ON t.id=p." + key + ") SELECT p." + key + ",i.id,i.path,i.sha256,p.alt,i.original_name,i.mime,i.width,i.height FROM ranked p JOIN image i ON i.id=p.image_id WHERE p.rn=1"
	rows, err := q.QueryContext(ctx, query, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := map[int64]map[string]any{}
	for rows.Next() {
		var target int64
		var x store.Image
		var path string
		var alt, name, mime sql.NullString
		var width, height sql.NullInt64
		if err = rows.Scan(&target, &x.ID, &path, &x.SHA256, &alt, &name, &mime, &width, &height); err != nil {
			return nil, err
		}
		x.URL = imageURL(path)
		x.Alt = stringPtr(alt)
		x.OriginalName = stringPtr(name)
		x.MIME = stringPtr(mime)
		x.Width = intPtr(width)
		x.Height = intPtr(height)
		if width.Valid && height.Valid && mime.String != "image/svg+xml" {
			x.Thumbs = map[string]int64{"cover": min(width.Int64, height.Int64), "contain": max(width.Int64, height.Int64)}
		}
		out[target] = contentsImage([]store.Image{x})
	}
	return out, rows.Err()
}
func (d *DB) contentsItems(ctx context.Context, q rowQuerier, actor, id int64) ([]store.ContentsItem, error) {
	selection := "SELECT i.id FROM item i WHERE i.store_id=" + d.numbered(2) + " AND i.deleted_at IS NULL AND " + d.visibleItem("i", 1)
	rows, err := q.QueryContext(ctx, "SELECT i.id,i.title FROM item i JOIN ("+selection+") t ON t.id=i.id ORDER BY i.title,i.id", actor, id)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := []store.ContentsItem{}
	for rows.Next() {
		var x store.ContentsItem
		if err = rows.Scan(&x.ID, &x.Title); err != nil {
			return nil, err
		}
		out = append(out, x)
	}
	if err = rows.Err(); err != nil {
		return nil, err
	}
	rows.Close()
	images, err := d.contentsImages(ctx, q, "item", selection, actor, id)
	if err != nil {
		return nil, err
	}
	for i := range out {
		out[i].Image = images[out[i].ID]
	}
	return out, nil
}
func (d *DB) ContentsItems(ctx context.Context, actor, id int64) ([]store.ContentsItem, error) {
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return nil, err
	}
	defer tx.Rollback()
	s, err := d.storage(ctx, tx, actor, id, false)
	if err != nil {
		return nil, err
	}
	rights, err := d.storageRights(ctx, tx, actor, s)
	if err != nil {
		return nil, err
	}
	if !slices.Contains(rights, "view") {
		return nil, store.ErrForbidden
	}
	out, err := d.contentsItems(ctx, tx, actor, id)
	if err != nil {
		return nil, err
	}
	return out, tx.Commit()
}
func (d *DB) Contents(ctx context.Context, actor, id int64, warehouse bool) (store.ContentsNode, error) {
	var root store.ContentsNode
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return root, err
	}
	defer tx.Rollback()
	visible := d.visibleStore("s", 1)
	seed := "SELECT s.id FROM store s WHERE s.id=" + d.numbered(2) + " AND " + visible
	if warehouse {
		w, err := d.warehouse(ctx, tx, actor, id, false, true)
		if err != nil {
			return root, err
		}
		rights, err := d.rightsForWarehouse(ctx, tx, actor, w.ID, w.UserID)
		if err != nil {
			return root, err
		}
		if !slices.Contains(rights, "edit") {
			return root, store.ErrForbidden
		}
		root = contentsNode(id, w.Title, "warehouse", false)
		images, err := d.imagesFor(ctx, tx, "warehouse", id)
		if err != nil {
			return root, err
		}
		root.Image = contentsImage(images)
		seed = "SELECT s.id FROM store s WHERE s.warehouse_id=" + d.numbered(2) + " AND s.deleted_at IS NULL AND " + visible
	} else {
		s, err := d.storage(ctx, tx, actor, id, false)
		if err != nil {
			return root, err
		}
		rights, err := d.storageRights(ctx, tx, actor, s)
		if err != nil {
			return root, err
		}
		if !slices.Contains(rights, "view") {
			return root, store.ErrForbidden
		}
		root = contentsNode(id, s.Title, "store", false)
	}
	// UNION deduplicates legacy cycles. Scope every step independently.
	tree := "WITH RECURSIVE tree(id) AS (" + seed + " UNION SELECT s.id FROM store s JOIN tree t ON s.parent_id=t.id WHERE " + visible + ") "
	selection := tree + "SELECT id FROM tree"
	rows, err := tx.QueryContext(ctx, tree+"SELECT s.id,s.title,s.parent_id,s.deleted_at FROM store s JOIN tree t ON t.id=s.id ORDER BY s.id", actor, id)
	if err != nil {
		return root, err
	}
	defer rows.Close()
	nodes := map[int64]store.ContentsNode{}
	parents := map[int64]int64{}
	ordered := []int64{}
	for rows.Next() {
		var n int64
		var title string
		var parent sql.NullInt64
		var deleted sql.NullTime
		if err = rows.Scan(&n, &title, &parent, &deleted); err != nil {
			return root, err
		}
		nodes[n] = contentsNode(n, title, "store", deleted.Valid)
		ordered = append(ordered, n)
		if parent.Valid {
			parents[n] = parent.Int64
		}
	}
	if err = rows.Err(); err != nil {
		return root, err
	}
	rows.Close()
	images, err := d.contentsImages(ctx, tx, "store", selection, actor, id)
	if err != nil {
		return root, err
	}
	itemSelection := tree + "SELECT i.id FROM item i JOIN tree t ON t.id=i.store_id WHERE i.deleted_at IS NULL AND " + d.visibleItem("i", 1)
	rows, err = tx.QueryContext(ctx, "SELECT i.id,i.title,i.store_id FROM item i JOIN ("+itemSelection+") t ON t.id=i.id ORDER BY i.title,i.id", actor, id)
	if err != nil {
		return root, err
	}
	type located struct {
		x  store.ContentsItem
		id int64
	}
	items := []located{}
	for rows.Next() {
		var x located
		if err = rows.Scan(&x.x.ID, &x.x.Title, &x.id); err != nil {
			rows.Close()
			return root, err
		}
		items = append(items, x)
	}
	err = rows.Err()
	rows.Close()
	if err != nil {
		return root, err
	}
	itemImages, err := d.contentsImages(ctx, tx, "item", itemSelection, actor, id)
	if err != nil {
		return root, err
	}
	for _, x := range items {
		n := nodes[x.id]
		n.ItemsCount++
		if len(n.Items) < 20 {
			x.x.Image = itemImages[x.x.ID]
			n.Items = append(n.Items, x.x)
		}
		nodes[x.id] = n
	}
	children := map[int64][]int64{}
	roots := []int64{}
	for _, n := range ordered {
		if _, ok := nodes[parents[n]]; ok {
			children[parents[n]] = append(children[parents[n]], n)
		} else {
			roots = append(roots, n)
		}
	}
	visited := map[int64]bool{}
	var assemble func(int64) (store.ContentsNode, bool)
	assemble = func(id int64) (store.ContentsNode, bool) {
		n, ok := nodes[id]
		if !ok || visited[id] {
			return n, false
		}
		visited[id] = true
		n.Image = images[id]
		n.ItemsHidden = n.ItemsCount - len(n.Items)
		n.ItemsTotal = n.ItemsCount
		for _, c := range children[id] {
			if child, ok := assemble(c); ok {
				n.Children = append(n.Children, child)
				n.ItemsTotal += child.ItemsTotal
			}
		}
		return n, true
	}
	if warehouse {
		for _, id := range roots {
			if n, ok := assemble(id); ok {
				root.Children = append(root.Children, n)
				root.ItemsTotal += n.ItemsTotal
			}
		}
		// Corrupt legacy cycles have no natural root. Show each remaining
		// component once instead of looping or silently losing its contents.
		for _, id := range ordered {
			if n, ok := assemble(id); ok {
				root.Children = append(root.Children, n)
				root.ItemsTotal += n.ItemsTotal
			}
		}
	} else {
		if n, ok := assemble(id); ok {
			root = n
		}
	}
	return root, tx.Commit()
}
