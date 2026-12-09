package labelpdf

import (
	"bytes"
	"os"
	"strings"
	"testing"
)

func TestPDFRender(t *testing.T) {
	data, err := Render([]Label{{"018f0000-0000-7000-8000-000000000001", "Гайка М8"}}, Defaults())
	if err != nil {
		t.Fatal(err)
	}
	if path := os.Getenv("HOMESTORE_TEST_PDF"); path != "" {
		if err = os.WriteFile(path, data, 0600); err != nil {
			t.Fatal(err)
		}
	}
	if !bytes.HasPrefix(data, []byte("%PDF-")) || !bytes.Contains(data, []byte("%%EOF")) {
		t.Fatal("not a PDF")
	}
	o := Mini()
	labels := make([]Label, 188)
	for i := range labels {
		labels[i] = Label{"0123456789abcdef0123456789abcdef", ""}
	}
	data, err = Render(labels, o)
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Contains(data, []byte("/Count 2")) {
		t.Fatal("expected 2 pages")
	}
	o.CellWidth = 0
	if _, err = Render(labels, o); err == nil {
		t.Fatal("invalid layout accepted")
	}
	o = Defaults()
	o.Font = "not-a-font"
	if _, err = Render([]Label{{"code-0001", "text"}}, o); err == nil {
		t.Fatal("invalid font accepted")
	}
	o = Defaults()
	if _, err = Render([]Label{{"code-0001", strings.Repeat("W", 500)}}, o); err == nil {
		t.Fatal("overflowing label accepted")
	}
}
