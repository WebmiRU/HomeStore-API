package store

import (
	"context"
	"errors"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/labelpdf"
	"time"
)

var ErrPrintPreset = errors.New("У списка этикеток нет шаблона — назначьте шаблон и повторите")
var ErrPrintEmpty = errors.New("Нет кодов для генерации этикеток")

type PrintJob struct {
	Title   string
	Labels  []labelpdf.Label
	Options map[string]any
	Total   int64
}
type PrintRepository interface {
	LabelPrintJob(context.Context, int64, int64) (PrintJob, error)
	OrphanPrintJob(context.Context, int64, int, time.Time) (PrintJob, error)
	RecordLabelPrint(context.Context, int64, int, string, string) error
}
