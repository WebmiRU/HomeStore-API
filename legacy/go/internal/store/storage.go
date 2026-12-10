package store

import (
	"context"
	"errors"
)

var ErrStoreCycle = errors.New("store tree cycle")
var ErrStoreLocation = errors.New("store cannot have both warehouse and parent")
var ErrCodeStoreConflict = errors.New("code already bound to another store")
var ErrCodeItemConflict = errors.New("code already bound to an item")

type Storage struct {
	ID          int64            `json:"id"`
	UserID      *int64           `json:"user_id"`
	User        *UserBrief       `json:"user,omitempty"`
	Title       string           `json:"title"`
	TitlePrint  *string          `json:"title_print"`
	ParentID    *int64           `json:"parent_id"`
	WarehouseID *int64           `json:"warehouse_id"`
	RootID      *int64           `json:"-"`
	Warehouse   map[string]any   `json:"warehouse"`
	Rights      []string         `json:"rights"`
	IsOwner     bool             `json:"is_owner"`
	CanCreate   bool             `json:"can_create"`
	CanEdit     bool             `json:"can_edit"`
	CanDelete   bool             `json:"can_delete"`
	CreatedAt   *string          `json:"created_at"`
	UpdatedAt   *string          `json:"updated_at"`
	DeletedAt   *string          `json:"-"`
	Parents     []map[string]any `json:"parents"`
	Code        *string          `json:"code"`
	Images      []Image          `json:"images"`
}
type NullableString struct {
	Present bool
	Value   *string
}
type StoragePatch struct {
	Title             *string
	TitlePrint, Code  NullableString
	Parent, Warehouse NullableID
	Images            []ImageAttach
}
type StorageRepository interface {
	Storages(context.Context, int64, int64, int64) ([]Storage, int64, error)
	Storage(context.Context, int64, int64) (Storage, error)
	SaveStorage(context.Context, int64, int64, StoragePatch, string, string) (Storage, error)
	DeleteStorage(context.Context, int64, int64, string, string) error
}
