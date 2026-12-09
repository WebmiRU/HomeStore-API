package sqlstore

import (
	"context"
	"database/sql/driver"
	"errors"
	"fmt"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
)

// MigrateSQLite initializes only the migrated schema slice. Do not use this
// as an importer or run it on a Laravel database.
func (d *DB) MigrateSQLite(ctx context.Context) error {
	if d.dialect != store.SQLite {
		return errors.New("SQLite migrations only; PostgreSQL currently uses the Laravel schema")
	}
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if _, err = tx.ExecContext(ctx, "CREATE TABLE IF NOT EXISTS homestore_go_migrations (version INTEGER PRIMARY KEY, applied_at TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP)"); err != nil {
		return err
	}
	var version int
	err = tx.QueryRowContext(ctx, "SELECT COALESCE(MAX(version),0) FROM homestore_go_migrations").Scan(&version)
	if err != nil {
		return err
	}
	if version > 16 {
		return errors.New("database schema is newer than this binary")
	}
	if version == 0 {
		for _, q := range migration1 {
			if _, err = tx.ExecContext(ctx, q); err != nil {
				return err
			}
		}
		if _, err = tx.ExecContext(ctx, "INSERT INTO homestore_go_migrations (version) VALUES (1)"); err != nil {
			return err
		}
		version = 1
	}
	if version == 1 {
		if _, err = tx.ExecContext(ctx, "ALTER TABLE audit_log ADD COLUMN unit_id INTEGER REFERENCES unit(id) ON DELETE SET NULL"); err != nil {
			return err
		}
		if _, err = tx.ExecContext(ctx, "INSERT INTO homestore_go_migrations (version) VALUES (2)"); err != nil {
			return err
		}
		version = 2
	}
	if version == 2 {
		if _, err = tx.ExecContext(ctx, "CREATE TABLE option (id INTEGER PRIMARY KEY AUTOINCREMENT,user_id INTEGER NOT NULL UNIQUE REFERENCES \"user\"(id) ON DELETE CASCADE ON UPDATE CASCADE,menu_order TEXT NOT NULL CHECK(json_valid(menu_order) AND json_type(menu_order)='array'),menu_hidden TEXT NOT NULL CHECK(json_valid(menu_hidden) AND json_type(menu_hidden)='array'),operation_mode TEXT NOT NULL CHECK(operation_mode IN ('search','replenish','writeoff')),locale TEXT NOT NULL,link_click TEXT NOT NULL,remember_operation_mode BOOLEAN NOT NULL CHECK(remember_operation_mode IN (0,1)),theme TEXT NOT NULL,accent TEXT NOT NULL,created_at TIMESTAMP,updated_at TIMESTAMP)"); err != nil {
			return err
		}
		if _, err = tx.ExecContext(ctx, "INSERT INTO homestore_go_migrations (version) VALUES (3)"); err != nil {
			return err
		}
		version = 3
	}
	if version == 3 {
		for _, q := range []string{
			"CREATE TABLE property_group(id INTEGER PRIMARY KEY AUTOINCREMENT,user_id INTEGER NOT NULL REFERENCES \"user\"(id) ON DELETE CASCADE ON UPDATE CASCADE,title TEXT NOT NULL CHECK(length(title)<=500),created_at TIMESTAMP,updated_at TIMESTAMP,deleted_at TIMESTAMP)",
			"CREATE UNIQUE INDEX property_group_user_id_title_unique ON property_group(user_id,title) WHERE deleted_at IS NULL",
			"ALTER TABLE property ADD COLUMN group_id INTEGER REFERENCES property_group(id) ON DELETE SET NULL ON UPDATE CASCADE",
			"ALTER TABLE audit_log ADD COLUMN property_group_id INTEGER REFERENCES property_group(id) ON DELETE SET NULL",
		} {
			if _, err = tx.ExecContext(ctx, q); err != nil {
				return err
			}
		}
		if _, err = tx.ExecContext(ctx, "INSERT INTO homestore_go_migrations (version) VALUES (4)"); err != nil {
			return err
		}
		version = 4
	}
	if version == 4 {
		for _, q := range []string{
			"CREATE TABLE dictionary(id INTEGER PRIMARY KEY AUTOINCREMENT,user_id INTEGER NOT NULL REFERENCES \"user\"(id) ON DELETE CASCADE ON UPDATE CASCADE,title TEXT NOT NULL CHECK(length(title)<=500),created_at TIMESTAMP,updated_at TIMESTAMP,deleted_at TIMESTAMP)",
			"CREATE UNIQUE INDEX dictionary_user_id_title_unique ON dictionary(user_id,title) WHERE deleted_at IS NULL",
			"CREATE TABLE dictionary_value(id INTEGER PRIMARY KEY AUTOINCREMENT,dictionary_id INTEGER NOT NULL REFERENCES dictionary(id) ON DELETE CASCADE ON UPDATE CASCADE,title TEXT NOT NULL CHECK(length(title)<=500),created_at TIMESTAMP,updated_at TIMESTAMP,deleted_at TIMESTAMP)",
			"CREATE UNIQUE INDEX dictionary_value_dictionary_id_title_unique ON dictionary_value(dictionary_id,title) WHERE deleted_at IS NULL",
			"ALTER TABLE property ADD COLUMN dictionary_id INTEGER REFERENCES dictionary(id) ON DELETE SET NULL ON UPDATE CASCADE",
			"ALTER TABLE audit_log ADD COLUMN dictionary_id INTEGER REFERENCES dictionary(id) ON DELETE SET NULL",
			"ALTER TABLE audit_log ADD COLUMN dictionary_value_id INTEGER REFERENCES dictionary_value(id) ON DELETE SET NULL",
		} {
			if _, err = tx.ExecContext(ctx, q); err != nil {
				return err
			}
		}
		if _, err = tx.ExecContext(ctx, "INSERT INTO homestore_go_migrations (version) VALUES (5)"); err != nil {
			return err
		}
		version = 5
	}
	if version == 5 {
		for _, q := range []string{
			"ALTER TABLE property ADD COLUMN title TEXT NOT NULL DEFAULT ''",
			"ALTER TABLE property ADD COLUMN type TEXT NOT NULL DEFAULT 'string' CHECK(type IN ('string','int','float','bool','dictionary'))",
			"ALTER TABLE property ADD COLUMN created_at TIMESTAMP",
			"ALTER TABLE property ADD COLUMN updated_at TIMESTAMP",
			"CREATE UNIQUE INDEX property_user_id_title_unique ON property(user_id,title) WHERE deleted_at IS NULL AND title<>''",
			// Item properties can only be written once item schema and API are ported.
			"CREATE TABLE item_property(id INTEGER PRIMARY KEY AUTOINCREMENT,item_id INTEGER NOT NULL REFERENCES item(id) ON DELETE CASCADE ON UPDATE CASCADE,property_id INTEGER NOT NULL REFERENCES property(id) ON DELETE CASCADE ON UPDATE CASCADE,value TEXT,dictionary_value_id INTEGER REFERENCES dictionary_value(id) ON DELETE CASCADE ON UPDATE CASCADE,sort INTEGER NOT NULL DEFAULT 0,created_at TIMESTAMP,updated_at TIMESTAMP)",
			"CREATE INDEX item_property_item_id_index ON item_property(item_id)",
			"CREATE INDEX item_property_property_id_index ON item_property(property_id)",
			"ALTER TABLE audit_log ADD COLUMN property_id INTEGER REFERENCES property(id) ON DELETE SET NULL",
		} {
			if _, err = tx.ExecContext(ctx, q); err != nil {
				return err
			}
		}
		if _, err = tx.ExecContext(ctx, "INSERT INTO homestore_go_migrations (version) VALUES (6)"); err != nil {
			return err
		}
		version = 6
	}
	if version == 6 {
		for _, q := range []string{
			"CREATE TABLE warehouse(id INTEGER PRIMARY KEY AUTOINCREMENT,user_id INTEGER REFERENCES \"user\"(id) ON DELETE SET NULL ON UPDATE CASCADE,title TEXT NOT NULL,created_at TIMESTAMP,updated_at TIMESTAMP,deleted_at TIMESTAMP)",
			"CREATE TABLE access_grant(id INTEGER PRIMARY KEY AUTOINCREMENT,owner_id INTEGER NOT NULL REFERENCES \"user\"(id) ON DELETE CASCADE,user_id INTEGER NOT NULL REFERENCES \"user\"(id) ON DELETE CASCADE,entity_type TEXT NOT NULL DEFAULT 'warehouse',entity_id INTEGER,rights TEXT NOT NULL CHECK(json_valid(rights) AND json_type(rights)='array'),created_at TIMESTAMP,updated_at TIMESTAMP,UNIQUE(owner_id,entity_type,entity_id,user_id))",
			"CREATE INDEX access_grant_user_entity_idx ON access_grant(user_id,entity_type,entity_id,owner_id)",
			"CREATE TABLE image_m2m_warehouse(id INTEGER PRIMARY KEY AUTOINCREMENT,image_id INTEGER REFERENCES image(id) ON DELETE CASCADE ON UPDATE CASCADE,warehouse_id INTEGER REFERENCES warehouse(id) ON DELETE CASCADE ON UPDATE CASCADE,alt TEXT,weight INTEGER DEFAULT 0,created_at TIMESTAMP,updated_at TIMESTAMP,UNIQUE(image_id,warehouse_id))",
			"ALTER TABLE audit_log ADD COLUMN warehouse_id INTEGER REFERENCES warehouse(id) ON DELETE SET NULL",
			"ALTER TABLE audit_log ADD COLUMN access_grant_id INTEGER REFERENCES access_grant(id) ON DELETE SET NULL",
		} {
			if _, err = tx.ExecContext(ctx, q); err != nil {
				return err
			}
		}
		if _, err = tx.ExecContext(ctx, "INSERT INTO homestore_go_migrations (version) VALUES (7)"); err != nil {
			return err
		}
		version = 7
	}
	if version == 7 {
		for _, q := range []string{
			"CREATE TABLE vendor(id INTEGER PRIMARY KEY AUTOINCREMENT,user_id INTEGER NOT NULL REFERENCES \"user\"(id) ON DELETE CASCADE ON UPDATE CASCADE,title TEXT NOT NULL CHECK(length(title)<=500),description TEXT,logo_id INTEGER REFERENCES image(id) ON DELETE SET NULL ON UPDATE CASCADE,created_at TIMESTAMP,updated_at TIMESTAMP,deleted_at TIMESTAMP)",
			"CREATE UNIQUE INDEX vendor_user_id_title_unique ON vendor(user_id,title) WHERE deleted_at IS NULL",
			"ALTER TABLE audit_log ADD COLUMN vendor_id INTEGER REFERENCES vendor(id) ON DELETE SET NULL",
		} {
			if _, err = tx.ExecContext(ctx, q); err != nil {
				return err
			}
		}
		if _, err = tx.ExecContext(ctx, "INSERT INTO homestore_go_migrations (version) VALUES (8)"); err != nil {
			return err
		}
		version = 8
	}
	if version == 8 {
		for _, q := range []string{
			"CREATE TABLE category(id INTEGER PRIMARY KEY AUTOINCREMENT,user_id INTEGER NOT NULL REFERENCES \"user\"(id) ON DELETE CASCADE ON UPDATE CASCADE,title TEXT NOT NULL,parent_id INTEGER REFERENCES category(id) ON DELETE CASCADE ON UPDATE CASCADE,created_at TIMESTAMP,updated_at TIMESTAMP,deleted_at TIMESTAMP)",
			"CREATE UNIQUE INDEX category_user_parent_title_unique ON category(user_id,COALESCE(parent_id,0),title) WHERE deleted_at IS NULL",
			"CREATE INDEX category_parent_id_index ON category(parent_id)",
			"CREATE TABLE image_m2m_category(id INTEGER PRIMARY KEY AUTOINCREMENT,image_id INTEGER REFERENCES image(id) ON DELETE CASCADE ON UPDATE CASCADE,category_id INTEGER REFERENCES category(id) ON DELETE CASCADE ON UPDATE CASCADE,alt TEXT,weight INTEGER DEFAULT 0,created_at TIMESTAMP,updated_at TIMESTAMP,UNIQUE(image_id,category_id))",
			"ALTER TABLE audit_log ADD COLUMN category_id INTEGER REFERENCES category(id) ON DELETE SET NULL",
			"CREATE TABLE store(id INTEGER PRIMARY KEY AUTOINCREMENT,title TEXT NOT NULL,title_print TEXT,parent_id INTEGER REFERENCES store(id) ON DELETE CASCADE ON UPDATE CASCADE,warehouse_id INTEGER REFERENCES warehouse(id) ON DELETE SET NULL,warehouse_root_id INTEGER,user_id INTEGER REFERENCES \"user\"(id) ON DELETE SET NULL ON UPDATE CASCADE,created_at TIMESTAMP,updated_at TIMESTAMP,deleted_at TIMESTAMP)",
			"CREATE INDEX store_parent_id_index ON store(parent_id)",
			"CREATE INDEX store_warehouse_root_id_index ON store(warehouse_root_id)",
			"CREATE INDEX store_user_id_index ON store(user_id)",
			"CREATE TABLE item(id INTEGER PRIMARY KEY AUTOINCREMENT,title TEXT NOT NULL,title_print TEXT,store_id INTEGER REFERENCES store(id) ON DELETE SET NULL ON UPDATE CASCADE,category_id INTEGER REFERENCES category(id) ON DELETE SET NULL ON UPDATE CASCADE,vendor_id INTEGER REFERENCES vendor(id) ON DELETE SET NULL ON UPDATE CASCADE,quantity INTEGER,user_id INTEGER REFERENCES \"user\"(id) ON DELETE SET NULL ON UPDATE CASCADE,release_code_on_writeoff BOOLEAN NOT NULL DEFAULT 0,partial_writeoff BOOLEAN NOT NULL DEFAULT 0,created_at TIMESTAMP,updated_at TIMESTAMP,deleted_at TIMESTAMP)",
			"CREATE INDEX item_user_id_index ON item(user_id)",
			"CREATE INDEX item_store_id_index ON item(store_id)",
			"CREATE INDEX item_category_id_index ON item(category_id)",
		} {
			if _, err = tx.ExecContext(ctx, q); err != nil {
				return err
			}
		}
		if _, err = tx.ExecContext(ctx, "INSERT INTO homestore_go_migrations (version) VALUES (9)"); err != nil {
			return err
		}
		version = 9
	}
	if version == 9 {
		for _, q := range []string{
			"CREATE TABLE code(id INTEGER PRIMARY KEY AUTOINCREMENT,code TEXT NOT NULL,item_id INTEGER REFERENCES item(id) ON DELETE CASCADE ON UPDATE CASCADE,store_id INTEGER REFERENCES store(id) ON DELETE CASCADE ON UPDATE CASCADE,user_id INTEGER REFERENCES \"user\"(id) ON DELETE SET NULL ON UPDATE CASCADE,label_list_id INTEGER,sort INTEGER NOT NULL DEFAULT 0,created_at TIMESTAMP,updated_at TIMESTAMP,CHECK(store_id IS NULL OR item_id IS NULL))",
			"CREATE INDEX code_code_index ON code(code)",
			"CREATE INDEX code_item_sort_index ON code(item_id,sort)",
			"CREATE INDEX code_store_sort_index ON code(store_id,sort)",
			"CREATE UNIQUE INDEX code_label_list_code_unique ON code(code) WHERE label_list_id IS NOT NULL",
			"CREATE TABLE image_m2m_store(id INTEGER PRIMARY KEY AUTOINCREMENT,image_id INTEGER REFERENCES image(id) ON DELETE CASCADE ON UPDATE CASCADE,store_id INTEGER REFERENCES store(id) ON DELETE CASCADE ON UPDATE CASCADE,alt TEXT,weight INTEGER DEFAULT 0,created_at TIMESTAMP,updated_at TIMESTAMP,UNIQUE(image_id,store_id))",
			"ALTER TABLE audit_log ADD COLUMN store_id INTEGER REFERENCES store(id) ON DELETE SET NULL",
		} {
			if _, err = tx.ExecContext(ctx, q); err != nil {
				return err
			}
		}
		if _, err = tx.ExecContext(ctx, "INSERT INTO homestore_go_migrations (version) VALUES (10)"); err != nil {
			return err
		}
		version = 10
	}
	if version == 10 {
		for _, q := range []string{
			"CREATE TABLE image_m2m_item(id INTEGER PRIMARY KEY AUTOINCREMENT,image_id INTEGER REFERENCES image(id) ON DELETE CASCADE ON UPDATE CASCADE,item_id INTEGER REFERENCES item(id) ON DELETE CASCADE ON UPDATE CASCADE,alt TEXT,weight INTEGER DEFAULT 0,created_at TIMESTAMP,updated_at TIMESTAMP,UNIQUE(image_id,item_id))",
			"CREATE TABLE item_partial_property(id INTEGER PRIMARY KEY AUTOINCREMENT,item_id INTEGER NOT NULL REFERENCES item(id) ON DELETE CASCADE ON UPDATE CASCADE,property_id INTEGER NOT NULL REFERENCES property(id) ON DELETE CASCADE ON UPDATE CASCADE,step REAL NOT NULL DEFAULT 1,is_full_reason BOOLEAN NOT NULL DEFAULT 1,sort INTEGER NOT NULL DEFAULT 0,created_at TIMESTAMP,updated_at TIMESTAMP,UNIQUE(item_id,property_id))",
			"CREATE TABLE item_partial_remaining(id INTEGER PRIMARY KEY AUTOINCREMENT,item_id INTEGER NOT NULL REFERENCES item(id) ON DELETE CASCADE ON UPDATE CASCADE,property_id INTEGER NOT NULL REFERENCES property(id) ON DELETE CASCADE ON UPDATE CASCADE,remaining REAL NOT NULL DEFAULT 0,created_at TIMESTAMP,updated_at TIMESTAMP,UNIQUE(item_id,property_id))",
			"ALTER TABLE audit_log ADD COLUMN item_id INTEGER REFERENCES item(id) ON DELETE SET NULL",
		} {
			if _, err = tx.ExecContext(ctx, q); err != nil {
				return err
			}
		}
		if _, err = tx.ExecContext(ctx, "INSERT INTO homestore_go_migrations (version) VALUES (11)"); err != nil {
			return err
		}
		version = 11
	}
	if version == 11 {
		for _, q := range []string{
			"CREATE TABLE stock_operation(id INTEGER PRIMARY KEY AUTOINCREMENT,user_id INTEGER REFERENCES \"user\"(id) ON DELETE SET NULL,direction TEXT NOT NULL CHECK(direction IN ('writeoff','replenish')),comment TEXT,reversed_operation_id INTEGER REFERENCES stock_operation(id) ON DELETE SET NULL,reversed_at TIMESTAMP,created_at TIMESTAMP,updated_at TIMESTAMP)",
			"CREATE TABLE stock_operation_item(id INTEGER PRIMARY KEY AUTOINCREMENT,operation_id INTEGER NOT NULL REFERENCES stock_operation(id) ON DELETE CASCADE,item_id INTEGER REFERENCES item(id) ON DELETE SET NULL,owner_id INTEGER REFERENCES \"user\"(id) ON DELETE SET NULL,item_title TEXT NOT NULL,source_row_id INTEGER REFERENCES stock_operation_item(id) ON DELETE SET NULL,quantity INTEGER NOT NULL,reversed_quantity INTEGER NOT NULL DEFAULT 0,before INTEGER,after INTEGER,released_code_id INTEGER REFERENCES code(id) ON DELETE SET NULL,property_id INTEGER REFERENCES property(id) ON DELETE SET NULL,property_title TEXT,amount REAL,property_before REAL,property_after REAL,reversed_amount REAL NOT NULL DEFAULT 0,created_at TIMESTAMP,updated_at TIMESTAMP,CHECK((quantity>0 AND amount IS NULL) OR (quantity>=0 AND amount IS NOT NULL AND amount>0)),CHECK(reversed_quantity>=0 AND reversed_quantity<=quantity AND reversed_amount>=0 AND (amount IS NULL OR reversed_amount<=amount)))",
			"CREATE INDEX stock_operation_created_idx ON stock_operation(created_at,id)",
			"CREATE INDEX stock_operation_reversal_idx ON stock_operation(reversed_operation_id)",
			"CREATE INDEX stock_operation_item_operation_idx ON stock_operation_item(operation_id)",
			"CREATE INDEX stock_operation_item_owner_idx ON stock_operation_item(owner_id,operation_id)",
			"CREATE INDEX stock_operation_item_item_idx ON stock_operation_item(item_id,operation_id)",
			"CREATE INDEX stock_operation_item_source_idx ON stock_operation_item(source_row_id)",
		} {
			if _, err = tx.ExecContext(ctx, q); err != nil {
				return err
			}
		}
		if _, err = tx.ExecContext(ctx, "INSERT INTO homestore_go_migrations (version) VALUES (12)"); err != nil {
			return err
		}
		version = 12
	}
	if version == 12 {
		for _, q := range []string{
			"CREATE TABLE font(id INTEGER PRIMARY KEY AUTOINCREMENT,name TEXT NOT NULL UNIQUE,key TEXT NOT NULL UNIQUE,created_at TIMESTAMP,updated_at TIMESTAMP)",
			"CREATE TABLE label_preset(id INTEGER PRIMARY KEY AUTOINCREMENT,user_id INTEGER REFERENCES \"user\"(id) ON DELETE SET NULL,title TEXT NOT NULL,is_system BOOLEAN NOT NULL DEFAULT 0,page_width REAL NOT NULL DEFAULT 210,page_height REAL NOT NULL DEFAULT 297,page_margin_top REAL NOT NULL DEFAULT 10,page_margin_right REAL NOT NULL DEFAULT 10,page_margin_bottom REAL NOT NULL DEFAULT 10,page_margin_left REAL NOT NULL DEFAULT 10,cell_width REAL NOT NULL DEFAULT 78,cell_height REAL NOT NULL DEFAULT 23,cell_pad_top REAL NOT NULL DEFAULT 3,cell_pad_right REAL NOT NULL DEFAULT 5,cell_pad_bottom REAL NOT NULL DEFAULT 5,cell_pad_left REAL NOT NULL DEFAULT 5,barcode_position TEXT NOT NULL DEFAULT 'left',barcode_text_gap REAL NOT NULL DEFAULT 2,barcode_size REAL NOT NULL DEFAULT 13,show_text BOOLEAN NOT NULL DEFAULT 1,font_id INTEGER REFERENCES font(id) ON DELETE SET NULL,font_size_min REAL NOT NULL DEFAULT 5,font_size_max REAL NOT NULL DEFAULT 24,font_size_step REAL NOT NULL DEFAULT 0.5,line_height_factor REAL NOT NULL DEFAULT 1.25,created_at TIMESTAMP,updated_at TIMESTAMP,deleted_at TIMESTAMP)",
			"CREATE UNIQUE INDEX label_preset_system_title_unique ON label_preset(title) WHERE is_system=1",
			"CREATE UNIQUE INDEX label_preset_user_title_unique ON label_preset(user_id,title) WHERE deleted_at IS NULL AND user_id IS NOT NULL",
			"CREATE TABLE label_list(id INTEGER PRIMARY KEY AUTOINCREMENT,user_id INTEGER REFERENCES \"user\"(id) ON DELETE SET NULL,title TEXT NOT NULL,label_preset_id INTEGER REFERENCES label_preset(id) ON DELETE SET NULL,print_all_codes BOOLEAN NOT NULL DEFAULT 0,created_at TIMESTAMP,updated_at TIMESTAMP,deleted_at TIMESTAMP)",
			"CREATE UNIQUE INDEX label_list_user_title_unique ON label_list(user_id,title) WHERE deleted_at IS NULL",
			"CREATE TABLE label_list_m2m_item(id INTEGER PRIMARY KEY AUTOINCREMENT,label_list_id INTEGER NOT NULL REFERENCES label_list(id) ON DELETE CASCADE,item_id INTEGER NOT NULL REFERENCES item(id) ON DELETE CASCADE,created_at TIMESTAMP,updated_at TIMESTAMP,UNIQUE(label_list_id,item_id))",
			"CREATE TABLE label_list_m2m_store(id INTEGER PRIMARY KEY AUTOINCREMENT,label_list_id INTEGER NOT NULL REFERENCES label_list(id) ON DELETE CASCADE,store_id INTEGER NOT NULL REFERENCES store(id) ON DELETE CASCADE,created_at TIMESTAMP,updated_at TIMESTAMP,UNIQUE(label_list_id,store_id))",
			"CREATE TABLE image_m2m_label_preset(id INTEGER PRIMARY KEY AUTOINCREMENT,label_preset_id INTEGER NOT NULL REFERENCES label_preset(id) ON DELETE CASCADE,image_id INTEGER NOT NULL REFERENCES image(id) ON DELETE CASCADE,created_at TIMESTAMP,updated_at TIMESTAMP,UNIQUE(label_preset_id,image_id))",
			"ALTER TABLE audit_log ADD COLUMN label_list_id INTEGER REFERENCES label_list(id) ON DELETE SET NULL",
			"ALTER TABLE audit_log ADD COLUMN label_preset_id INTEGER REFERENCES label_preset(id) ON DELETE SET NULL",
		} {
			if _, err = tx.ExecContext(ctx, q); err != nil {
				return err
			}
		}
		if _, err = tx.ExecContext(ctx, "INSERT INTO homestore_go_migrations (version) VALUES (13)"); err != nil {
			return err
		}
		version = 13
	}
	if version == 13 {
		for _, q := range []string{
			"INSERT INTO font(name,key) VALUES ('Courier','courier'),('Courier Bold','courierb'),('Courier Bold Italic','courierbi'),('Courier Italic','courieri'),('Helvetica','helvetica'),('Helvetica Bold','helveticab'),('Helvetica Bold Italic','helveticabi'),('Helvetica Italic','helveticai'),('Symbol','symbol'),('Times','times'),('Times Bold','timesb'),('Times Bold Italic','timesbi'),('Times Italic','timesi'),('Zapf Dingbats','zapfdingbats'),('CID0 CS','cid0cs'),('CID0 CT','cid0ct'),('CID0 JP','cid0jp'),('CID0 KR','cid0kr'),('PDFA Courier','pdfacourier'),('PDFA Courier Bold','pdfacourierb'),('PDFA Courier Bold Italic','pdfacourierbi'),('PDFA Courier Italic','pdfacourieri'),('PDFA Helvetica','pdfahelvetica'),('PDFA Helvetica Bold','pdfahelveticab'),('PDFA Helvetica Bold Italic','pdfahelveticabi'),('PDFA Helvetica Italic','pdfahelveticai'),('PDFA Symbol','pdfasymbol'),('PDFA Times','pdfatimes'),('PDFA Times Bold','pdfatimesb'),('PDFA Times Bold Italic','pdfatimesbi'),('PDFA Times Italic','pdfatimesi'),('PDFA Zapf Dingbats','pdfazapfdingbats'),('DejaVu Math TeX Gyre','dejavumathtexgyre'),('DejaVu Sans','dejavusans'),('DejaVu Sans Bold','dejavusansb'),('DejaVu Sans Bold Italic','dejavusansbi'),('DejaVu Sans Condensed','dejavusanscondensed'),('DejaVu Sans Condensed Bold','dejavusanscondensedb'),('DejaVu Sans Condensed Bold Italic','dejavusanscondensedbi'),('DejaVu Sans Condensed Italic','dejavusanscondensedi'),('DejaVu Sans Extra Light','dejavusansextralight'),('DejaVu Sans Italic','dejavusansi'),('DejaVu Sans Mono','dejavusansmono'),('DejaVu Sans Mono Bold','dejavusansmonob'),('DejaVu Sans Mono Bold Italic','dejavusansmonobi'),('DejaVu Sans Mono Italic','dejavusansmonoi'),('DejaVu Serif','dejavuserif'),('DejaVu Serif Bold','dejavuserifb'),('DejaVu Serif Bold Italic','dejavuserifbi'),('DejaVu Serif Condensed','dejavuserifcondensed'),('DejaVu Serif Condensed Bold','dejavuserifcondensedb'),('DejaVu Serif Condensed Bold Italic','dejavuserifcondensedbi'),('DejaVu Serif Condensed Italic','dejavuserifcondensedi'),('DejaVu Serif Italic','dejavuserifi'),('Free Mono','freemono'),('Free Mono Bold','freemonob'),('Free Mono Bold Italic','freemonobi'),('Free Mono Italic','freemonoi'),('Free Sans','freesans'),('Free Sans Bold','freesansb'),('Free Sans Bold Italic','freesansbi'),('Free Sans Italic','freesansi'),('Free Serif','freeserif'),('Free Serif Bold','freeserifb'),('Free Serif Bold Italic','freeserifbi'),('Free Serif Italic','freeserifi'),('Roboto','roboto'),('Roboto Bold','robotob'),('Roboto Condensed Bold','robotocondensedb'),('Ubuntu','ubuntu'),('Ubuntu Bold','ubuntub'),('Unifont','unifont'),('Unifont CSUR','unifont_csur'),('Unifont JP','unifont_jp'),('Unifont T','unifont_t'),('Unifont Upper','unifont_upper') ON CONFLICT(key) DO NOTHING",
			"INSERT INTO label_preset(title,is_system,cell_width,cell_height,cell_pad_top,cell_pad_right,cell_pad_bottom,cell_pad_left,barcode_text_gap,barcode_size,show_text,font_id) VALUES('Мини-этикетки 16×16 (без текста)',true,16,16,3,3,3,3,0,10,false,(SELECT id FROM font WHERE key='dejavusanscondensedb'))",
		} {
			if _, err = tx.ExecContext(ctx, q); err != nil {
				return err
			}
		}
		if _, err = tx.ExecContext(ctx, "INSERT INTO homestore_go_migrations (version) VALUES (14)"); err != nil {
			return err
		}
		version = 14
	}
	if version == 14 {
		for _, q := range []string{"CREATE TABLE thumbnail(id INTEGER PRIMARY KEY AUTOINCREMENT,key TEXT NOT NULL UNIQUE,width INTEGER NOT NULL,height INTEGER NOT NULL,crop TEXT NOT NULL,format TEXT NOT NULL,created_at TIMESTAMP,updated_at TIMESTAMP)", "INSERT INTO thumbnail(key,width,height,crop,format) VALUES ('22x22_cover',22,22,'cover','avif'),('28x28_cover',28,28,'cover','avif'),('33x33_cover',33,33,'cover','avif'),('38x38_cover',38,38,'cover','avif'),('42x42_cover',42,42,'cover','avif'),('44x44_cover',44,44,'cover','avif'),('48x48_cover',48,48,'cover','avif'),('56x56_cover',56,56,'cover','avif'),('57x57_cover',57,57,'cover','avif'),('70x70_cover',70,70,'cover','avif'),('76x76_cover',76,76,'cover','avif'),('84x84_cover',84,84,'cover','avif'),('96x96_cover',96,96,'cover','avif'),('105x105_cover',105,105,'cover','avif'),('112x112_cover',112,112,'cover','avif'),('120x120_cover',120,120,'cover','avif'),('126x126_cover',126,126,'cover','avif'),('140x140_cover',140,140,'cover','avif'),('168x168_cover',168,168,'cover','avif'),('180x180_cover',180,180,'cover','avif'),('200x200_cover',200,200,'cover','avif'),('240x240_cover',240,240,'cover','avif'),('300x300_cover',300,300,'cover','avif'),('400x400_cover',400,400,'cover','avif'),('38x38_contain',38,38,'contain','avif'),('57x57_contain',57,57,'contain','avif'),('76x76_contain',76,76,'contain','avif'),('80x80_contain',80,80,'contain','avif'),('120x120_contain',120,120,'contain','avif'),('160x160_contain',160,160,'contain','avif'),('180x180_contain',180,180,'contain','avif'),('240x240_contain',240,240,'contain','avif'),('800x800_contain',800,800,'contain','avif'),('1200x1200_contain',1200,1200,'contain','avif'),('1600x1600_contain',1600,1600,'contain','avif')"} {
			if _, err = tx.ExecContext(ctx, q); err != nil {
				return err
			}
		}
		if _, err = tx.ExecContext(ctx, "INSERT INTO homestore_go_migrations (version) VALUES (15)"); err != nil {
			return err
		}
	}
	if err = tx.Commit(); err != nil {
		return err
	}
	if version == 16 {
		return nil
	}
	return d.migrateNullableImage(ctx)
}

