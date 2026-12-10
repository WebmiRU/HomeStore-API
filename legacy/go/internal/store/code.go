package store

import (
	"context"
	"time"
)

type CodeAgeBucket struct {
	Days  int    `json:"days"`
	Label string `json:"label"`
	Count int64  `json:"count"`
}
type OrphanCodeSummary struct {
	Total   int64           `json:"total"`
	Oldest  *string         `json:"oldest"`
	Newest  *string         `json:"newest"`
	Buckets []CodeAgeBucket `json:"buckets"`
}
type CodeConflictItem struct {
	ID    int64  `json:"id"`
	Title string `json:"title"`
}
type CodeConflict struct {
	Code  string             `json:"code"`
	Items []CodeConflictItem `json:"items"`
}
type CodeRepository interface {
	OrphanCodes(context.Context, int64, time.Time) (OrphanCodeSummary, error)
	DeleteOrphanCodes(context.Context, int64, int, time.Time) (int64, error)
	CodeConflicts(context.Context, int64, int64, int64) ([]CodeConflict, int64, error)
	SearchCode(context.Context, int64, string) (map[string]any, error)
}
