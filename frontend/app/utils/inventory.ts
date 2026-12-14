export type Mode = 'presence' | 'quantity'
export type Entry = {entry_key:string;item_id:number|null;store_id:number|null;title:string;expected:number|null;actual:number;method:'unchecked'|'presence'|'quantity'|'mixed';kind:'expected'|'misplaced'|'unknown';codes:string[]}
export type Location = {id:number;parent_id:number|null;title:string}
export type Snapshot = {id?:number;session_key?:string;root_kind:string;root_id:number;title:string;locations:Location[];entries:Entry[];mode?:Mode|'mixed';finished_at?:string|null;resolved?:string[]}
export type Action = {session_key:string;request_key:string;root_kind:string;root_id:number;action:'scan'|'manual'|'undo'|'finish';mode:Mode;code?:string;entry_key?:string;quantity?:number}
export function inventoryKey(){return Array.from(crypto.getRandomValues(new Uint8Array(20)), n=>n.toString(16).padStart(2,'0')).join('')}
export class InventoryError extends Error {constructor(public status:number,message:string){super(message)}}
export async function inventoryApi<T>(path:string,body?:unknown,method=body===undefined?'GET':'POST'):Promise<T>{
  const token=localStorage.getItem('home-store-token')
  const r=await fetch('/api/inventory'+path,{method,headers:{...(token?{Authorization:'Bearer '+token}:{}),...(body===undefined?{}:{'Content-Type':'application/json'})},body:body===undefined?undefined:JSON.stringify(body),cache:'no-store',signal:AbortSignal.timeout(30000)})
  if(!r.ok){const v=await r.json().catch(()=>null);throw new InventoryError(r.status,typeof v?.message==='string'?v.message:typeof v?.error==='string'?v.error:'HTTP '+r.status)}
  return r.json()
}
export function entryStatus(e:Entry):'found'|'missing'|'shortage'|'extra'|'misplaced'|'unknown'{
  if(e.kind!=='expected')return e.kind
  const n=e.expected??1
  if(e.method==='unchecked'||(e.actual===0&&n>0))return 'missing'
  if(e.actual<n)return 'shortage'
  if(e.actual>n)return 'extra'
  return 'found'
}
