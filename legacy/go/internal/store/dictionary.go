package store

import (
	"context"
	"errors"
)

var ErrDuplicateDictionary = errors.New("dictionary title already exists")
var ErrDuplicateValue = errors.New("dictionary value title already exists")

type Dictionary struct {
	ID          int64              `json:"id"`
	UserID      int64              `json:"user_id"`
	User        *UserBrief         `json:"user,omitempty"`
	Title       string             `json:"title"`
	Values      *[]DictionaryValue `json:"values,omitempty"`
	ValuesCount int64              `json:"values_count"`
	CreatedAt   *string            `json:"created_at"`
	UpdatedAt   *string            `json:"updated_at"`
}
type DictionaryValue struct {
	ID           int64   `json:"id"`
	DictionaryID int64   `json:"dictionary_id"`
	Title        string  `json:"title"`
	CreatedAt    *string `json:"created_at"`
	UpdatedAt    *string `json:"updated_at"`
}
type DictionaryRepository interface {
	Dictionaries(context.Context, int64, int64, int64) ([]Dictionary, int64, error)
	Dictionary(context.Context, int64, int64) (Dictionary, error)
	SaveDictionary(context.Context, int64, int64, *string, []string, string, string) (Dictionary, error)
	DeleteDictionary(context.Context, int64, int64, string, string) error
	DictionaryValues(context.Context, int64, int64) ([]DictionaryValue, error)
	SaveDictionaryValue(context.Context, int64, int64, int64, *string, string, string) (DictionaryValue, error)
	DeleteDictionaryValue(context.Context, int64, int64, int64, string, string) error
}
