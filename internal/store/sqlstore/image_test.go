package sqlstore

import(
 "context"
 "bytes"
 "errors"
 "testing"
 "github.com/WebmiRU/HomeStore-API/go-backend/internal/media"
 "github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
)
func TestImageLifecycleSQLite(t *testing.T){
 ctx:=context.Background();d,err:=Open(ctx,store.SQLite,"file::memory:?_pragma=foreign_keys(1)");if err!=nil{t.Fatal(err)};defer d.Close()
 if err=d.MigrateSQLite(ctx);err!=nil{t.Fatal(err)}
 b,err:=media.OpenLocal(t.TempDir());if err!=nil{t.Fatal(err)};defer b.Close();d.SetBlobs(b)
 if _,err=d.SQL.ExecContext(ctx,"INSERT INTO \"user\"(id,name,email) VALUES(1,'A','a@a.test'),(2,'B','b@b.test')");err!=nil{t.Fatal(err)}
 title:="Home";owner:=int64(1);w,err:=d.SaveWarehouse(ctx,1,0,store.WarehousePatch{Title:&title,UserID:&owner},"","");if err!=nil{t.Fatal(err)}
 svg:=[]byte("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"><rect width=\"10\" height=\"10\" fill=\"red\"/></svg>")
 img,attached,err:=d.UploadImage(ctx,1,"warehouse",w.ID,"red.svg",svg,"","");if err!=nil||!attached||img.MIME==nil||*img.MIME!="image/svg+xml"{t.Fatal(img,attached,err)}
 if _,err=d.SaveGrant(ctx,1,0,w.ID,2,[]string{"view"},"","");err!=nil{t.Fatal(err)}
 if _,_,err=d.UploadImage(ctx,2,"warehouse",w.ID,"red.svg",svg,"","");!errors.Is(err,store.ErrForbidden){t.Fatal(err)}
 dup,attached,err:=d.UploadImage(ctx,1,"warehouse",w.ID,"duplicate.svg",svg,"","");if err!=nil||attached||dup.ID!=img.ID{t.Fatal(dup,attached,err)}
 alt:="Red";img,err=d.EditImage(ctx,1,"warehouse",w.ID,img.ID,&alt,"","");if err!=nil||img.Alt==nil||*img.Alt!=alt{t.Fatal(img,err)}
 if err=d.ReorderImages(ctx,1,"warehouse",w.ID,[]int64{img.ID},"","");err!=nil{t.Fatal(err)}
 out,mime,err:=d.ReadImage(ctx,"48x48_cover",img.SHA256,"");if err!=nil||mime!="image/svg+xml"||!bytes.Equal(out,svg){t.Fatal(mime,err)}
 if err=d.DetachImage(ctx,1,"warehouse",w.ID,img.ID,"","");err!=nil{t.Fatal(err)}
 view,err:=d.Warehouse(ctx,1,w.ID);if err!=nil||len(view.Images)!=0{t.Fatal(view,err)}
 if _,err=d.SaveUserAvatar(ctx,2,1,"red.svg",svg,"","");!errors.Is(err,store.ErrForbidden){t.Fatal(err)}
 if _,err=d.SaveUserAvatar(ctx,1,1,"red.svg",svg,"","");err!=nil{t.Fatal(err)}
 v,err:=d.SaveVendor(ctx,1,0,store.VendorPatch{Title:&title},"","");if err!=nil{t.Fatal(err)}
 v,err=d.SaveVendorLogo(ctx,1,v.ID,"red.svg",svg,"","");if err!=nil||v.LogoID==nil||*v.LogoID!=img.ID{t.Fatal(v,err)}
 v,err=d.SaveVendorLogo(ctx,1,v.ID,"",nil,"","");if err!=nil||v.LogoID!=nil{t.Fatal(v,err)}
 var count int;if err=d.SQL.QueryRowContext(ctx,"SELECT count(*) FROM image").Scan(&count);err!=nil||count!=1{t.Fatal(count,err)}
}
