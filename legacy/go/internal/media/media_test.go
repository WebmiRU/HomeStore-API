package media

import (
	"bytes"
	"context"
	"image"
	"image/color"
	"image/png"
	"os"
	"strings"
	"testing"
)

func TestStaticSVG(t *testing.T) {
	valid := []byte("<?xml version=\"1.0\"?><svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 100 100\"><defs><linearGradient id=\"a\"><stop offset=\"0\" stop-color=\"#fff\"/></linearGradient></defs><rect width=\"100\" height=\"100\" style=\"fill:url(#a);stroke:rgb(0,0,0)\"/></svg>")
	info, err := Inspect(valid)
	if err != nil || info.MIME != "image/svg+xml" || info.Width != nil {
		t.Fatal(info, err)
	}
	out, mime, err := Render(valid, Thumbnail{100, 100, "cover", "avif"})
	if err != nil || mime != info.MIME || !bytes.Equal(out, valid) {
		t.Fatal(mime, err)
	}
	for _, bad := range []string{
		"<svg xmlns=\"http://www.w3.org/2000/svg\"><script>alert(1)</script></svg>",
		"<svg xmlns=\"http://www.w3.org/2000/svg\" onload=\"x\"/>",
		"<svg xmlns=\"http://www.w3.org/2000/svg\"><use href=\"https://example.test/x.svg#x\"/></svg>",
		"<svg xmlns=\"http://www.w3.org/2000/svg\"><rect fill=\"url(https://example.test/x)\"/></svg>",
		"<!DOCTYPE svg [<!ENTITY x SYSTEM \"file:///etc/passwd\">]><svg xmlns=\"http://www.w3.org/2000/svg\"/>",
		"<?xml-stylesheet href=\"remote.css\"?><svg xmlns=\"http://www.w3.org/2000/svg\"/>",
		"<svg xmlns=\"http://www.w3.org/2000/svg\"><foreignObject/></svg>",
		"<svg xmlns=\"http://www.w3.org/2000/svg\"><rect style=\"fill:\\75rl(#a)\"/></svg>",
		"<svg xmlns=\"http://www.w3.org/2000/svg\"/><svg xmlns=\"http://www.w3.org/2000/svg\"/>",
	} {
		if CheckSVG([]byte(bad)) == nil {
			t.Fatal("unsafe SVG accepted", bad)
		}
	}
}
func TestRasterThumbnailFormats(t *testing.T) {
	img := image.NewNRGBA(image.Rect(0, 0, 96, 48))
	img.Set(10, 10, color.NRGBA{255, 0, 0, 255})
	var source bytes.Buffer
	if err := png.Encode(&source, img); err != nil {
		t.Fatal(err)
	}
	info, err := Inspect(source.Bytes())
	if err != nil || *info.Width != 96 || *info.Height != 48 {
		t.Fatal(info, err)
	}
	for _, format := range []string{"avif", "webp", "jpeg"} {
		for _, c := range []struct {
			crop string
			w, h int
		}{{"contain", 24, 12}, {"cover", 24, 24}} {
			b, mime, err := Render(source.Bytes(), Thumbnail{24, 24, c.crop, format})
			if err != nil || mime != mimeByFormat[format] {
				t.Fatal(format, mime, err)
			}
			got, actual, err := image.DecodeConfig(bytes.NewReader(b))
			if err != nil || actual != format || got.Width != c.w || got.Height != c.h {
				t.Fatal(format, actual, got, err)
			}
		}
	}
	b, _, err := Render(source.Bytes(), Thumbnail{160, 160, "contain", "jpeg"})
	if err != nil {
		t.Fatal(err)
	}
	got, _, err := image.DecodeConfig(bytes.NewReader(b))
	if err != nil || got.Width != 96 || got.Height != 48 {
		t.Fatal(got, err)
	}
}
func TestLocalBlob(t *testing.T) {
	l, err := OpenLocal(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	defer l.Close()
	key := "images/src/" + strings.Repeat("a", 64) + ".svg"
	b := []byte("original")
	if err = l.Put(context.Background(), key, b, "image/svg+xml"); err != nil {
		t.Fatal(err)
	}
	out, err := l.Get(context.Background(), key)
	if err != nil || !bytes.Equal(out, b) {
		t.Fatal(string(out), err)
	}
	if _, err = l.Get(context.Background(), "../secret"); err == nil {
		t.Fatal("traversal accepted")
	}
	if _, err = l.Get(context.Background(), "images/src/"+strings.Repeat("b", 64)+".svg"); !os.IsNotExist(err) {
		t.Fatal(err)
	}
}
