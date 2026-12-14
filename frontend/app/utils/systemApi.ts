export type StorageLocation = { type: 'local' | 's3'; path: string; s3_id: string }
export type BackupOptions = {
  include_images: boolean
  include_config: boolean
  include_db_credentials: boolean
  include_s3_credentials: boolean
}
export type S3Profile = {
  id: string
  name: string
  endpoint: string
  region: string
  bucket: string
  access_key: string
  secret_key: string
  path_style: boolean
}
export type SystemConfig = {
  version: number
  single_user_mode: boolean
  console_colors: boolean
  listen: string
  lan_ip: string|null
  admin_user_id: number
  database: {
    driver: 'sqlite' | 'postgres'
    sqlite_path: string
    postgres: {
      host: string
      port: number
      database: string
      user: string
      password: string
      ssl_mode: string
    }
  }
  images: StorageLocation
  backup: StorageLocation & BackupOptions
  s3: S3Profile[]
}
export type SettingsResponse = {
  config: SystemConfig
  restart_required: boolean
  active_driver: string
  active_single_user_mode: boolean
  active_urls: string[]
  network_addresses: string[]
}
export type BackupReceipt = {type:'local'|'s3';size:number;path?:string;profile?:string;profile_name?:string;bucket?:string;endpoint?:string;key?:string;recovery?:string}
export type BackupJob = {
  id: string
  status: 'queued' | 'running' | 'cancelling' | 'cancelled' | 'completed' | 'failed' | 'interrupted'
  created_at: string
  updated_at: string
  stage: string | null
  progress: Record<string, { done: number; total: number }>
  name: string | null
  error: string | null
  can_cancel: boolean
  retry_of: string | null
  options?: BackupOptions
  update?: {version:string;location:StorageLocation}|null
  source_version?: string|null
  receipt?: BackupReceipt|null
}
export type BackupEntry = { name: string; size: number; modified: string }
export async function systemRequest(path: string, init: RequestInit = {}): Promise<Response> {
  const headers = new Headers(init.headers)
  const token = localStorage.getItem('home-store-token')
  if (token) headers.set('Authorization', 'Bearer ' + token)
  const response = await fetch('/api/system/' + path, { ...init, headers, cache: 'no-store' })
  if (!response.ok) {
    let message = 'HTTP ' + response.status
    try {
      const result = await response.json()
      if (typeof result.message === 'string') message = result.message
    } catch {}
    throw new Error(message)
  }
  return response
}
export async function systemJSON<T>(path: string, init?: RequestInit): Promise<T> {
  return (await systemRequest(path, init)).json() as Promise<T>
}
export function jsonBody(method: string, data: unknown): RequestInit {
  return { method, headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(data) }
}
