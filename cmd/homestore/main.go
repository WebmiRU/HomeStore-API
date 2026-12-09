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
 "path/filepath"
 "log/slog"
 "github.com/WebmiRU/HomeStore-API/go-backend/internal/appconfig"
 "github.com/WebmiRU/HomeStore-API/go-backend/internal/consolelog"
	"syscall"
	"time"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/api"
 "github.com/WebmiRU/HomeStore-API/go-backend/internal/media"
 "github.com/WebmiRU/HomeStore-API/go-backend/internal/s3store"
 "github.com/WebmiRU/HomeStore-API/go-backend/internal/systemadmin"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/webui"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store/sqlstore"
)

func main(){
 consolelog.Setup()
 configPath:=flag.String("config","","path to config.json (default: project root or beside executable)")
	addr:=flag.String("listen","127.0.0.1:8081","HTTP listen address (LAN requires explicit configuration)")
	driver:=flag.String("db","sqlite","sqlite or postgres")
	initSQLite:=flag.Bool("init-sqlite",false,"initialize experimental SQLite schema then exit")
	bootstrap:=flag.Bool("bootstrap-user",false,"create first local SQLite user; read password from stdin, then exit")
	name:=flag.String("name","","initial user name")
	email:=flag.String("email","","initial user email")
	files:=flag.String("files","data/files","local image storage directory")
 flag.Parse()
 explicit:=map[string]bool{};flag.Visit(func(f *flag.Flag){explicit[f.Name]=true})
 dsn:=os.Getenv("HOMESTORE_DSN")
 // Import/CI use explicit DSNs and must not create or alter the user's config.
 var cfg *appconfig.File
 if dsn==""||explicit["config"]{
  if *configPath==""{
   exe,err:=os.Executable();if err!=nil{log.Fatal("cannot locate executable")}
   *configPath=filepath.Join(filepath.Dir(exe),"config.json")
   // go run / GoLand create temporary executables outside the source tree.
   // Released binaries (including build/HomeStore.exe) keep adjacent config.
   if cwd,e:=os.Getwd();e==nil{
    if _,e=os.Stat(filepath.Join(cwd,"go.mod"));e==nil{
     rel,e:=filepath.Rel(cwd,exe)
     if e!=nil||rel==".."||strings.HasPrefix(rel,".."+string(os.PathSeparator)){*configPath=filepath.Join(cwd,"config.json")}
    }
   }
  }
  var err error;cfg,err=appconfig.Open(*configPath);if err!=nil{log.Fatal("cannot load configuration: ",err)}
  c:=cfg.Get()
  if !explicit["listen"]{*addr=c.Listen};if !explicit["db"]{*driver=c.Database.Driver}
  if !explicit["files"]{*files=appconfig.Resolve(cfg.Base(),c.Images.Path)}
  if dsn==""{if *driver!=c.Database.Driver{log.Fatal("driver override requires HOMESTORE_DSN")};dsn,err=c.DSN(cfg.Base());if err!=nil{log.Fatal("cannot prepare database path")}}
 }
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
		if cfg!=nil&&os.Getenv("HOMESTORE_DSN")==""{c:=cfg.Get();c.AdminUserID=u.ID;if err=cfg.Save(c);err!=nil{log.Fatal("user created but administrator configuration could not be saved")}}
  slog.Info("Initial user created","id",u.ID,"success",true);return
	}
	if *driver=="sqlite" && (*initSQLite||cfg!=nil){if err:=db.MigrateSQLite(context.Background());err!=nil{log.Fatal("SQLite migration failed: ",err)};slog.Info("SQLite schema ready","success",true)}
 if *initSQLite{if *driver!="sqlite"{log.Fatal("-init-sqlite requires SQLite")};return}
	var blobs media.Blobs
 if cfg!=nil&&cfg.Get().Images.Type=="s3"&&!explicit["files"]{
  c:=cfg.Get();client,e:=s3store.FromConfig(c,c.Images.S3ID);if e!=nil{log.Fatal("invalid image S3 configuration")};blobs=media.S3Blobs{Client:client}
 }else{local,e:=media.OpenLocal(*files);if e!=nil{log.Fatal("cannot open image storage: ",e)};defer local.Close();blobs=local}
 db.SetBlobs(blobs)
 handler:=api.New(db)
 if cfg!=nil&&os.Getenv("HOMESTORE_DSN")==""&&!explicit["files"]&&!explicit["listen"]{
  if err:=systemadmin.Initialize(context.Background(),cfg,db);err!=nil{log.Fatal("cannot initialize system administrator")}
  if cfg.Get().AdminUserID==0{slog.Warn("No initial account; run with -bootstrap-user -name NAME -email EMAIL before signing in")}
  handler=systemadmin.New(cfg,db,blobs,handler)
 }
 srv:=&http.Server{Addr:*addr,Handler:webui.Handler(handler,webui.Assets()),ReadHeaderTimeout:5*time.Second,ReadTimeout:30*time.Second,WriteTimeout:30*time.Second,IdleTimeout:60*time.Second,MaxHeaderBytes:1<<20}
	ctx,stop:=signal.NotifyContext(context.Background(),os.Interrupt,syscall.SIGTERM)
	defer stop()
	go func(){<-ctx.Done();shutdown,cancel:=context.WithTimeout(context.Background(),10*time.Second);defer cancel();_ = srv.Shutdown(shutdown)}()
	if webui.Ready(){slog.Info("Embedded frontend available: true","success",true)}else{slog.Warn("Embedded frontend available: false")}
	slog.Info("HomeStore HTTP server starting","address",*addr)
	if err:=srv.ListenAndServe();err!=nil&&!errors.Is(err,http.ErrServerClosed){log.Fatal(err)}
}
