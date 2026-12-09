package store

import (
	"context"
	"errors"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/stock"
)

type OperationPart struct {
	PropertyID int64
	Amount     stock.Decimal
}
type OperationInput struct {
	Code     string
	ItemID   *int64
	Quantity int64
	Parts    []OperationPart
}
type OperationResult struct {
	Operation map[string]any
	Rows      []map[string]any
}
type OperationValidation struct{ Message string }

func (e *OperationValidation) Error() string { return e.Message }

var ErrCodedReplenishment = errors.New("У предмета, который живёт по кодам, количество считается по кодам — добавьте коды в карточке")

type OperationRepository interface {
	ApplyOperation(context.Context, int64, string, *string, []OperationInput, string, string) (OperationResult, error)
	ReverseOperation(context.Context, int64, int64, *string, []ReverseSelection) (map[string]any, error)
	CorrectStock(context.Context, int64, *string, []CorrectionInput, string, string) (map[string]any, error)
}

type ReverseSelection struct {
	RowID, Quantity int64
	Amount          *stock.Decimal
}

type CorrectionInput struct {
	ItemID     int64
	Quantity   *int64
	Properties []OperationPart
}
