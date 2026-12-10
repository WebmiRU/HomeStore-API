package store

import (
	"context"
	"slices"
)

type Options struct {
	MenuOrder             []string `json:"menu_order"`
	MenuHidden            []string `json:"menu_hidden"`
	OperationMode         string   `json:"operation_mode"`
	Locale                string   `json:"locale"`
	LinkClick             string   `json:"link_click"`
	RememberOperationMode bool     `json:"remember_operation_mode"`
	Theme                 string   `json:"theme"`
	Accent                string   `json:"accent"`
}
type OptionPatch struct {
	MenuOrder                                       *[]string
	MenuHidden                                      *[]string
	OperationMode, Locale, LinkClick, Theme, Accent *string
	RememberOperationMode                           *bool
}

func Defaults() Options {
	return Options{[]string{}, []string{}, "search", "ru", "navigate", true, "system", "blue"}
}
func (o Options) Merge(p OptionPatch) Options {
	if p.MenuOrder != nil {
		o.MenuOrder = *p.MenuOrder
	}
	if p.MenuHidden != nil {
		o.MenuHidden = *p.MenuHidden
	}
	if p.OperationMode != nil {
		o.OperationMode = *p.OperationMode
	}
	if p.Locale != nil {
		o.Locale = *p.Locale
	}
	if p.LinkClick != nil {
		o.LinkClick = *p.LinkClick
	}
	if p.RememberOperationMode != nil {
		o.RememberOperationMode = *p.RememberOperationMode
	}
	if p.Theme != nil {
		o.Theme = *p.Theme
	}
	if p.Accent != nil {
		o.Accent = *p.Accent
	}
	return o
}
func (o Options) Changed(n Options) []string {
	keys := []string{}
	if !slices.Equal(o.MenuOrder, n.MenuOrder) {
		keys = append(keys, "menu_order")
	}
	if !slices.Equal(o.MenuHidden, n.MenuHidden) {
		keys = append(keys, "menu_hidden")
	}
	if o.OperationMode != n.OperationMode {
		keys = append(keys, "operation_mode")
	}
	if o.Locale != n.Locale {
		keys = append(keys, "locale")
	}
	if o.LinkClick != n.LinkClick {
		keys = append(keys, "link_click")
	}
	if o.RememberOperationMode != n.RememberOperationMode {
		keys = append(keys, "remember_operation_mode")
	}
	if o.Theme != n.Theme {
		keys = append(keys, "theme")
	}
	if o.Accent != n.Accent {
		keys = append(keys, "accent")
	}
	return keys
}

type OptionRepository interface {
	Options(ctx context.Context, owner int64) (Options, error)
	SaveOptions(ctx context.Context, owner int64, p OptionPatch, ip, agent string) (Options, error)
}
