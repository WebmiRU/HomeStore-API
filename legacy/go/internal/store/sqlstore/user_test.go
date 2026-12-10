package sqlstore

import (
	"context"
	"errors"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"strings"
	"testing"
)

func TestUserLifecycleSQLite(t *testing.T) {
	ctx := context.Background()
	d, err := Open(ctx, store.SQLite, "file::memory:?_pragma=foreign_keys(1)")
	if err != nil {
		t.Fatal(err)
	}
	defer d.Close()
	if err = d.MigrateSQLite(ctx); err != nil {
		t.Fatal(err)
	}
	name, email, password := "Initial", "a@example.test", "test-password"
	p := store.UserPatch{Name: &name, Email: &email, Password: &password}
	u, err := d.BootstrapUser(ctx, p)
	if err != nil {
		t.Fatal(err)
	}
	if _, err = d.BootstrapUser(ctx, p); !errors.Is(err, store.ErrBootstrapExists) {
		t.Fatal(err)
	}
	if _, err = d.Login(ctx, email, password, "", ""); err != nil {
		t.Fatal("bcrypt login", err)
	}
	if _, err = d.SaveUser(ctx, u.ID, 0, p, "", ""); !errors.Is(err, store.ErrDuplicateEmail) {
		t.Fatal(err)
	}
	email = "b@example.test"
	v, err := d.SaveUser(ctx, u.ID, 0, p, "", "")
	if err != nil {
		t.Fatal(err)
	}
	newName := "Changed"
	if _, err = d.SaveUser(ctx, u.ID, v.ID, store.UserPatch{Name: &newName}, "", ""); !errors.Is(err, store.ErrForbidden) {
		t.Fatal("cross account update", err)
	}
	if err = d.DeleteUser(ctx, u.ID, v.ID, "", ""); !errors.Is(err, store.ErrForbidden) {
		t.Fatal("cross account delete", err)
	}
	updated, err := d.SaveUser(ctx, v.ID, v.ID, store.UserPatch{Name: &newName}, "", "")
	if err != nil || updated.Name != newName {
		t.Fatal(updated, err)
	}
	login, err := d.Login(ctx, email, password, "", "")
	if err != nil {
		t.Fatal(err)
	}
	if err = d.DeleteUser(ctx, v.ID, v.ID, "", ""); err != nil {
		t.Fatal(err)
	}
	if _, err = d.Authenticate(ctx, login.Token, "", ""); !errors.Is(err, store.ErrUnauthorized) {
		t.Fatal("deleted user token", err)
	}
	list, total, err := d.Users(ctx, 0, 0)
	if err != nil || total != 1 || len(list) != 1 || list[0].ID != u.ID {
		t.Fatal(list, total, err)
	}
	rows, err := d.SQL.QueryContext(ctx, "SELECT payload FROM audit_log")
	if err != nil {
		t.Fatal(err)
	}
	defer rows.Close()
	for rows.Next() {
		var s string
		if err = rows.Scan(&s); err != nil {
			t.Fatal(err)
		}
		if strings.Contains(s, "$2y$") || strings.Contains(s, password) {
			t.Fatal("credential leaked in audit")
		}
	}
	if err = rows.Err(); err != nil {
		t.Fatal(err)
	}
}
