import {useEffect,useState} from "react"
import {useQuery,useQueryClient} from "@tanstack/react-query"
import {api,type Stream,type Video} from "./api"

export const active=(s:Stream)=>s.state==="streaming"||s.state==="waiting_for_clients"
export function useDashboard(){
 const client=useQueryClient()
 const [live,setLive]=useState(false)
 const health=useQuery({queryKey:["health"],queryFn:api.health,refetchInterval:10000})
 const videos=useQuery({queryKey:["videos"],queryFn:api.videos})
 const streams=useQuery({queryKey:["streams"],queryFn:({signal})=>api.streams(signal),enabled:!live,refetchInterval:live?false:3000})
 useEffect(()=>{
 if(typeof EventSource==="undefined")return
 const events=new EventSource("/api/events")
 events.onerror=()=>setLive(false)
 events.addEventListener("status",event=>{
 try{
 const snapshot:Stream[]=JSON.parse(event.data)
 if(!Array.isArray(snapshot)){setLive(false);return}
 void client.cancelQueries({queryKey:["streams"]})
 client.setQueryData(["streams"],snapshot)
 setLive(true)
 }catch{setLive(false)}
 })
 return ()=>events.close()
 },[client])
 const byId=new Map(streams.data?.map(s=>[s.id,s]))
 const rows=(videos.data??[]).map(v=>({...v,stream:byId.get(v.id)??v.stream}))
 async function refresh(){
 await Promise.all([videos.refetch(),streams.refetch()])
 }
 return {health,videos,streams,rows,refresh}
}

export function download(rows:Video[],format:"csv"|"json"){
 const entries=rows.map(({camera_name,stream})=>({camera_name,rtsp_url:stream.rtsp_url}))
 const quote=(s:string)=>'"'+(/^[\s]*[=+@-]/.test(s)?"'":"")+s.replaceAll('"','""')+'"'
 const content=format==="json"?JSON.stringify(entries,null,2):
 ["camera_name,rtsp_url",...entries.map(row=>[row.camera_name,row.rtsp_url].map(quote).join(","))].join("\r\n")
 const link=document.createElement("a")
 link.href=URL.createObjectURL(new Blob([content],{type:format==="json"?"application/json":"text/csv;charset=utf-8"}))
 link.download="streamlab."+format
 link.click()
 setTimeout(()=>URL.revokeObjectURL(link.href),1000)
}
