package store

import (
	"context"
	"errors"
)

var ErrPresetTitle = errors.New("label preset title already exists")
var ErrPresetSystem = errors.New("system label preset is read-only")

type LabelPresetRepository interface {
	LabelPresets(context.Context, int64, int64, int64) ([]map[string]any, int64, error)
	LabelPreset(context.Context, int64, int64) (map[string]any, error)
	SaveLabelPreset(context.Context, int64, int64, map[string]any, string, string) (map[string]any, error)
	DeleteLabelPreset(context.Context, int64, int64, string, string) error
}
type PresetNumericField struct {
	Name string
	Min  float64
}

var PresetNumericFields = []PresetNumericField{
	{"page_width", 1},
	{"page_height", 1},
	{"page_margin_top", 0},
	{"page_margin_right", 0},
	{"page_margin_bottom", 0},
	{"page_margin_left", 0},
	{"cell_width", 1},
	{"cell_height", 1},
	{"cell_pad_top", 0},
	{"cell_pad_right", 0},
	{"cell_pad_bottom", 0},
	{"cell_pad_left", 0},
	{"barcode_text_gap", 0},
	{"barcode_size", 1},
	{"font_size_min", 1},
	{"font_size_max", 1},
	{"font_size_step", 0.1},
	{"line_height_factor", 0.5},
}
