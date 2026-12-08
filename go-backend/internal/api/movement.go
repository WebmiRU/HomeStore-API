package api

import (
	"errors"
	"net/http"
	"strconv"
	"strings"
	"time"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
)
func movementFilter(r *http.Request,history bool)store.MovementFilter{
	q:=r.URL.Query()
	page,_:=strconv.ParseInt(q.Get("page"),10,64);if page<1||page>1<<40{page=1}
	limit:=int64(50);if n,err:=strconv.ParseInt(q.Get("per_page"),10,64);err==nil{limit=min(max(n,10),200)}
	f:=store.MovementFilter{Limit:limit,Offset:(page-1)*limit}
	if history{id,ok:=inputID(r,"model");if ok&&id>0{f.ItemID=&id};return f}
	f.Direction=strings.TrimSpace(q.Get("direction"));f.Comment=strings.TrimSpace(q.Get("comment"))
	if id,err:=strconv.ParseInt(q.Get("item_id"),10,64);err==nil&&id!=0{f.ItemID=&id}
	truth:=func(k string)bool{switch strings.ToLower(q.Get(k)){case "1","true","on","yes":return true};return false}
	f.OnlyReversals=truth("only_reversals");f.OnlyReversed=truth("only_reversed");f.OnlyActive=truth("only_active")
	now:=time.Now().UTC();day:=time.Date(now.Year(),now.Month(),now.Day(),0,0,0,0,time.UTC)
	date:=func(t time.Time)string{return t.Format("2006-01-02 15:04:05")}
	switch q.Get("period"){
	case "today":f.From=date(day);f.To=date(day.AddDate(0,0,1).Add(-time.Second))
	case "week":start:=day.AddDate(0,0,-(int(day.Weekday())+6)%7);f.From=date(start);f.To=date(start.AddDate(0,0,7).Add(-time.Second))
	case "month":start:=time.Date(day.Year(),day.Month(),1,0,0,0,0,time.UTC);f.From=date(start);f.To=date(start.AddDate(0,1,0).Add(-time.Second))
	case "custom":
		if t,err:=time.Parse("2006-01-02",q.Get("date_from"));err==nil{f.From=date(t)}
		if t,err:=time.Parse("2006-01-02",q.Get("date_to"));err==nil{f.To=date(t.AddDate(0,0,1).Add(-time.Second))}
	}
	return f
}
func movementReadHandler(repo store.Repository,route string)http.HandlerFunc{
	return func(w http.ResponseWriter,r *http.Request){
		s,ok:=repo.(store.MovementRepository);if !ok{internalError(w,errors.New("movement repository unavailable"));return}
		actor:=r.Context().Value(ownerKey{}).(int64)
		id,valid:=inputID(r,"model")
		if !valid{jsonResponse(w,404,map[string]string{"message":"Not Found"});return}
		if route=="/stock-operation/{model}"{
			x,err:=s.Movement(r.Context(),actor,id)
			if errors.Is(err,store.ErrNotFound){jsonResponse(w,404,map[string]string{"message":"No query results for model [App\\Models\\StockOperation] "+r.PathValue("model")});return}
			if err!=nil{internalError(w,err);return};jsonResponse(w,200,map[string]any{"data":x});return
		}
		f:=movementFilter(r,route=="/item/{model}/movements")
		if route=="/stock-operation/summary"{x,err:=s.MovementSummary(r.Context(),actor,f);if err!=nil{internalError(w,err);return};jsonResponse(w,200,x);return}
		list,total,err:=s.Movements(r.Context(),actor,f);if err!=nil{internalError(w,err);return}
		paginate(w,r,list,f.Offset/f.Limit+1,total,f.Limit)
	}
}
