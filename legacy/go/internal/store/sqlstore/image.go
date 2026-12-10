package sqlstore

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/media"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"net"
	"os"
	"slices"
	"strings"
)

var _ store.ImageRepository = (*DB)(nil)

func (d *DB) SetBlobs(b media.Blobs) { d.blobs = b }

func (d *DB) imageTarget(ctx context.Context, tx *sql.Tx, actor int64, entity string, id int64) (*int64, string, error) {
	var owner *int64
	var title string
	var rights []string
	var err error
	switch entity {
	case "warehouse":
		var x store.Warehouse
		x, err = d.warehouse(ctx, tx, actor, id, true, true)
		if err != nil {
			return nil, "", err
		}
		owner, title = x.UserID, x.Title
		rights, err = d.rightsForWarehouse(ctx, tx, actor, id, owner)
	case "store":
		var x store.Storage
		x, err = d.storage(ctx, tx, actor, id, false)
		if err != nil {
			return nil, "", err
		}
		owner, title = x.UserID, x.Title
		rights, err = d.storageRights(ctx, tx, actor, x)
	case "item":
		var x store.ItemView
		x, err = d.item(ctx, tx, actor, id)
		if err != nil {
			return nil, "", err
		}
		owner, title = x.OwnerID, x.Title
		rights, err = d.itemRights(ctx, tx, actor, x)
	case "category":
		var x store.Category
		x, err = d.category(ctx, tx, actor, id)
		if err != nil {
			return nil, "", err
		}
		owner, title = &x.UserID, x.Title
		rights = store.FullRights()
	default:
		return nil, "", store.ErrNotFound
	}
	if err != nil {
		return nil, "", err
	}
	if !slices.Contains(rights, "edit") {
		return nil, "", store.ErrForbidden
	}
	return owner, title, nil
}

