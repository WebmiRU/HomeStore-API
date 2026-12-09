package store

import (
	"context"
	"errors"
)

var ErrLabelListTitle = errors.New("label list title already exists")
var ErrLabelCount = errors.New("label count out of range")

type LabelList struct {
	Data      map[string]any
	Items     []ItemView
	Stores    []Storage
	Relations bool
	All       bool
}
type LabelListPatch struct {
	Title    *string
	Preset   NullableID
	PrintAll *bool
}
type LabelListRepository interface {
	LabelLists(context.Context, int64, int64, int64, bool) ([]LabelList, int64, error)
	LabelList(context.Context, int64, int64) (LabelList, error)
	SaveLabelList(context.Context, int64, int64, LabelListPatch, string, string) (LabelList, error)
	BlankLabelList(context.Context, int64, int64, string, string) (LabelList, error)
	DeleteLabelList(context.Context, int64, int64, string, string) error
	ChangeLabelListLink(context.Context, int64, int64, string, int64, bool) error
}
