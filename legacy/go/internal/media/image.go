package media

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"image"
	"image/color"
	"image/draw"
	"image/jpeg"
	_ "image/png"
	"math"
	"strings"

	"github.com/gen2brain/avif"
	"github.com/gen2brain/webp"
	xdraw "golang.org/x/image/draw"
)

var ErrInvalidImage = errors.New("Разрешены форматы: PNG, JPEG, WEBP, AVIF, SVG")
var ErrImageSize = errors.New("Размер файла не должен превышать 20 МБ")
var ErrImageDimensions = errors.New("Слишком большие размеры изображения")

type Original struct {
	Hash, Path, MIME string
	Width, Height    *int64
	Size             int64
}

var mimeByFormat = map[string]string{"png": "image/png", "jpeg": "image/jpeg", "webp": "image/webp", "avif": "image/avif"}

func validDimensions(w, h int) bool {
	return w > 0 && h > 0 && w <= 16000 && h <= 16000 && int64(w)*int64(h) <= 40000000
}
func Inspect(data []byte) (Original, error) {
	var out Original
	if len(data) == 0 {
		return out, ErrInvalidImage
	}
	if len(data) > MaxOriginalBytes {
		return out, ErrImageSize
	}
	sum := sha256.Sum256(data)
	out.Hash = hex.EncodeToString(sum[:])
	out.Size = int64(len(data))
	prefix := bytes.TrimSpace(bytes.TrimPrefix(data, []byte{0xef, 0xbb, 0xbf}))
	if bytes.HasPrefix(prefix, []byte("<")) {
		if err := CheckSVG(data); err != nil {
			return out, err
		}
		out.MIME = "image/svg+xml"
		out.Path = "images/src/" + out.Hash + ".svg"
		return out, nil
	}
	c, format, err := image.DecodeConfig(bytes.NewReader(data))
	if err != nil {
		return out, ErrInvalidImage
	}
	mime, ok := mimeByFormat[format]
	if !ok {
		return out, ErrInvalidImage
	}
	if !validDimensions(c.Width, c.Height) {
		return out, ErrImageDimensions
	}
	width, height := int64(c.Width), int64(c.Height)
	out.Width = &width
	out.Height = &height
	ext := format
	if ext == "jpeg" {
		ext = "jpg"
	}
	out.MIME = mime
	out.Path = "images/src/" + out.Hash + "." + ext
	return out, nil
}

type Thumbnail struct {
	Width, Height int
	Crop, Format  string
}

func (t Thumbnail) MIME() string { return mimeByFormat[t.Format] }
func (t Thumbnail) Valid() bool {
	return t.Width > 0 && t.Height > 0 && t.Width <= 1600 && t.Height <= 1600 && (t.Crop == "cover" || t.Crop == "contain") && (t.Format == "avif" || t.Format == "webp" || t.Format == "jpeg")
}
func Fit(src image.Image, t Thumbnail) image.Image {
	b := src.Bounds()
	sw, sh := b.Dx(), b.Dy()
	scale := min(float64(t.Width)/float64(sw), float64(t.Height)/float64(sh))
	if t.Crop == "cover" {
		scale = max(float64(t.Width)/float64(sw), float64(t.Height)/float64(sh))
	}
	scale = min(1, scale)
	nw, nh := max(1, int(math.Round(float64(sw)*scale))), max(1, int(math.Round(float64(sh)*scale)))
	dw, dh := nw, nh
	if t.Crop == "cover" {
		dw, dh = min(t.Width, nw), min(t.Height, nh)
		cw, ch := min(sw, max(1, int(math.Round(float64(dw)/scale)))), min(sh, max(1, int(math.Round(float64(dh)/scale))))
		left, top := b.Min.X+(sw-cw)/2, b.Min.Y+(sh-ch)/2
		b = image.Rect(left, top, left+cw, top+ch)
	}
	dst := image.NewNRGBA(image.Rect(0, 0, dw, dh))
	xdraw.CatmullRom.Scale(dst, dst.Bounds(), src, b, draw.Src, nil)
	return dst
}
func Render(data []byte, t Thumbnail) ([]byte, string, error) {
	if !t.Valid() {
		return nil, "", ErrInvalidImage
	}
	info, err := Inspect(data)
	if err != nil {
		return nil, "", err
	}
	if info.MIME == "image/svg+xml" {
		return data, info.MIME, nil
	}
	img, _, err := image.Decode(bytes.NewReader(data))
	if err != nil {
		return nil, "", ErrInvalidImage
	}
	if !validDimensions(img.Bounds().Dx(), img.Bounds().Dy()) {
		return nil, "", ErrImageDimensions
	}
	dst := Fit(img, t)
	var buf bytes.Buffer
	switch t.Format {
	case "avif":
		err = avif.Encode(&buf, dst, avif.Options{Quality: 90, QualityAlpha: 100, Speed: 8})
	case "webp":
		err = webp.Encode(&buf, dst, webp.Options{Quality: 90, Method: 4})
	case "jpeg":
		flat := image.NewRGBA(dst.Bounds())
		draw.Draw(flat, flat.Bounds(), image.NewUniform(color.White), image.Point{}, draw.Src)
		draw.Draw(flat, flat.Bounds(), dst, dst.Bounds().Min, draw.Over)
		err = jpeg.Encode(&buf, flat, &jpeg.Options{Quality: 90})
	}
	if err != nil {
		return nil, "", err
	}
	return buf.Bytes(), t.MIME(), nil
}
func OriginalFilename(name string) string {
	name = strings.ReplaceAll(name, "\\", "/")
	if i := strings.LastIndex(name, "/"); i >= 0 {
		name = name[i+1:]
	}
	name = strings.Map(func(r rune) rune {
		if r < 32 || r == 127 {
			return -1
		}
		return r
	}, name)
	r := []rune(name)
	if len(r) > 255 {
		name = string(r[:255])
	}
	if name == "" {
		name = "image"
	}
	return name
}
