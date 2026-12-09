// Package labelpdf renders printable DataMatrix labels in pure Go.
package labelpdf

import (
	"bytes"
	"compress/zlib"
	"errors"
	"fmt"
	"image/color"
	"io"
	"io/fs"
	"math"
	"strings"
	"unicode/utf8"

	"github.com/boombuler/barcode/datamatrix"
	"github.com/go-pdf/fpdf"
	"golang.org/x/image/font/sfnt"
)

// ErrFontsUnavailable means the installation has no external font resources.
var ErrFontsUnavailable = errors.New("PDF fonts unavailable; install the data/fonts directory")

type Label struct{ Code, Title string }
type Options struct {
	PageWidth, PageHeight, MarginTop, MarginRight, MarginBottom, MarginLeft float64
	CellWidth, CellHeight, PadTop, PadRight, PadBottom, PadLeft             float64
	BarcodeSize, Gap, FontMin, FontMax, FontStep, LineHeight                float64
	Position, Font                                                          string
	ShowText                                                                bool
}

func Defaults() Options {
	return Options{210, 297, 10, 10, 10, 10, 78, 23, 3, 5, 5, 5, 13, 2, 5, 24, .5, 1.25, "left", "robotocondensedb", true}
}
func Mini() Options {
	o := Defaults()
	o.CellWidth = 16
	o.CellHeight = 16
	o.PadTop = 3
	o.PadRight = 3
	o.PadBottom = 3
	o.PadLeft = 3
	o.BarcodeSize = 10
	o.Gap = 0
	o.ShowText = false
	return o
}
func FromMap(m map[string]any) (Options, error) {
	o := Defaults()
	for _, f := range []struct {
		key string
		ptr *float64
	}{
		{"page_width", &o.PageWidth}, {"page_height", &o.PageHeight}, {"page_margin_top", &o.MarginTop}, {"page_margin_right", &o.MarginRight}, {"page_margin_bottom", &o.MarginBottom}, {"page_margin_left", &o.MarginLeft}, {"cell_width", &o.CellWidth}, {"cell_height", &o.CellHeight}, {"cell_pad_top", &o.PadTop}, {"cell_pad_right", &o.PadRight}, {"cell_pad_bottom", &o.PadBottom}, {"cell_pad_left", &o.PadLeft}, {"barcode_size", &o.BarcodeSize}, {"barcode_text_gap", &o.Gap}, {"font_size_min", &o.FontMin}, {"font_size_max", &o.FontMax}, {"font_size_step", &o.FontStep}, {"line_height_factor", &o.LineHeight},
	} {
		if raw, ok := m[f.key]; ok {
			n, ok := raw.(float64)
			if !ok {
				return o, fmt.Errorf("invalid %s", f.key)
			}
			*f.ptr = n
		}
	}
	if raw, ok := m["barcode_position"]; ok {
		v, ok := raw.(string)
		if !ok {
			return o, errors.New("invalid barcode position")
		}
		o.Position = v
	}
	if raw, ok := m["font_family"]; ok {
		v, ok := raw.(string)
		if !ok {
			return o, errors.New("invalid font family")
		}
		o.Font = v
	}
	if raw, ok := m["show_text"]; ok {
		v, ok := raw.(bool)
		if !ok {
			return o, errors.New("invalid show_text")
		}
		o.ShowText = v
	}
	if f, ok := m["font"].(map[string]any); ok {
		if k, ok := f["key"].(string); ok {
			o.Font = k
		}
	}
	return o, o.Validate()
}
func (o Options) Validate() error {
	for _, v := range []float64{o.PageWidth, o.PageHeight, o.MarginTop, o.MarginRight, o.MarginBottom, o.MarginLeft, o.CellWidth, o.CellHeight, o.PadTop, o.PadRight, o.PadBottom, o.PadLeft, o.BarcodeSize, o.Gap, o.FontMin, o.FontMax, o.FontStep, o.LineHeight} {
		if math.IsNaN(v) || math.IsInf(v, 0) || v < 0 || v > 2000 {
			return errors.New("invalid label dimensions")
		}
	}
	w, h := o.PageWidth-o.MarginLeft-o.MarginRight, o.PageHeight-o.MarginTop-o.MarginBottom
	if o.CellWidth < 1 || o.CellHeight < 1 || w < o.CellWidth || h < o.CellHeight {
		return errors.New("label cell does not fit on page")
	}
	iw, ih := o.CellWidth-o.PadLeft-o.PadRight, o.CellHeight-o.PadTop-o.PadBottom
	if o.BarcodeSize < 1 || iw+1e-8 < o.BarcodeSize || ih+1e-8 < o.BarcodeSize {
		return errors.New("barcode does not fit in label")
	}
	if o.Position != "left" && o.Position != "right" {
		return errors.New("invalid barcode position")
	}
	if o.ShowText && iw-o.BarcodeSize-o.Gap <= 0 {
		return errors.New("no space for label text")
	}
	if o.FontMin < 1 || o.FontMax < o.FontMin || o.FontMax > 72 || o.FontStep < .1 || o.LineHeight < .5 || o.LineHeight > 5 {
		return errors.New("invalid font sizing")
	}
	return nil
}
func (o Options) grid() (int, int) {
	return int(math.Floor((o.PageWidth-o.MarginLeft-o.MarginRight)/o.CellWidth + 1e-9)), int(math.Floor((o.PageHeight-o.MarginTop-o.MarginBottom)/o.CellHeight + 1e-9))
}
func fontKey(key string) string {
	// Standard PDF fonts do not have Cyrillic coverage. Use the closest
	// embedded Unicode family; TrueType catalog keys retain their actual font.
	key = strings.ToLower(key)
	switch key {
	case "helvetica", "pdfahelvetica":
		return "dejavusans"
	case "helveticab", "pdfahelveticab":
		return "dejavusansb"
	case "helveticai", "pdfahelveticai":
		return "dejavusansi"
	case "helveticabi", "pdfahelveticabi":
		return "dejavusansbi"
	case "courier", "pdfacourier":
		return "dejavusansmono"
	case "courierb", "pdfacourierb":
		return "dejavusansmonob"
	case "courieri", "pdfacourieri":
		return "dejavusansmonoi"
	case "courierbi", "pdfacourierbi":
		return "dejavusansmonobi"
	case "times", "pdfatimes":
		return "dejavuserif"
	case "timesb", "pdfatimesb":
		return "dejavuserifb"
	case "timesi", "pdfatimesi":
		return "dejavuserifi"
	case "timesbi", "pdfatimesbi":
		return "dejavuserifbi"
	}
	return key
}
func loadFont(fonts fs.FS, key string) ([]byte, *sfnt.Font, error) {
	key = fontKey(key)
	// Only flat resource names are accepted. Never read arbitrary user paths.
	if strings.ContainsAny(key, "/\\.") {
		return nil, nil, errors.New("invalid font key")
	}
	if fonts == nil {
		return nil, nil, ErrFontsUnavailable
	}
	file, err := fonts.Open(key + ".z")
	if err != nil {
		if errors.Is(err, fs.ErrNotExist) {
			return nil, nil, fmt.Errorf("font %q is not installed", key)
		}
		return nil, nil, ErrFontsUnavailable
	}
	defer file.Close()
	info, err := file.Stat()
	if err != nil || !info.Mode().IsRegular() || info.Size() > 16<<20 {
		return nil, nil, errors.New("invalid font resource")
	}
	z, err := zlib.NewReader(io.LimitReader(file, 16<<20))
	if err != nil {
		return nil, nil, err
	}
	defer z.Close()
	raw, err := io.ReadAll(io.LimitReader(z, (32<<20)+1))
	if err != nil {
		return nil, nil, err
	}
	if len(raw) > 32<<20 {
		return nil, nil, errors.New("font resource is too large")
	}
	f, err := sfnt.Parse(raw)
	return raw, f, err
}
func validateGlyphs(f *sfnt.Font, text string) error {
	var b sfnt.Buffer
	for _, r := range text {
		if r == '\n' || r == '\r' || r == '\t' {
			continue
		}
		if r > 0xffff {
			return fmt.Errorf("character U+%X is not supported by PDF font encoding", r)
		}
		idx, err := f.GlyphIndex(&b, r)
		if err != nil {
			return err
		}
		if idx == 0 {
			return fmt.Errorf("font does not contain character U+%04X", r)
		}
	}
	return nil
}

