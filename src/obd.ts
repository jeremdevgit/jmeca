import {dtcCode,type Diagnostic,type ClearEvent} from './domain';
export type DtcKind='stored'|'pending'|'permanent';
export const kindLabels:Record<DtcKind,string>={stored:'Mémorisé (mode 03)',pending:'En attente (mode 07)',permanent:'Permanent (mode 0A)'};
export const systemOf=(code:string)=>({P:'Groupe motopropulseur',C:'Châssis',B:'Carrosserie',U:'Réseau de communication'}[code[0]]??'');
export const isGeneric=(code:string)=>code[1]==='0'||code[1]==='2';
const CODE=/\b([PCBU][0-3][0-9A-F]{3})\b/gi;
export function extractCodes(text:string):string[]{
 return [...new Set([...text.toUpperCase().matchAll(CODE)].map(m=>m[1]))];
}
export const validCode=(c:string)=>dtcCode.safeParse(c).success;
export function normalizeVin(v:string){return v.toUpperCase().replace(/[^A-HJ-NPR-Z0-9]/g,'');}
export function vinStatus(read:string,vehicleVin:string):'none'|'unknown'|'match'|'mismatch'{
 const a=normalizeVin(read),b=normalizeVin(vehicleVin);
 if(!a)return 'none'; if(!b)return 'unknown'; return a===b?'match':'mismatch';
}
export interface CodeHistory{code:string;firstSeen:string;lastSeen:string;present:boolean;episodes:number;recurrences:number;kinds:DtcKind[];clearedAt:string|null}
/**
 * Timeline of each code: appears (first reading containing it), disappears (a later reading
 * without it) and recurs (reappears after having been absent). Manual/CSV readings count like any other.
 */
