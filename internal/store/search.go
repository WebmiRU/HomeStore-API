package store

import "context"

type SearchResult struct {
	Type    string         `json:"type"`
	Rank    float64        `json:"rank"`
	Sim     float64        `json:"sim"`
	Payload map[string]any `json:"payload"`
}
type SearchRepository interface {
	Search(context.Context, int64, string) ([]SearchResult, error)
}
