// Offline OBD-II code details from OBDex (CC0-1.0), see THIRD_PARTY.md.
export type ObdexRow=[string,[string,string],[string,string],[string,string],[string,string],[number,number]|null,number];
export interface DtcInfo{code:string;title:string;description:string;causes:string[];symptoms:string[];cost:[number,number]|null;mil:boolean;emissions:boolean;limp:boolean;localized:boolean}
let table:Map<string,ObdexRow>|null=null;
export const toTable=(j:{codes:ObdexRow[]})=>new Map(j.codes.map(x=>[x[0],x] as [string,ObdexRow]));
/** Loaded lazily (first code detail or assistant question), gzip decompressed on the fly. */
export async function loadObdex():Promise<Map<string,ObdexRow>>{
 if(table)return table;
 const r=await fetch('/obdex.json.gz');if(!r.ok||!r.body)throw Error('Base des codes indisponible.');
 // Some servers (e.g. the dev server) already send Content-Encoding: gzip and the browser decodes it: detect the gzip magic.
 const bytes=new Uint8Array(await r.arrayBuffer());
 const gz=bytes[0]===0x1f&&bytes[1]===0x8b;
 const text=gz?await new Response(new Blob([bytes]).stream().pipeThrough(new DecompressionStream('gzip'))).text():new TextDecoder().decode(bytes);
 table=toTable(JSON.parse(text));return table;
}
/** English and German are native; other languages show the English text (the assistant can explain in the UI language). */
export function infoFromRow(row:ObdexRow,lang:string):DtcInfo{
 const i=lang==='de'?1:0,split=(s:string)=>s?s.split(' · '):[];
 return {code:row[0],title:row[1][i],description:row[2][i],causes:split(row[3][i]),symptoms:split(row[4][i]),cost:row[5],mil:!!(row[6]&1),emissions:!!(row[6]&2),limp:!!(row[6]&4),localized:lang==='en'||lang==='de'};
}