// Rebuild the parent table with foreign keys disabled on a pinned connection.
// SQLite cannot drop a referenced parent with FK enforcement on without
// triggering cascades. Validate every foreign key before committing.
func (d *DB) migrateNullableImage(ctx context.Context) (err error) {
	conn, err := d.SQL.Conn(ctx)
	if err != nil {
		return err
	}
	defer conn.Close()
	if _, err = conn.ExecContext(ctx, "PRAGMA foreign_keys=OFF"); err != nil {
		return err
	}
	defer func() {
		if _, e := conn.ExecContext(context.Background(), "PRAGMA foreign_keys=ON"); e != nil {
			_ = conn.Raw(func(any) error { return driver.ErrBadConn })
			if err == nil {
				err = e
			}
		}
	}()
	tx, err := conn.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	var version int
	if err = tx.QueryRowContext(ctx, "SELECT COALESCE(MAX(version),0) FROM homestore_go_migrations").Scan(&version); err != nil {
		return err
	}
	if version == 16 {
		return tx.Commit()
	}
	if version != 15 {
		return fmt.Errorf("unexpected SQLite version %d before image migration", version)
	}
	for _, q := range []string{
		"CREATE TABLE image_new(id INTEGER PRIMARY KEY AUTOINCREMENT,path TEXT,sha256 TEXT UNIQUE,mime TEXT,width INTEGER,height INTEGER,original_name TEXT,size INTEGER,created_at TIMESTAMP,updated_at TIMESTAMP)",
		"INSERT INTO image_new(id,path,sha256,mime,width,height,original_name,size,created_at,updated_at) SELECT id,path,sha256,mime,width,height,original_name,size,created_at,updated_at FROM image",
		"UPDATE sqlite_sequence SET seq=MAX(seq,COALESCE((SELECT seq FROM sqlite_sequence WHERE name='image'),0)) WHERE name='image_new'",
		"INSERT INTO sqlite_sequence(name,seq) SELECT 'image_new',seq FROM sqlite_sequence WHERE name='image' AND NOT EXISTS(SELECT 1 FROM sqlite_sequence WHERE name='image_new')",
		"DROP TABLE image",
		"ALTER TABLE image_new RENAME TO image",
	} {
		if _, err = tx.ExecContext(ctx, q); err != nil {
			return err
		}
	}
	rows, err := tx.QueryContext(ctx, "PRAGMA foreign_key_check")
	if err != nil {
		return err
	}
	bad := rows.Next()
	err = rows.Err()
	closeErr := rows.Close()
	if err != nil {
		return err
	}
	if closeErr != nil {
		return closeErr
	}
	if bad {
		return errors.New("image migration would leave broken foreign keys")
	}
	if _, err = tx.ExecContext(ctx, "INSERT INTO homestore_go_migrations(version) VALUES(16)"); err != nil {
		return err
	}
	return tx.Commit()
}

