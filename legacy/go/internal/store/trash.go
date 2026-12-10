package store

import "context"

type TrashEntry struct {
	ID          int64  `json:"id"`
	Title       string `json:"title"`
	DeletedAt   string `json:"deleted_at"`
	DeletedDate string `json:"deleted_date"`
}
type TrashRepository interface {
	TrashCounts(context.Context, int64) (map[string]int64, error)
	TrashList(context.Context, int64, string, int64, int64) ([]TrashEntry, int64, error)
	TrashRestore(context.Context, int64, string, []int64) (int, map[string]string, error)
	TrashPurge(context.Context, int64, string, []int64) ([]string, error)
}
