package main

import (
	"context"
	"bufio"
	"fmt"
	"net/mail"
	"strings"
	"unicode/utf8"
	"errors"
	"flag"
	"log"
	"net/http"
	"os"
	"os/signal"
	"syscall"
	"time"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/api"
 "github.com/WebmiRU/HomeStore-API/go-backend/internal/media"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/webui"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store/sqlstore"
)

func main(){
	addr:=flag.String("listen","127.0.0.1:8081","HTTP listen address (LAN requires explicit configuration)")
	driver:=flag.String("db","sqlite","sqlite or postgres")
	initSQLite:=flag.Bool("init-sqlite",false,"initialize experimental SQLite schema then exit")
	bootstrap:=flag.Bool("bootstrap-user",false,"create first local SQLite user; read password from stdin, then exit")
	name:=flag.String("name","","initial user name")
	email:=flag.String("email","","initial user email")
	files:=flag.String("files","data/files","local image storage directory")
 flag.Parse()
	// No default file: the migration branch must not silently open or mutate
	// production databases. Pass an isolated fixture database explicitly.
	dsn:=os.Getenv("HOMESTORE_DSN")
	ctx,cancel:=context.WithTimeout(context.Background(),10*time.Second)
	db,err:=sqlstore.Open(ctx,store.Dialect(*driver),dsn)
	cancel()
	if err!=nil{log.Fatal("database connection failed; check driver and HOMESTORE_DSN")}
	defer db.Close()
	if *bootstrap{
		n,e:=strings.TrimSpace(*name),strings.TrimSpace(*email)
		if a,err:=mail.ParseAddress(e);n==""||utf8.RuneCountInString(n)>255||utf8.RuneCountInString(e)>255||err!=nil||a.Address!=e{log.Fatal("valid -name and -email required")}
		fmt.Fprintln(os.Stderr,"Read initial password from stdin (use a private pipe; terminal input is visible):")
		line,err:=bufio.NewReader(os.Stdin).ReadString('\n')
		if err!=nil&&len(line)==0{log.Fatal("password input required")}
		password:=strings.TrimRight(line,"\r\n")
		if utf8.RuneCountInString(password)<6||len(password)>72{log.Fatal("password must be at least 6 characters and at most 72 bytes")}
		if err:=db.MigrateSQLite(context.Background());err!=nil{log.Fatal(err)}
		u,err:=db.BootstrapUser(context.Background(),store.UserPatch{Name:&n,Email:&e,Password:&password});if err!=nil{log.Fatal(err)}
		log.Printf("Initial user created: %d",u.ID);return
	}
	if *initSQLite{if err:=db.MigrateSQLite(context.Background());err!=nil{log.Fatal(err)};return}
	blobs,err:=media.OpenLocal(*files);if err!=nil{log.Fatal("cannot open image storage: ",err)};defer blobs.Close();db.SetBlobs(blobs)
 srv:=&http.Server{Addr:*addr,Handler:webui.Handler(api.New(db),webui.Assets()),ReadHeaderTimeout:5*time.Second,ReadTimeout:30*time.Second,WriteTimeout:30*time.Second,IdleTimeout:60*time.Second,MaxHeaderBytes:1<<20}
	ctx,stop:=signal.NotifyContext(context.Background(),os.Interrupt,syscall.SIGTERM)
	defer stop()
	go func(){<-ctx.Done();shutdown,cancel:=context.WithTimeout(context.Background(),10*time.Second);defer cancel();_ = srv.Shutdown(shutdown)}()
	log.Printf("Embedded frontend available: %t",webui.Ready())
	log.Printf("EXPERIMENTAL Go API listening at %s; do not use production data",*addr)
	if err:=srv.ListenAndServe();err!=nil&&!errors.Is(err,http.ErrServerClosed){log.Fatal(err)}
}
