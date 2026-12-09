package store

import "context"

type ImageRepository interface {
 UploadImage(context.Context,int64,string,int64,string,[]byte,string,string)(Image,bool,error)
 EditImage(context.Context,int64,string,int64,int64,*string,string,string)(Image,error)
 ReorderImages(context.Context,int64,string,int64,[]int64,string,string)error
 DetachImage(context.Context,int64,string,int64,int64,string,string)error
 ReadImage(context.Context,string,string,string)([]byte,string,error)
}
