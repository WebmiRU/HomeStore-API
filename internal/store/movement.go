package store

import "context"

type MovementFilter struct {
	Direction, Comment, From, To            string
	ItemID                                  *int64
	OnlyReversals, OnlyReversed, OnlyActive bool
	Limit, Offset                           int64
}
type MovementRepository interface {
	Movements(context.Context, int64, MovementFilter) ([]map[string]any, int64, error)
	Movement(context.Context, int64, int64) (map[string]any, error)
	MovementSummary(context.Context, int64, MovementFilter) (map[string]any, error)
}
type MovementRow struct {
	ItemID, OwnerID                                        *int64
	ItemTitle                                              string
	Quantity                                               int64
	Before, After, SourceRowID, ReleasedCodeID, PropertyID *int64
	PropertyTitle                                          *string
	Amount, PropertyBefore, PropertyAfter                  *float64
}
