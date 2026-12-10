package store

import (
	"context"
	"errors"
)

var ErrDuplicateProperty = errors.New("property title already exists")

type PropertyReferenceError struct{ Field string }

func (e *PropertyReferenceError) Error() string { return "invalid property reference: " + e.Field }

type Property struct {
	ID                            int64
	UserID                        int64
	User                          *UserBrief
	Title                         string
	Type                          string
	GroupID, UnitID, DictionaryID *int64
	Group, Unit, Dictionary       map[string]any
	ValuesCount                   *int64
	CreatedAt, UpdatedAt          *string
}
type NullableID struct {
	Present bool
	Value   *int64
}
type PropertyPatch struct {
	Title, Type             *string
	Group, Unit, Dictionary NullableID
}
type PropertyRepository interface {
	Properties(context.Context, int64, int64, int64) ([]Property, int64, error)
	Property(context.Context, int64, int64) (Property, error)
	SaveProperty(context.Context, int64, int64, PropertyPatch, string, string) (Property, error)
	DeleteProperty(context.Context, int64, int64, string, string) error
}
