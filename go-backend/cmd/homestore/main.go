package main

import (
	"context"
	"errors"
	"flag"
	"log"
	"net/http"
	"os"
	"os/signal"
	"syscall"
	"time"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/api"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/webui"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store/sqlstore"
)

func main(){
	addr:=flag.String("listen","127.0.0.1:8080","HTTP listen address (LAN requires explicit configuration)")
	driver:=flag.String("db","sqlite","sqlite or postgres")
	initSQLite:=flag.Bool("init-sqlite",false,"initialize experimental SQLite schema then exit")
	flag.Parse()
	// No default file: the migration branch must not silently open or mutate
	// production databases. Pass an isolated fixture database explicitly.
	dsn:=os.Getenv("HOMESTORE_DSN")
	ctx,cancel:=context.WithTimeout(context.Background(),10*time.Second)
	db,err:=sqlstore.Open(ctx,store.Dialect(*driver),dsn)
	cancel()
	if err!=nil{log.Fatal("database connection failed; check driver and HOMESTORE_DSN")}
	defer db.Close()
	if *initSQLite{if err:=db.MigrateSQLite(context.Background());err!=nil{log.Fatal(err)};return}
	srv:=&http.Server{Addr:*addr,Handler:webui.Handler(api.New(db),webui.Assets()),ReadHeaderTimeout:5*time.Second,ReadTimeout:30*time.Second,WriteTimeout:30*time.Second,IdleTimeout:60*time.Second,MaxHeaderBytes:1<<20}
	ctx,stop:=signal.NotifyContext(context.Background(),os.Interrupt,syscall.SIGTERM)
	defer stop()
	go func(){<-ctx.Done();shutdown,cancel:=context.WithTimeout(context.Background(),10*time.Second);defer cancel();_ = srv.Shutdown(shutdown)}()
	log.Printf("Embedded frontend available: %t",webui.Ready())
	log.Printf("EXPERIMENTAL Go API listening at %s; do not use production data",*addr)
	if err:=srv.ListenAndServe();err!=nil&&!errors.Is(err,http.ErrServerClosed){log.Fatal(err)}
}
