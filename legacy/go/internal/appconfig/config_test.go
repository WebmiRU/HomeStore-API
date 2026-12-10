package appconfig

import (
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestDefaultsAndSecrets(t *testing.T) {
	p := filepath.Join(t.TempDir(), "config.json")
	f, e := Open(p)
	if e != nil {
		t.Fatal(e)
	}
	c := f.Get()
	if c.Database.SQLitePath != "data/database.sqlite" || !c.Backup.IncludeConfig || (c.Backup.IncludeDBCredentials || c.Backup.IncludeS3Credentials) || c.Listen != "127.0.0.1:8081" {
		t.Fatal("unexpected defaults")
	}
	c.Database.Postgres.Password = "secret"
	c.S3 = []S3{{ID: "a", Name: "a", Endpoint: "https://s3.example.test", Region: "us-east-1", Bucket: "test", AccessKey: "key", SecretKey: "secret2"}}
	if e = f.Save(c); e != nil {
		t.Fatal(e)
	}
	f, e = Open(p)
	if e != nil || f.Get().Database.Postgres.Password != "secret" {
		t.Fatal(e)
	}
	b, _ := json.Marshal(f.Get().ForBackup(false, false))
	if strings.Contains(string(b), "secret") && strings.Contains(string(b), "\"secret\"") {
		t.Fatal("backup leaked credentials")
	}
	if f.Get().ForBackup(false, false).S3[0].SecretKey != "" || f.Get().ForBackup(true, true).S3[0].SecretKey != "secret2" {
		t.Fatal("bad redaction")
	}
	dsn, e := c.DSN(f.Base())
	if e != nil || !strings.HasPrefix(dsn, "file:///") {
		t.Fatal(dsn, e)
	}
	if _, e = os.Stat(p); e != nil {
		t.Fatal(e)
	}
}
func TestInvalidConfigNotOverwritten(t *testing.T) {
	p := filepath.Join(t.TempDir(), "config.json")
	if e := os.WriteFile(p, []byte("{bad"), 0600); e != nil {
		t.Fatal(e)
	}
	if _, e := Open(p); e == nil {
		t.Fatal("invalid config accepted")
	}
	b, _ := os.ReadFile(p)
	if string(b) != "{bad" {
		t.Fatal("overwritten")
	}
}

func TestIndependentBackupCredentials(t *testing.T) {
	c := Default()
	c.Database.Postgres.Password = "db-secret"
	c.S3 = []S3{{SecretKey: "s3-secret", AccessKey: "key"}}
	a := c.ForBackup(true, false)
	b := c.ForBackup(false, true)
	if a.Database.Postgres.Password != "db-secret" || a.S3[0].SecretKey != "" || b.Database.Postgres.Password != "" || b.S3[0].SecretKey != "s3-secret" {
		t.Fatal("independent backup redaction failed")
	}
}

func TestListenIndependentOfUserMode(t *testing.T) {
	c := Default()
	if !c.SingleUserMode || !c.LoopbackOnly() {
		t.Fatal("single-user loopback defaults required")
	}
	for _, single := range []bool{true, false} {
		c.SingleUserMode = single
		for _, addr := range []string{"0.0.0.0:8081", "192.168.1.1:8081", "[::]:8081", "[fd00::1]:8081", "127.0.0.1:8081", "[::1]:8081", "localhost:8081", "203.0.113.1:8081"} {
			c.Listen = addr
			if err := c.Validate(); err != nil {
				t.Fatalf("%s: %v", addr, err)
			}
		}
		for _, addr := range []string{"example.com:8081", "192.168.1.1:0", "127.0.0.1:65536", "bad", ":8081"} {
			c.Listen = addr
			if c.Validate() == nil {
				t.Fatalf("invalid listen address accepted: %s", addr)
			}
		}
	}
	c.Listen = "0.0.0.0:8081"
	if c.LoopbackOnly() {
		t.Fatal("wildcard listener is not loopback-only")
	}
}
