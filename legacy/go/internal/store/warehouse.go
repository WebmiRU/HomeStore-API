package store

import (
	"context"
	"errors"
	"slices"
)

var ErrSelfGrant = errors.New("cannot grant rights to yourself")

type Warehouse struct {
	ID        int64      `json:"id"`
	Title     string     `json:"title"`
	UserID    *int64     `json:"user_id"`
	User      *UserBrief `json:"user,omitempty"`
	Images    []Image    `json:"images"`
	Rights    []string   `json:"rights"`
	IsOwner   bool       `json:"is_owner"`
	CanCreate bool       `json:"can_create"`
	CreatedAt *string    `json:"created_at"`
	UpdatedAt *string    `json:"updated_at"`
}
type Image struct {
	ID           int64            `json:"id"`
	URL          string           `json:"url"`
	SHA256       string           `json:"sha256"`
	OriginalName *string          `json:"original_name"`
	MIME         *string          `json:"mime"`
	Width        *int64           `json:"width"`
	Height       *int64           `json:"height"`
	Size         *int64           `json:"size"`
	Thumbs       map[string]int64 `json:"thumbs"`
	Alt          *string          `json:"alt"`
	Weight       *int64           `json:"weight"`
	CreatedAt    *string          `json:"created_at"`
}
type ImageAttach struct {
	ID  int64
	Alt *string
}
type WarehousePatch struct {
	Title  *string
	UserID *int64
	Images []ImageAttach
}
type WarehouseRepository interface {
	Warehouses(context.Context, int64, int64, int64) ([]Warehouse, int64, error)
	Warehouse(context.Context, int64, int64) (Warehouse, error)
	SaveWarehouse(context.Context, int64, int64, WarehousePatch, string, string) (Warehouse, error)
	DeleteWarehouse(context.Context, int64, int64, string, string) error
}
type Grant struct {
	ID         int64          `json:"id"`
	EntityType string         `json:"entity_type"`
	EntityID   *int64         `json:"entity_id"`
	Warehouse  map[string]any `json:"warehouse"`
	User       *UserBrief     `json:"user"`
	Rights     []string       `json:"rights"`
	CreatedAt  *string        `json:"created_at"`
	UpdatedAt  *string        `json:"updated_at"`
	OwnerID    int64          `json:"-"`
	UserID     int64          `json:"-"`
}
type AccessRepository interface {
	Grants(context.Context, int64, int64) ([]Grant, error)
	SaveGrant(context.Context, int64, int64, int64, int64, []string, string, string) (Grant, error)
	DeleteGrant(context.Context, int64, int64, string, string) error
}

func FullRights() []string { return []string{"view", "create", "edit", "delete"} }
func NormalizeRights(input []string) []string {
	out := []string{}
	for _, r := range input {
		if slices.Contains(FullRights(), r) && !slices.Contains(out, r) {
			out = append(out, r)
		}
	}
	if len(out) > 0 && !slices.Contains(out, "view") {
		out = append(out, "view")
	}
	return out
}

type ReferenceError struct {
	Field string
	ID    int64
}

func (e *ReferenceError) Error() string { return "invalid reference: " + e.Field }
