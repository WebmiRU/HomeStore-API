package store

import (
	"context"
	"errors"
)

var ErrDuplicateVendor = errors.New("duplicate vendor")

type Vendor struct {
	ID          int64            `json:"id"`
	UserID      int64            `json:"user_id"`
	User        *UserBrief       `json:"user,omitempty"`
	Title       string           `json:"title"`
	Description *string          `json:"description"`
	LogoID      *int64           `json:"logo_id"`
	LogoURL     *string          `json:"logo_url"`
	LogoSHA     *string          `json:"logo_sha"`
	LogoWidth   *int64           `json:"logo_width"`
	LogoHeight  *int64           `json:"logo_height"`
	LogoThumbs  map[string]int64 `json:"logo_thumbs"`
	CreatedAt   *string          `json:"created_at"`
	UpdatedAt   *string          `json:"updated_at"`
}
type VendorPatch struct {
	Title              *string
	DescriptionPresent bool
	Description        *string
}
type VendorRepository interface {
	Vendors(context.Context, int64, int64, int64) ([]Vendor, int64, error)
	Vendor(context.Context, int64, int64) (Vendor, error)
	SaveVendor(context.Context, int64, int64, VendorPatch, string, string) (Vendor, error)
	DeleteVendor(context.Context, int64, int64, string, string) error
}
