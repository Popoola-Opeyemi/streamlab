export interface Health {status:"ok"|"degraded"; rtsp_healthy:boolean}
export interface VideoMetadata {
 duration_seconds:number; width:number; height:number; fps:number
 video_codec:string; audio_codec:string|null; size_bytes:number
}
export interface Stream {
 id:number; path:string; rtsp_url:string; local_rtsp_url:string; preview_url:string|null
 state:"stopped"|"starting"|"waiting_for_clients"|"streaming"|"stopping"|"error"
 readers:number; error:string|null; restarts:number; video_copy:boolean|null
 mode:"continuous"|"on_demand"; compatibility_conversion:boolean; convert_audio:boolean
}
export interface Video {
 id:number; filename:string; camera_name:string; metadata:VideoMetadata
 thumbnail_url:string|null; stream:Stream
}
export type VideoPatch=Partial<Pick<Video,"filename"|"camera_name">&Pick<Stream,"mode"|"compatibility_conversion"|"convert_audio">>
export interface Settings {
 advertised_host:string; rtsp_host:string; rtsp_port:number
 interfaces:{name:string;address:string}[]
}
interface Failure {code:string;message:string}
export interface UploadResult {videos:Video[]; errors:(Failure & {filename:string})[]}
export interface BulkResult {streams:Stream[]; errors:(Failure & {id:number})[]}
export type Action="start"|"stop"|"restart"

function failure(status:number,body?:{error:Failure}|null){
 return new Error(body?.error?.message || `Request failed (HTTP ${status})`)
}
async function request<T>(path:string,method="GET",body?:object,signal?:AbortSignal):Promise<T>{
 const response=await fetch("/api/"+path,{method,signal,...(body && {headers:{"Content-Type":"application/json"},body:JSON.stringify(body)})})
 if(!response.ok) throw failure(response.status,await response.json().catch(()=>null))
 return response.status===204?undefined as T:response.json()
}
export const api={
 health:()=>request<Health>("health"),
 videos:()=>request<Video[]>("videos"),
 video:(id:number)=>request<Video>(`videos/${id}`),
 update:(id:number,patch:VideoPatch)=>request<Video>(`videos/${id}`,"PATCH",patch),
 remove:(id:number)=>request<void>(`videos/${id}`,"DELETE"),
 importVideos:(filenames?:string[])=>request<UploadResult>("videos/import","POST",{filenames}),
 streams:(signal?:AbortSignal)=>request<Stream[]>("streams","GET",undefined,signal),
 stream:(id:number)=>request<Stream>(`streams/${id}`),
 control:(id:number,action:Action)=>request<Stream>(`streams/${id}/${action}`,"POST"),
 bulk:(action:Exclude<Action,"restart">)=>request<BulkResult>(`streams/${action}-all`,"POST"),
 settings:()=>request<Settings>("settings"),
 configure:(advertised_host:string)=>request<Settings>("settings","PATCH",{advertised_host}),
 upload(files:File[],progress:(percent:number)=>void){
 return new Promise<UploadResult>((resolve,reject)=>{
 const data=new FormData()
 files.forEach(file=>data.append("files",file))
 const xhr=new XMLHttpRequest()
 xhr.open("POST","/api/videos")
 xhr.responseType="json"
 xhr.upload.onprogress=e=>{if(e.lengthComputable) progress(Math.round(100*e.loaded/e.total))}
 xhr.onload=()=>xhr.status===201 && xhr.response ?resolve(xhr.response):reject(failure(xhr.status,xhr.response))
 xhr.onerror=xhr.onabort=()=>reject(new Error("Upload interrupted. Check your connection."))
 xhr.send(data)
 })
 }
}
