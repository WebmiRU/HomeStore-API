package store

import (
	"context"
	"errors"
)

var ErrForbidden = errors.New("operation forbidden")
var ErrDuplicateEmail = errors.New("email already exists")
var ErrBootstrapExists = errors.New("initial user already exists")
var ErrPasswordLength = errors.New("password exceeds bcrypt byte limit")

type UserPatch struct{ Name, Email, Password *string }
type UserRepository interface {
	Users(context.Context, int64, int64) ([]User, int64, error)
	User(context.Context, int64) (User, error)
	SaveUser(context.Context, int64, int64, UserPatch, string, string) (User, error)
	DeleteUser(context.Context, int64, int64, string, string) error
}
