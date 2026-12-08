package api

import (
	"bytes"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"os"
	"reflect"
	"strings"
	"testing"
	"time"
)

// Live differential tests must target two ISOLATED databases populated from
// equivalent fixtures. Never point them at production. No response fields are
// silently excluded, and a missing endpoint is not reported as parity.
func TestLiveParity(t *testing.T){
	old,new:=os.Getenv("HOMESTORE_LARAVEL_URL"),os.Getenv("HOMESTORE_GO_URL")
	if old==""||new==""{t.Skip("set both isolated API URLs to run live differential tests")}
	tokenOld,tokenNew:=os.Getenv("HOMESTORE_LARAVEL_TOKEN"),os.Getenv("HOMESTORE_GO_TOKEN")
	if tokenOld==""||tokenNew==""{t.Fatal("both fixture tokens are required")}
	client:=&http.Client{Timeout:15*time.Second,CheckRedirect:func(*http.Request,[]*http.Request)error{return http.ErrUseLastResponse}}
	check:=func(method,path,oldToken,newToken string,expected int){
		t.Helper()
		a:=call(t,client,old,method,path,oldToken)
		b:=call(t,client,new,method,path,newToken)
		if a.status!=expected||b.status!=expected||!reflect.DeepEqual(a.json,b.json){
			t.Errorf("%s %s: Laravel %d %v; Go %d %v",method,path,a.status,a.json,b.status,b.json)
		}
	}
	check("GET","/health","","",200)
	for _,r:=range Routes(){
		if !r.Auth{continue}
		t.Run("anonymous/"+r.Method+r.Path,func(t *testing.T){check(r.Method,SamplePath(r.Path),"","",401)})
	}
	t.Run("authenticated/units",func(t *testing.T){check("GET","/unit/all",tokenOld,tokenNew,200)})
	if secondOld,secondNew:=os.Getenv("HOMESTORE_LARAVEL_TOKEN_2"),os.Getenv("HOMESTORE_GO_TOKEN_2");secondOld!=""&&secondNew!="" {
		t.Run("authenticated/second-owner",func(t *testing.T){check("GET","/unit/all",secondOld,secondNew,200)})
	} else if secondOld!=""||secondNew!="" {t.Fatal("both second-owner fixture tokens required")}
	t.Run("invalid-token",func(t *testing.T){check("GET","/unit/all","invalid-fixture-token","invalid-fixture-token",401)})
}
type response struct{status int;json any}
func call(t *testing.T,client *http.Client,base,method,path,token string)response{
	t.Helper()
	r,err:=http.NewRequest(method,strings.TrimRight(base,"/")+path,nil);if err!=nil{t.Fatal(err)}
	r.Header.Set("Accept","application/json")
	r.Header.Set("Accept-Language","ru")
	if token!=""{r.Header.Set("Authorization","Bearer "+token)}
	res,err:=client.Do(r);if err!=nil{t.Fatal(err)}
	defer res.Body.Close()
	body,err:=io.ReadAll(io.LimitReader(res.Body,4<<20));if err!=nil{t.Fatal(err)}
	var value any
	if len(bytes.TrimSpace(body))>0{
		dec:=json.NewDecoder(bytes.NewReader(body));dec.UseNumber()
		if err:=dec.Decode(&value);err!=nil{t.Fatal(fmt.Errorf("non-JSON response (%d) for %s",res.StatusCode,path))}
	}
	return response{res.StatusCode,value}
}

// This deliberately fails release validation until all routes have moved.
// Normal development tests run independently of this completeness gate.
func TestReleaseCoverage(t *testing.T){
	if os.Getenv("HOMESTORE_RELEASE_GATE")!="1"{t.Skip("release-only gate")}
	for _,r:=range Routes(){if !r.Implemented{t.Errorf("unported: %s %s",r.Method,r.Path)}}
}