export function codeTimeline(readings:Diagnostic[],clears:ClearEvent[]=[]):CodeHistory[]{
 const sorted=[...readings].sort((a,b)=>a.at.localeCompare(b.at));
 const map=new Map<string,CodeHistory&{_in:boolean}>();
 for(const r of sorted){
  const here=new Set(r.codes.map(c=>c.code));
  for(const c of r.codes){
   let h=map.get(c.code);
   if(!h){h={code:c.code,firstSeen:r.at,lastSeen:r.at,present:true,episodes:0,recurrences:0,kinds:[],clearedAt:null,_in:false};map.set(c.code,h);}
   if(!h._in){h.episodes++;if(h.episodes>1)h.recurrences++;h._in=true;}
   h.lastSeen=r.at;h.present=true;if(!h.kinds.includes(c.kind))h.kinds.push(c.kind);
  }
  for(const h of map.values())if(!here.has(h.code)){h._in=false;h.present=false;}
 }
 for(const h of map.values())h.clearedAt=clears.filter(c=>c.confirmed!==false&&c.codes.includes(h.code)&&c.at>=h.firstSeen).map(c=>c.at).sort().at(-1)??null;
 return [...map.values()].map(({_in,...h})=>h).sort((a,b)=>Number(b.present)-Number(a.present)||b.lastSeen.localeCompare(a.lastSeen)||a.code.localeCompare(b.code));
}
// ---- CSV import (exports of other tools or hand-made sheets) ----
function splitCsv(text:string):string[][]{
 const first=text.split(/\r?\n/,1)[0]??'';const delim=(first.match(/;/g)?.length??0)>(first.match(/,/g)?.length??0)?';':first.includes('\t')?'\t':',';
 const rows:string[][]=[];let row:string[]=[],cur='',q=false;
 for(let i=0;i<text.length;i++){const c=text[i];
  if(q){if(c==='"'){if(text[i+1]==='"'){cur+='"';i++;}else q=false;}else cur+=c;}
  else if(c==='"')q=true;else if(c===delim){row.push(cur);cur='';}
  else if(c==='\n'||c==='\r'){if(c==='\r'&&text[i+1]==='\n')i++;row.push(cur);cur='';if(row.some(x=>x.trim()))rows.push(row);row=[];}
  else cur+=c;}
 row.push(cur);if(row.some(x=>x.trim()))rows.push(row);return rows;
}
const HEAD:Record<string,string[]>={date:['date','datetime','date/heure','horodatage','time','timestamp','fecha','datum'],km:['km','kilométrage','kilometrage','odometer','mileage','distance'],code:['code','codes','dtc','défaut','defaut','fault','error'],kind:['type','kind','status','statut','état'],mil:['mil','voyant'],adapter:['adapter','adaptateur','tool','outil','device'],vin:['vin'],notes:['notes','description','commentaire','comment']};
export function parseTimestamp(s:string):string|null{
 s=s.trim();let m=s.match(/^(\d{4})-(\d{2})-(\d{2})(?:[T ](\d{2}):(\d{2}))?/);
 if(!m){const f=s.match(/^(\d{1,2})[/.](\d{1,2})[/.](\d{4})(?:[ T](\d{1,2}):(\d{2}))?/);if(f)m=[f[0],f[3],f[2].padStart(2,'0'),f[1].padStart(2,'0'),f[4]?.padStart(2,'0')??'',f[5]??''] as unknown as RegExpMatchArray;}
 if(!m)return null;
 const [y,mo,d]=[m[1],m[2],m[3]];const out=`${y}-${mo}-${d}T${m[4]??'00'}:${m[5]??'00'}`;
 if(Number.isNaN(Date.parse(out+':00Z'))||new Date(out+':00Z').toISOString().slice(0,16)!==out)return null;return out;
}
const kindOf=(s:string):DtcKind=>{s=s.toLowerCase();return /pend|attente|07|anstehend|pendiente/.test(s)?'pending':/perm|0a/.test(s)?'permanent':'stored';};
/** Parses a CSV into readings (one per distinct date+km, codes grouped). Never throws on bad rows: they are reported. */
export function parseDiagnosticCsv(text:string,vehicleId:string,newId:()=>string,defaultKm:number):{readings:Diagnostic[];errors:string[]}{
 const rows=splitCsv(text.replace(/^﻿/,''));const errors:string[]=[];
 if(rows.length<2)return {readings:[],errors:['Fichier vide ou sans ligne de données.']};
 const head=rows[0].map(h=>h.trim().toLowerCase());const col=(k:string)=>head.findIndex(h=>HEAD[k].includes(h));
 const ci={date:col('date'),km:col('km'),code:col('code'),kind:col('kind'),mil:col('mil'),adapter:col('adapter'),vin:col('vin'),notes:col('notes')};
 if(ci.code<0||ci.date<0)return {readings:[],errors:['Colonnes « date » et « code » requises.']};
 const groups=new Map<string,Diagnostic>();
 rows.slice(1,20001).forEach((r,i)=>{
  const line=i+2,at=parseTimestamp(r[ci.date]??'');
  if(!at){errors.push(`Ligne ${line} : date invalide.`);return;}
  const kmRaw=ci.km>=0?Number((r[ci.km]??'').replace(/[\s ]/g,'')):defaultKm;const km=Number.isInteger(kmRaw)&&kmRaw>=0&&kmRaw<=9999999?kmRaw:defaultKm;
  const codes=extractCodes(r[ci.code]??'');const raw=(r[ci.code]??'').trim();
  if(raw&&!codes.length&&!/^(aucun|none|ok|-)$/i.test(raw)){errors.push(`Ligne ${line} : code illisible.`);return;}
  const key=at+'|'+km;let g=groups.get(key);
  if(!g){g={id:newId(),vehicleId,at,km,adapter:(r[ci.adapter]??'Import CSV').trim().slice(0,200)||'Import CSV',source:'csv',codes:[],mil:'unknown',freeze:[],vin:ci.vin>=0?normalizeVin(r[ci.vin]??'').slice(0,40):'',notes:ci.notes>=0?(r[ci.notes]??'').trim().slice(0,2000):''};groups.set(key,g);}
  const kind=ci.kind>=0?kindOf(r[ci.kind]??''):'stored';
  for(const c of codes)if(!g.codes.some(x=>x.code===c))g.codes.push({code:c,kind});
  if(ci.mil>=0){const m=(r[ci.mil]??'').toLowerCase();if(/^(1|on|oui|yes|true|allumé)$/.test(m))g.mil='on';else if(/^(0|off|non|no|false|éteint)$/.test(m)&&g.mil!=='on')g.mil='off';}
 });
 return {readings:[...groups.values()].filter(g=>g.codes.length<=300),errors:errors.slice(0,50)};
}
export function nowStamp(d=new Date()){const p=(n:number)=>String(n).padStart(2,'0');return `${d.getFullYear()}-${p(d.getMonth()+1)}-${p(d.getDate())}T${p(d.getHours())}:${p(d.getMinutes())}`;}
