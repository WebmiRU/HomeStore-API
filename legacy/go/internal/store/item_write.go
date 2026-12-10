package store

import (
	"context"
	"errors"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/stock"
)

var ErrInvalidQuantity = errors.New("quantity must not be negative")
var ErrPartialSettings = errors.New("invalid partial property configuration")

type ItemPartialInput struct {
	PropertyID int64
	Step       float64
	FullReason bool
	Sort       int64
}
type ItemCreate struct {
	Title                                   string
	TitlePrint                              *string
	StoreID, CategoryID, VendorID, Quantity *int64
	ReleaseCode                             bool
	Codes                                   []string
	Properties                              []ItemPropertyInput
	Partial                                 []ItemPartialInput
	Images                                  []ImageAttach
}
type ItemWriteRepository interface {
	CreateItem(context.Context, int64, ItemCreate, string, string) (ItemView, error)
	DeleteItem(context.Context, int64, int64, string, string) error
	UpdateItem(context.Context, int64, int64, ItemUpdate, string, string) (ItemView, error)
}

var ErrPartialQuantity = errors.New("quantity is determined by consumable stock")

type ItemUpdate struct {
	Values         ItemCreate
	Present        map[string]bool
	Decisions      map[int64]string
	ActualQuantity *int64
	ActualTotals   map[int64]stock.Decimal
}
type NormPrompt struct {
	Rows []map[string]any
}

func (e *NormPrompt) Error() string {
	return "Норма изменилась — укажите, пересчитать штуки или оставить"
}
