package store

import "context"

type ItemFilter struct {
	CategoryID, VendorID, StoreID *int64
	Limit, Offset                 int64
}
type ItemReadRepository interface {
	Items(context.Context, int64, ItemFilter) ([]ItemView, int64, error)
	Item(context.Context, int64, int64) (ItemView, error)
}
type ItemView struct {
	ID                                               int64
	OwnerID, StoreID, CategoryID, VendorID, Quantity *int64
	User                                             *UserBrief
	Title                                            string
	TitlePrint, CreatedAt, UpdatedAt                 *string
	ReleaseCode, PartialWriteoff                     bool
	Rights                                           []string
	IsOwner                                          bool
	Code                                             *string
	Codes                                            []string
	Store                                            []map[string]any
	Category, Vendor                                 map[string]any
	Images                                           []Image
	Properties                                       []map[string]any
	Partial                                          []map[string]any
	Conflicts                                        any
	Detail                                           bool
}