var migration1 = []string{
	"CREATE TABLE image (id INTEGER PRIMARY KEY AUTOINCREMENT, path TEXT NOT NULL, sha256 TEXT NOT NULL UNIQUE, mime TEXT NOT NULL, width INTEGER, height INTEGER, original_name TEXT, size INTEGER, created_at TIMESTAMP, updated_at TIMESTAMP)",
	"CREATE TABLE \"user\" (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, email TEXT NOT NULL UNIQUE, password TEXT, avatar_id INTEGER REFERENCES image(id) ON DELETE SET NULL ON UPDATE CASCADE, created_at TIMESTAMP, updated_at TIMESTAMP, deleted_at TIMESTAMP)",
	"CREATE TABLE user_token (id INTEGER PRIMARY KEY AUTOINCREMENT, user_id INTEGER NOT NULL REFERENCES \"user\"(id) ON DELETE CASCADE ON UPDATE CASCADE, name TEXT, token TEXT NOT NULL UNIQUE, abilities TEXT, expires_at TIMESTAMP, revoked_at TIMESTAMP, last_used_at TIMESTAMP, last_used_ip TEXT, user_agent TEXT, created_at TIMESTAMP, updated_at TIMESTAMP)",
	"CREATE INDEX user_token_user_id_index ON user_token(user_id)",
	"CREATE TABLE audit_log (id INTEGER PRIMARY KEY AUTOINCREMENT, actor_id INTEGER REFERENCES \"user\"(id) ON DELETE SET NULL, owner_id INTEGER REFERENCES \"user\"(id) ON DELETE SET NULL, target_user_id INTEGER REFERENCES \"user\"(id) ON DELETE SET NULL, action TEXT NOT NULL, payload TEXT CHECK(payload IS NULL OR json_valid(payload)), client_ip TEXT, user_agent TEXT, created_at TIMESTAMP)",
	"CREATE INDEX audit_log_owner_created_idx ON audit_log(owner_id,created_at)",
	"CREATE TABLE unit (id INTEGER PRIMARY KEY AUTOINCREMENT, user_id INTEGER NOT NULL REFERENCES \"user\"(id) ON DELETE CASCADE ON UPDATE CASCADE, title_short TEXT NOT NULL CHECK(length(title_short)<=16), title_full TEXT NOT NULL CHECK(length(title_full)<=255), created_at TIMESTAMP, updated_at TIMESTAMP, deleted_at TIMESTAMP)",
	"CREATE UNIQUE INDEX unit_user_id_title_short_unique ON unit(user_id,title_short) WHERE deleted_at IS NULL",
	// Property is a read-support stub; its full migration follows the catalog module.
	"CREATE TABLE property (id INTEGER PRIMARY KEY AUTOINCREMENT, user_id INTEGER NOT NULL REFERENCES \"user\"(id) ON DELETE CASCADE, unit_id INTEGER REFERENCES unit(id) ON DELETE SET NULL, deleted_at TIMESTAMP)",
}