func (d *DB) imageAudit(ctx context.Context, tx *sql.Tx, actor int64, owner *int64, entity string, id int64, action, ip, agent string, data map[string]any) error {
	if !slices.Contains([]string{"item", "store", "warehouse", "category"}, entity) {
		return store.ErrNotFound
	}
	data["entity_type"] = entity
	data["entity_id"] = id
	raw, err := json.Marshal(data)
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
	_, err = tx.ExecContext(ctx, "INSERT INTO audit_log(actor_id,owner_id,"+entity+"_id,action,payload,client_ip,user_agent,created_at) VALUES ("+p(1)+","+p(2)+","+p(3)+","+p(4)+","+p(5)+","+ipParam+","+p(7)+",CURRENT_TIMESTAMP)", actor, owner, id, action, string(raw), address, agent)
	return err
}
func (d *DB) imageByHash(ctx context.Context, q queryer, hash string) (store.Image, string, error) {
	var x store.Image
	var path string
	var original, mime sql.NullString
	var width, height, size sql.NullInt64
	var created sql.NullTime
	err := q.QueryRowContext(ctx, "SELECT id,COALESCE(path,''),sha256,original_name,mime,width,height,size,created_at FROM image WHERE sha256="+d.Placeholder(1), hash).Scan(&x.ID, &path, &x.SHA256, &original, &mime, &width, &height, &size, &created)
	if errors.Is(err, sql.ErrNoRows) {
		return x, "", store.ErrNotFound
	}
	if err != nil {
		return x, "", err
	}
	x.URL = imageURL(path)
	x.OriginalName = stringPtr(original)
	x.MIME = stringPtr(mime)
	x.Width = intPtr(width)
	x.Height = intPtr(height)
	x.Size = intPtr(size)
	x.CreatedAt = timePtr(created)
	if width.Valid && height.Valid && mime.String != "image/svg+xml" {
		x.Thumbs = map[string]int64{"cover": min(width.Int64, height.Int64), "contain": max(width.Int64, height.Int64)}
	}
	return x, path, nil
}
func (d *DB) persistImage(ctx context.Context, tx *sql.Tx, name string, data []byte) (store.Image, error) {
	var x store.Image
	if d.blobs == nil {
		return x, errors.New("image storage unavailable")
	}
	meta, err := media.Inspect(data)
	if err != nil {
		return x, err
	}
	p := d.Placeholder
	stmt := "INSERT INTO image(path,sha256,mime,width,height,original_name,size,created_at,updated_at) VALUES (" + p(1) + "," + p(2) + "," + p(3) + "," + p(4) + "," + p(5) + "," + p(6) + "," + p(7) + ",CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) ON CONFLICT(sha256) DO NOTHING"
	if _, err = tx.ExecContext(ctx, stmt, meta.Path, meta.Hash, meta.MIME, meta.Width, meta.Height, media.OriginalFilename(name), meta.Size); err != nil {
		return x, err
	}
	x, path, err := d.imageByHash(ctx, tx, meta.Hash)
	if err != nil {
		return x, err
	}
	if path == "" || x.MIME == nil || *x.MIME == "" {
		if _, err = tx.ExecContext(ctx, "UPDATE image SET path="+p(1)+",mime="+p(2)+",width="+p(3)+",height="+p(4)+",size="+p(5)+",original_name=COALESCE(original_name,"+p(6)+"),updated_at=CURRENT_TIMESTAMP WHERE id="+p(7), meta.Path, meta.MIME, meta.Width, meta.Height, meta.Size, media.OriginalFilename(name), x.ID); err != nil {
			return x, err
		}
		x, path, err = d.imageByHash(ctx, tx, meta.Hash)
		if err != nil {
			return x, err
		}
	}
	// A DB row is committed only after its content-addressed file exists.
	// A failed DB commit may leave an unreferenced blob, never a broken reference.
	if err = d.blobs.Put(ctx, path, data, meta.MIME); err != nil {
		return x, err
	}
	return x, nil
}
func (d *DB) UploadImage(ctx context.Context, actor int64, entity string, id int64, name string, data []byte, ip, agent string) (store.Image, bool, error) {
	var x store.Image
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return x, false, err
	}
	defer tx.Rollback()
	if err = d.lockStoreTree(ctx, tx); err != nil {
		return x, false, err
	}
	var owner *int64
	var title string
	if entity != "" {
		owner, title, err = d.imageTarget(ctx, tx, actor, entity, id)
		if err != nil {
			return x, false, err
		}
	}
	x, err = d.persistImage(ctx, tx, name, data)
	if err != nil {
		return x, false, err
	}
	if entity == "" {
		return x, true, tx.Commit()
	}
	images, err := d.imagesFor(ctx, tx, entity, id)
	if err != nil {
		return x, false, err
	}
	for _, old := range images {
		if old.ID == x.ID {
			return old, false, tx.Commit()
		}
	}
	if err = d.attachImages(ctx, tx, entity, id, []store.ImageAttach{{ID: x.ID}}); err != nil {
		return x, false, err
	}
	images, err = d.imagesFor(ctx, tx, entity, id)
	if err != nil {
		return x, false, err
	}
	for _, v := range images {
		if v.ID == x.ID {
			x = v
			break
		}
	}
	if err = d.imageAudit(ctx, tx, actor, owner, entity, id, "image.attached", ip, agent, map[string]any{"image_id": x.ID, "sha256": x.SHA256, "title": title}); err != nil {
		return x, false, err
	}
	return x, true, tx.Commit()
}
func (d *DB) EditImage(ctx context.Context, actor int64, entity string, id, image int64, alt *string, ip, agent string) (store.Image, error) {
	var x store.Image
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return x, err
	}
	defer tx.Rollback()
	if err = d.lockStoreTree(ctx, tx); err != nil {
		return x, err
	}
	owner, title, err := d.imageTarget(ctx, tx, actor, entity, id)
	if err != nil {
		return x, err
	}
	p := d.Placeholder
	res, err := tx.ExecContext(ctx, "UPDATE image_m2m_"+entity+" SET alt="+p(1)+",updated_at=CURRENT_TIMESTAMP WHERE "+entity+"_id="+p(2)+" AND image_id="+p(3), alt, id, image)
	if err != nil {
		return x, err
	}
	n, err := res.RowsAffected()
	if err != nil {
		return x, err
	}
	if n == 0 {
		return x, store.ErrNotFound
	}
	images, err := d.imagesFor(ctx, tx, entity, id)
	if err != nil {
		return x, err
	}
	for _, v := range images {
		if v.ID == image {
			x = v
			break
		}
	}
	if err = d.imageAudit(ctx, tx, actor, owner, entity, id, "image.alt_updated", ip, agent, map[string]any{"image_id": image, "sha256": x.SHA256, "title": title, "alt": alt}); err != nil {
		return x, err
	}
	return x, tx.Commit()
}
func (d *DB) ReorderImages(ctx context.Context, actor int64, entity string, id int64, ids []int64, ip, agent string) error {
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if err = d.lockStoreTree(ctx, tx); err != nil {
		return err
	}
	owner, title, err := d.imageTarget(ctx, tx, actor, entity, id)
	if err != nil {
		return err
	}
	images, err := d.imagesFor(ctx, tx, entity, id)
	if err != nil {
		return err
	}
	existing := map[int64]bool{}
	for _, v := range images {
		existing[v.ID] = true
	}
	ordered := []int64{}
	for _, v := range ids {
		if existing[v] && !slices.Contains(ordered, v) {
			ordered = append(ordered, v)
		}
	}
	for _, v := range images {
		if !slices.Contains(ordered, v.ID) {
			ordered = append(ordered, v.ID)
		}
	}
	p := d.Placeholder
	for i, v := range ordered {
		if _, err = tx.ExecContext(ctx, "UPDATE image_m2m_"+entity+" SET weight="+p(1)+",updated_at=CURRENT_TIMESTAMP WHERE "+entity+"_id="+p(2)+" AND image_id="+p(3), i, id, v); err != nil {
			return err
		}
	}
	if err = d.imageAudit(ctx, tx, actor, owner, entity, id, "image.reordered", ip, agent, map[string]any{"ids": ids, "title": title}); err != nil {
		return err
	}
	return tx.Commit()
}
func (d *DB) DetachImage(ctx context.Context, actor int64, entity string, id, image int64, ip, agent string) error {
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if err = d.lockStoreTree(ctx, tx); err != nil {
		return err
	}
	owner, title, err := d.imageTarget(ctx, tx, actor, entity, id)
	if err != nil {
		return err
	}
	var hash string
	p := d.Placeholder
	err = tx.QueryRowContext(ctx, "SELECT COALESCE(sha256,'') FROM image WHERE id="+p(1), image).Scan(&hash)
	if errors.Is(err, sql.ErrNoRows) {
		return store.ErrNotFound
	}
	if err != nil {
		return err
	}
	res, err := tx.ExecContext(ctx, "DELETE FROM image_m2m_"+entity+" WHERE "+entity+"_id="+p(1)+" AND image_id="+p(2), id, image)
	if err != nil {
		return err
	}
	n, err := res.RowsAffected()
	if err != nil {
		return err
	}
	if n > 0 {
		if err = d.imageAudit(ctx, tx, actor, owner, entity, id, "image.detached", ip, agent, map[string]any{"image_id": image, "sha256": hash, "title": title}); err != nil {
			return err
		}
	}
	return tx.Commit()
}
func (d *DB) ReadImage(ctx context.Context, key, hash, original string) ([]byte, string, error) {
	if d.blobs == nil {
		return nil, "", errors.New("image storage unavailable")
	}
	if len(hash) != 64 || strings.Trim(hash, "0123456789abcdef") != "" {
		return nil, "", store.ErrNotFound
	}
	x, path, err := d.imageByHash(ctx, d.SQL, hash)
	if err != nil {
		return nil, "", err
	}
	if path == "" || x.MIME == nil || *x.MIME == "" {
		return nil, "", store.ErrNotFound
	}
	var t media.Thumbnail
	if key != "" {
		err = d.SQL.QueryRowContext(ctx, "SELECT width,height,crop,format FROM thumbnail WHERE key="+d.Placeholder(1), key).Scan(&t.Width, &t.Height, &t.Crop, &t.Format)
		if errors.Is(err, sql.ErrNoRows) {
			return nil, "", store.ErrNotFound
		}
		if err != nil {
			return nil, "", err
		}
		if !t.Valid() {
			return nil, "", store.ErrNotFound
		}
	} else if original != path {
		return nil, "", store.ErrNotFound
	}
	if key != "" && *x.MIME != "image/svg+xml" {
		cache := "images/thumbnails/" + key + "/" + hash
		if data, e := d.blobs.Get(ctx, cache); e == nil {
			return data, t.MIME(), nil
		} else if !errors.Is(e, os.ErrNotExist) {
			return nil, "", e
		}
	}
	data, err := d.blobs.Get(ctx, path)
	if errors.Is(err, os.ErrNotExist) {
		return nil, "", store.ErrNotFound
	}
	if err != nil {
		return nil, "", err
	}
	if *x.MIME == "image/svg+xml" {
		if media.CheckSVG(data) != nil {
			return nil, "", store.ErrNotFound
		}
		return data, *x.MIME, nil
	}
	if key == "" {
		return data, *x.MIME, nil
	}
	data, mime, err := media.Render(data, t)
	if err != nil {
		return nil, "", err
	}
	if err = d.blobs.Put(ctx, "images/thumbnails/"+key+"/"+hash, data, mime); err != nil {
		return nil, "", err
	}
	return data, mime, nil
}

