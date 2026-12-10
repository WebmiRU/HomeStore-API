package store

import "context"

type ContentsRepository interface {
	Contents(context.Context, int64, int64, bool) (ContentsNode, error)
	ContentsItems(context.Context, int64, int64) ([]ContentsItem, error)
}
type ContentsItem struct {
	ID    int64          `json:"id"`
	Title string         `json:"title"`
	Image map[string]any `json:"image"`
}
type ContentsNode struct {
	ID          int64          `json:"id"`
	Title       string         `json:"title"`
	Kind        string         `json:"kind"`
	Deleted     bool           `json:"deleted"`
	Image       map[string]any `json:"image"`
	ItemsCount  int            `json:"items_count"`
	Items       []ContentsItem `json:"items"`
	ItemsHidden int            `json:"items_hidden"`
	ItemsTotal  int            `json:"items_total"`
	Children    []ContentsNode `json:"children"`
}
