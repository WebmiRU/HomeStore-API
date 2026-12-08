package store

import (
	"context"
	"errors"
)
var ErrInvalidQuantity=errors.New("quantity must not be negative")
var ErrPartialSettings=errors.New("invalid partial property configuration")
type ItemPartialInput struct {
	PropertyID int64
	Step float64
	FullReason bool
	Sort int64
}
type ItemCreate struct {
	Title string
	TitlePrint *string
	StoreID,CategoryID,VendorID,Quantity *int64
	ReleaseCode bool
	Codes []string
	Properties []ItemPropertyInput
	Partial []ItemPartialInput
	Images []ImageAttach
}
type ItemWriteRepository interface {
	CreateItem(context.Context,int64,ItemCreate,string,string)(ItemView,error)
	DeleteItem(context.Context,int64,int64,string,string)error
}
