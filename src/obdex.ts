// Offline OBD-II code details from OBDex (CC0-1.0), see THIRD_PARTY.md.
export type ObdexRow=[string,[string,string],[string,string],[string,string],[string,string],[number,number]|null,number];
export interface DtcInfo{code:string;title:string;description:string;causes:string[];symptoms:string[];cost:[number,number]|null;mil:boolean;emissions:boolean;limp:boolean;localized:boolean}
let table:Map<string,ObdexRow>|null=null;
export async function loadObdex():Promise<Map<string,ObdexRow>>{
 if(table)return table;
 const r=await fetch('/obdex.json');if(!r.ok)throw Error('Base des codes indisponible.');
 const j=await r.json() as {codes:ObdexRow[]};table=new Map(j.codes.map(x=>[x[0],x]));return table;
}
/** English and German are native; other languages show the English text (the assistant can explain in the UI language). */
export function infoFromRow(row:ObdexRow,lang:string):DtcInfo{
 const i=lang==='de'?1:0,split=(s:string)=>s?s.split(' · '):[];
 return {code:row[0],title:row[1][i],description:row[2][i],causes:split(row[3][i]),symptoms:split(row[4][i]),cost:row[5],mil:!!(row[6]&1),emissions:!!(row[6]&2),limp:!!(row[6]&4),localized:lang==='en'||lang==='de'};
}
