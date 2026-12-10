package s3store

import (
	"context"
	"errors"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/appconfig"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"strings"
	"testing"
)

func TestObjectRoundTrip(t *testing.T) {
	var saved []byte
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path != "/bucket-test/backups/test.zip" || !strings.HasPrefix(r.Header.Get("Authorization"), "AWS4-HMAC-SHA256 Credential=key/") {
			t.Error("wrong request")
		}
		if r.Method == "PUT" {
			saved, _ = io.ReadAll(r.Body)
			if r.Header.Get("X-Amz-Content-Sha256") != hexSHA(saved) {
				t.Error("wrong payload hash")
			}
			return
		}
		if saved == nil {
			w.WriteHeader(404)
			return
		}
		w.Write(saved)
	}))
	defer srv.Close()
	c, e := New(appconfig.S3{Endpoint: srv.URL, Bucket: "bucket-test", Region: "us-east-1", AccessKey: "key", SecretKey: "secret", PathStyle: true})
	if e != nil {
		t.Fatal(e)
	}
	ctx := context.Background()
	if _, _, e = c.Open(ctx, "backups/test.zip"); !errors.Is(e, os.ErrNotExist) {
		t.Fatal(e)
	}
	if e = c.PutBytes(ctx, "backups/test.zip", []byte("fixture"), "application/zip"); e != nil {
		t.Fatal(e)
	}
	r, _, e := c.Open(ctx, "backups/test.zip")
	if e != nil {
		t.Fatal(e)
	}
	defer r.Close()
	b, _ := io.ReadAll(r)
	if string(b) != "fixture" {
		t.Fatal(string(b))
	}
	if _, _, e = c.Open(ctx, "../x"); e == nil {
		t.Fatal("traversal accepted")
	}
}
