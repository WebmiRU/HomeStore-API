package store

import (
	"context"
	"time"
)

type AuditFilter struct {
	Action, Entity  string
	Actor, EntityID *int64
	From, To        *time.Time
}
type AuditRepository interface {
	AuditEntries(context.Context, int64, AuditFilter, int64, int64) ([]map[string]any, int64, error)
	AuditStats(context.Context, int64, AuditFilter, []string, string, int) ([]map[string]any, error)
	AuditPartialSummary(context.Context, int64, AuditFilter) ([]map[string]any, error)
	AuditBalance(context.Context, int64, AuditFilter) (map[string]any, error)
}
