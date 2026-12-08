package api

import (
	"os"
	"reflect"
	"regexp"
	"strings"
	"testing"
)

// Detect additions/removals/auth changes in the reference routes file. The
// runtime HTTP differential suite is still the authoritative behavior check.
func TestManifestMatchesLaravelRoutes(t *testing.T) {
	php, err := os.ReadFile("../../../routes/api.php")
	if err != nil { t.Fatal(err) }
	type signature struct { Method, Path string; Auth bool }
	want := map[signature]bool{}
	got := map[signature]bool{}
	prefix, protected := "", false
	group := regexp.MustCompile("^Route::prefix\\('([^']+)'\\)")
	route := regexp.MustCompile("^Route::(get|post|put|patch|delete)\\('([^']+)'")
	for _, raw := range strings.Split(string(php), "\n") {
		line := strings.TrimSpace(raw)
		if strings.HasPrefix(line, "Route::middleware('auth.token')") { protected = true }
		if m:=group.FindStringSubmatch(line);m!=nil { prefix=m[1];continue }
		if line=="});" { if prefix!=""{prefix=""}else{protected=false};continue }
		if m:=route.FindStringSubmatch(line);m!=nil {
			path:="/"+strings.Trim(strings.Trim(prefix,"/")+"/"+strings.Trim(m[2],"/"),"/")
			key:=signature{strings.ToUpper(m[1]),path,protected}
			if want[key]{t.Fatalf("duplicate reference route: %+v",key)}
			want[key]=true
		}
	}
	for _,r:=range Routes(){
		key:=signature{r.Method,r.Path,r.Auth}
		if got[key]{t.Fatalf("duplicate manifest route: %+v",key)}
		got[key]=true
	}
	if !reflect.DeepEqual(got,want){
		for k:=range want{if !got[k]{t.Errorf("missing from Go manifest: %+v",k)}}
		for k:=range got{if !want[k]{t.Errorf("not in Laravel reference: %+v",k)}}
	}
}
