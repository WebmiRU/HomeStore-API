package api

import (
	"context"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/labelpdf"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"net/http/httptest"
	"os"
	"strings"
	"testing"
	"time"
)

type printFake struct {
	fakeRepo
	printed int
}

func (f *printFake) LabelPrintJob(context.Context, int64, int64) (store.PrintJob, error) {
	return store.PrintJob{Title: "Тест", Labels: []labelpdf.Label{{Code: "test-code", Title: "Гайка"}}}, nil
}
func (f *printFake) OrphanPrintJob(context.Context, int64, int, time.Time) (store.PrintJob, error) {
	return store.PrintJob{Total: 10, Labels: []labelpdf.Label{{Code: "orphan-code"}}}, nil
}
func (f *printFake) RecordLabelPrint(_ context.Context, _ int64, n int, _, _ string) error {
	f.printed = n
	return nil
}
func TestPDFEndpoints(t *testing.T) {
	f := &printFake{}
	h := New(f, os.DirFS("../../resources/fonts"))
	for _, x := range []struct{ method, path, body string }{{"POST", "/label/generate", "{\"labels\":[{\"code\":\"test-code\",\"title\":\"Гайка\"}]}"}, {"GET", "/label-list/1/generate", ""}, {"GET", "/code/orphans/preview", ""}} {
		r := httptest.NewRequest(x.method, x.path, strings.NewReader(x.body))
		r.Header.Set("Authorization", "Bearer valid")
		r.Header.Set("Content-Type", "application/json")
		w := httptest.NewRecorder()
		h.ServeHTTP(w, r)
		if w.Code != 200 || w.Header().Get("Content-Type") != "application/pdf" || !strings.HasPrefix(w.Body.String(), "%PDF-") {
			t.Fatal(x.path, w.Code, w.Body.String())
		}
		if x.path == "/code/orphans/preview" && (w.Header().Get("X-Codes-Total") != "10" || w.Header().Get("X-Codes-Rendered") != "1") {
			t.Fatal(w.Header())
		}
	}
	if f.printed != 1 {
		t.Fatal(f.printed)
	}
}