// Greedy wrapping splits oversized words by rune instead of letting text
// overflow a label or overlap its code.
func wrap(pdf *fpdf.Fpdf, text string, width float64) []string {
	lines := []string{}
	line := ""
	for _, word := range strings.Fields(text) {
		candidate := word
		if line != "" {
			candidate = line + " " + word
		}
		if pdf.GetStringWidth(candidate) <= width {
			line = candidate
			continue
		}
		if line != "" {
			lines = append(lines, line)
			line = ""
		}
		for _, r := range word {
			if line != "" && pdf.GetStringWidth(line+string(r)) > width {
				lines = append(lines, line)
				line = ""
			}
			line += string(r)
		}
	}
	if line != "" {
		lines = append(lines, line)
	}
	return lines
}
func drawText(pdf *fpdf.Fpdf, o Options, x, y, w, h float64, title string) error {
	for size := o.FontMax; ; size = math.Max(o.FontMin, size-o.FontStep) {
		pdf.SetFont("label", "", size)
		lines := wrap(pdf, title, w*.98)
		lh := size * 25.4 / 72 * o.LineHeight
		fits := float64(len(lines))*lh <= h
		for _, line := range lines {
			if pdf.GetStringWidth(line) > w {
				fits = false
			}
		}
		if fits {
			top := y + (h-float64(len(lines))*lh)/2
			for i, line := range lines {
				pdf.SetXY(x, top+float64(i)*lh)
				pdf.CellFormat(w, lh, line, "", 0, "C", false, 0, "")
			}
			return pdf.Error()
		}
		if size <= o.FontMin {
			return errors.New("label title does not fit at minimum font size")
		}
	}
}
func Render(fonts fs.FS, labels []Label, o Options) ([]byte, error) {
	if len(labels) == 0 || len(labels) > 10000 {
		return nil, errors.New("label count must be between 1 and 10000")
	}
	if err := o.Validate(); err != nil {
		return nil, err
	}
	cols, rows := o.grid()
	capacity := cols * rows
	if capacity <= 0 || (len(labels)+capacity-1)/capacity > 500 {
		return nil, errors.New("too many PDF pages")
	}
	pdf := fpdf.NewCustom(&fpdf.InitType{UnitStr: "mm", Size: fpdf.SizeType{Wd: o.PageWidth, Ht: o.PageHeight}})
	pdf.SetMargins(0, 0, 0)
	pdf.SetAutoPageBreak(false, 0)
	pdf.SetCellMargin(0)
	pdf.SetCompression(true)
	var font *sfnt.Font
	needText := false
	for _, l := range labels {
		if o.ShowText && strings.TrimSpace(l.Title) != "" {
			needText = true
			break
		}
	}
	if needText {
		raw, f, err := loadFont(fonts, o.Font)
		if err != nil {
			return nil, err
		}
		font = f
		pdf.AddUTF8FontFromBytes("label", "", raw)
		if pdf.Err() {
			return nil, pdf.Error()
		}
	}
	for i, l := range labels {
		if l.Code == "" || !utf8.ValidString(l.Code) || utf8.RuneCountInString(l.Code) > 255 || utf8.RuneCountInString(l.Title) > 500 {
			return nil, fmt.Errorf("invalid label %d", i+1)
		}
		if i%capacity == 0 {
			pdf.AddPage()
		}
		k := i % capacity
		x := o.MarginLeft + float64(k%cols)*o.CellWidth
		y := o.MarginTop + float64(k/cols)*o.CellHeight
		pdf.SetDrawColor(0, 0, 0)
		pdf.SetFillColor(0, 0, 0)
		pdf.SetLineWidth(.2)
		pdf.Rect(x, y, o.CellWidth, o.CellHeight, "D")
		iw, ih := o.CellWidth-o.PadLeft-o.PadRight, o.CellHeight-o.PadTop-o.PadBottom
		bx, tx := x+o.PadLeft, x+o.PadLeft+o.BarcodeSize+o.Gap
		if o.Position == "right" {
			bx = x + o.CellWidth - o.PadRight - o.BarcodeSize
			tx = x + o.PadLeft
		}
		if !o.ShowText {
			bx = x + o.PadLeft + (iw-o.BarcodeSize)/2
		}
		by := y + o.PadTop + (ih-o.BarcodeSize)/2
		matrix, err := datamatrix.Encode(l.Code)
		if err != nil {
			return nil, fmt.Errorf("label %d: %w", i+1, err)
		}
		b := matrix.Bounds()
		if b.Dx() == 0 || b.Dx() != b.Dy() {
			return nil, errors.New("invalid DataMatrix dimensions")
		}
		// One white module quiet zone on every side, with vector black modules.
		module := o.BarcodeSize / float64(b.Dx()+2)
		for yy := 0; yy < b.Dy(); yy++ {
			for xx := 0; xx < b.Dx(); {
				dark := func(n int) bool {
					return color.GrayModel.Convert(matrix.At(b.Min.X+n, b.Min.Y+yy)).(color.Gray).Y < 128
				}
				if !dark(xx) {
					xx++
					continue
				}
				start := xx
				for xx < b.Dx() && dark(xx) {
					xx++
				}
				pdf.Rect(bx+float64(start+1)*module, by+float64(yy+1)*module, float64(xx-start)*module, module, "F")
			}
		}
		if o.ShowText && strings.TrimSpace(l.Title) != "" {
			if err = validateGlyphs(font, l.Title); err != nil {
				return nil, fmt.Errorf("label %d: %w", i+1, err)
			}
			if err = drawText(pdf, o, tx, y+o.PadTop, iw-o.BarcodeSize-o.Gap, ih, l.Title); err != nil {
				return nil, fmt.Errorf("label %d: %w", i+1, err)
			}
		}
		if pdf.Err() {
			return nil, pdf.Error()
		}
	}
	var out bytes.Buffer
	if err := pdf.Output(&out); err != nil {
		return nil, err
	}
	return out.Bytes(), nil
}