func (d *DB) SaveVendorLogo(ctx context.Context, actor, id int64, name string, data []byte, ip, agent string) (store.Vendor, error) {
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return store.Vendor{}, err
	}
	defer tx.Rollback()
	if err = d.lockStoreTree(ctx, tx); err != nil {
		return store.Vendor{}, err
	}
	old, err := d.vendor(ctx, tx, actor, id, true)
	if err != nil {
		return old, err
	}
	var next *int64
	if data != nil {
		if len(data) > 5<<20 {
			return old, media.ErrImageSize
		}
		img, err := d.persistImage(ctx, tx, name, data)
		if err != nil {
			return old, err
		}
		next = &img.ID
	}
	if old.LogoID == nil && next == nil || old.LogoID != nil && next != nil && *old.LogoID == *next {
		return old, tx.Commit()
	}
	p := d.Placeholder
	if _, err = tx.ExecContext(ctx, "UPDATE vendor SET logo_id="+p(1)+",updated_at=CURRENT_TIMESTAMP WHERE id="+p(2), next, id); err != nil {
		return old, err
	}
	if err = d.entityAudit(ctx, tx, "vendor", "updated", actor, &actor, id, ip, agent, map[string]any{"changes": map[string]any{"logo_id": []any{old.LogoID, next}}}); err != nil {
		return old, err
	}
	out, err := d.vendor(ctx, tx, actor, id, false)
	if err != nil {
		return out, err
	}
	return out, tx.Commit()
}
func (d *DB) SaveUserAvatar(ctx context.Context, actor, id int64, name string, data []byte, ip, agent string) (store.User, error) {
	if actor != id {
		return store.User{}, store.ErrForbidden
	}
	if len(data) > 5<<20 {
		return store.User{}, media.ErrImageSize
	}
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return store.User{}, err
	}
	defer tx.Rollback()
	if err = d.lockStoreTree(ctx, tx); err != nil {
		return store.User{}, err
	}
	old, avatar, err := d.user(ctx, tx, id, true)
	if err != nil {
		return old, err
	}
	img, err := d.persistImage(ctx, tx, name, data)
	if err != nil {
		return old, err
	}
	if avatar != nil && *avatar == img.ID {
		return old, tx.Commit()
	}
	p := d.Placeholder
	if _, err = tx.ExecContext(ctx, "UPDATE \"user\" SET avatar_id="+p(1)+",updated_at=CURRENT_TIMESTAMP WHERE id="+p(2), img.ID, id); err != nil {
		return old, err
	}
	if err = d.userAudit(ctx, tx, "updated", actor, id, ip, agent, map[string]any{"changes": map[string]any{"avatar_id": []any{avatar, img.ID}}}); err != nil {
		return old, err
	}
	out, _, err := d.user(ctx, tx, id, false)
	if err != nil {
		return out, err
	}
	return out, tx.Commit()
}
