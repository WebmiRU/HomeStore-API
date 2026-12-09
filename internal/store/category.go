package store

import (
	"context"
	"errors"
)

var ErrDuplicateCategory = errors.New("duplicate category")
var ErrCategorySelf = errors.New("category cannot be its own parent")
var ErrCategoryCycle = errors.New("category cycle")

type Category struct {
	ID         int64          `json:"id"`
	UserID     int64          `json:"user_id"`
	User       *UserBrief     `json:"user,omitempty"`
	Title      string         `json:"title"`
	ParentID   *int64         `json:"parent_id"`
	Parent     map[string]any `json:"parent"`
	ItemsCount int64          `json:"items_count"`
	Images     []Image        `json:"images"`
	CreatedAt  *string        `json:"created_at"`
	UpdatedAt  *string        `json:"updated_at"`
}
type CategoryPatch struct {
	Title  *string
	Parent NullableID
	Images []ImageAttach
}
type CategoryRepository interface {
	Categories(context.Context, int64, int64, int64) ([]Category, int64, error)
	Category(context.Context, int64, int64) (Category, error)
	CategoryProperties(context.Context, int64, int64) ([]Property, error)
	SaveCategory(context.Context, int64, int64, CategoryPatch, string, string) (Category, error)
	DeleteCategory(context.Context, int64, int64, string, string) error
}
