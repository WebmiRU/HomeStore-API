package appconfig
import("testing";"path/filepath";"os";"strings";"encoding/json")
func TestDefaultsAndSecrets(t *testing.T){
 p:=filepath.Join(t.TempDir(),"config.json");f,e:=Open(p);if e!=nil{t.Fatal(e)}
 c:=f.Get();if c.Database.SQLitePath!="data/database.sqlite"||!c.Backup.IncludeConfig||c.Backup.IncludeCredentials||c.Listen!="127.0.0.1:8081"{t.Fatal("unexpected defaults")}
 c.Database.Postgres.Password="secret";c.S3=[]S3{{ID:"a",Name:"a",Endpoint:"https://s3.example.test",Region:"us-east-1",Bucket:"test",AccessKey:"key",SecretKey:"secret2"}}
 if e=f.Save(c);e!=nil{t.Fatal(e)};f,e=Open(p);if e!=nil||f.Get().Database.Postgres.Password!="secret"{t.Fatal(e)}
 b,_:=json.Marshal(f.Get().ForBackup(false));if strings.Contains(string(b),"secret")&&strings.Contains(string(b),"\"secret\""){t.Fatal("backup leaked credentials")}
 if f.Get().ForBackup(false).S3[0].SecretKey!=""||f.Get().ForBackup(true).S3[0].SecretKey!="secret2"{t.Fatal("bad redaction")}
 dsn,e:=c.DSN(f.Base());if e!=nil||!strings.HasPrefix(dsn,"file:///"){t.Fatal(dsn,e)}
 if _,e=os.Stat(p);e!=nil{t.Fatal(e)}
}
func TestInvalidConfigNotOverwritten(t *testing.T){p:=filepath.Join(t.TempDir(),"config.json");if e:=os.WriteFile(p,[]byte("{bad"),0600);e!=nil{t.Fatal(e)};if _,e:=Open(p);e==nil{t.Fatal("invalid config accepted")};b,_:=os.ReadFile(p);if string(b)!="{bad"{t.Fatal("overwritten")}}
