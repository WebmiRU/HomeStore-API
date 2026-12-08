package api

import (
	"bytes"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"os"
	"reflect"
	"regexp"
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
	t.Run("login-logout",func(t *testing.T){
		for _,c:=range []struct{body,locale string}{
			{`{"email":"a@example.test","password":"wrong"}`,"ru"},
			{`{"email":"a@example.test","password":"wrong"}`,"en"},
			{`{"email":"a@example.test"}`,"ru"},
		}{
			a:=callBody(t,client,old,"POST","/login","",c.body,c.locale)
			b:=callBody(t,client,new,"POST","/login","",c.body,c.locale)
			if a.status!=422||b.status!=422||!reflect.DeepEqual(a.json,b.json){t.Errorf("login validation: Laravel %d %v; Go %d %v",a.status,a.json,b.status,b.json)}
		}
		body:=`{"email":"a@example.test","password":"fixture-password"}`
		a:=callBody(t,client,old,"POST","/login","",body,"ru")
		b:=callBody(t,client,new,"POST","/login","",body,"ru")
		if a.status!=200||b.status!=200{t.Fatalf("login status: Laravel %d Go %d",a.status,b.status)}
		extract:=func(r response)(string,map[string]any){
			t.Helper()
			m,ok:=r.json.(map[string]any);if !ok{t.Fatal("invalid login object")}
			tok,ok:=m["token"].(string);if !ok||!regexp.MustCompile("^[0-9a-f]{128}$").MatchString(tok){t.Fatal("invalid token format")}
			delete(m,"token")
			return tok,m
		}
		ta,ma:=extract(a);tb,mb:=extract(b)
		if !reflect.DeepEqual(ma,mb){t.Errorf("login user contract differs: %v vs %v",ma,mb)}
		check("GET","/unit/all",ta,tb,200)
		check("POST","/logout",ta,tb,204)
		check("GET","/unit/all",ta,tb,401)
	})
}
type response struct{status int;json any}
func call(t *testing.T,client *http.Client,base,method,path,token string)response{
	return callBody(t,client,base,method,path,token,"","ru")
}
func callBody(t *testing.T,client *http.Client,base,method,path,token,body,locale string)response{
	t.Helper()
	r,err:=http.NewRequest(method,strings.TrimRight(base,"/")+path,strings.NewReader(body));if err!=nil{t.Fatal(err)}
	if body!=""{r.Header.Set("Content-Type","application/json")}
	r.Header.Set("Accept","application/json")
	r.Header.Set("Accept-Language",locale)
	if token!=""{r.Header.Set("Authorization","Bearer "+token)}
	res,err:=client.Do(r);if err!=nil{t.Fatal(err)}
	defer res.Body.Close()
	raw,err:=io.ReadAll(io.LimitReader(res.Body,4<<20));if err!=nil{t.Fatal(err)}
	var value any
	if len(bytes.TrimSpace(raw))>0{
		dec:=json.NewDecoder(bytes.NewReader(raw));dec.UseNumber()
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
