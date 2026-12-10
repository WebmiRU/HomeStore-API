package store

import (
	"context"
	"errors"
)

var ErrDuplicateGroup = errors.New("property group title already exists")

type PropertyGroup struct {
	ID              int64      `json:"id"`
	UserID          int64      `json:"user_id"`
	User            *UserBrief `json:"user,omitempty"`
	Title           string     `json:"title"`
	PropertiesCount *int64     `json:"properties_count,omitempty"`
	CreatedAt       *string    `json:"created_at"`
	UpdatedAt       *string    `json:"updated_at"`
}
type GroupRepository interface {
	Groups(ctx context.Context, owner, limit, offset int64) ([]PropertyGroup, int64, error)
	Group(ctx context.Context, owner, id int64) (PropertyGroup, error)
	SaveGroup(ctx context.Context, owner, id int64, title *string, ip, agent string) (PropertyGroup, error)
	DeleteGroup(ctx context.Context, owner, id int64, ip, agent string) error
}
