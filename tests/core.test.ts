import {test} from 'node:test';
import assert from 'node:assert/strict';
import {addMonths,due,fuelStats,demoVault,emptyVault,vaultSchema,type Fill} from '../src/domain';
import {encryptVault,decryptVault,deriveKey,parseEnvelope} from '../src/crypto';
import {fleetQueue,fleetCsv} from '../src/report';
const p=demoVault().parts[0];
test('calendar: leap years and end-of-month clamp',()=>{assert.equal(addMonths('2024-01-31',1),'2024-02-29');assert.equal(addMonths('2024-02-29',12),'2025-02-28');assert.equal(addMonths('2025-08-31',6),'2026-02-28');});
test('reminder triggers at first date or distance reached',()=>{const part={...p,lastDate:'2025-01-01',lastKm:10000,intervalKm:15000,intervalMonths:12};assert.equal(due(part,25000,'2025-03-01').status,'overdue');assert.equal(due(part,11000,'2026-01-01').status,'overdue');assert.equal(due(part,24500,'2025-03-01').status,'soon');assert.equal(due(part,11000,'2025-03-01').status,'ok');});
test('disabled criteria are ignored; lead values are configurable',()=>{assert.equal(due({...p,intervalKm:0,lastDate:'2025-01-01',intervalMonths:12},999999,'2025-03-01').status,'ok');assert.equal(due({...p,intervalMonths:0,lastKm:0,intervalKm:5000},4000,'2030-01-01',0,500).status,'ok');});
const fill=(km:number,litres:number,full:boolean):Fill=>({id:String(km),vehicleId:'v',date:'2026-01-01',km,litres,cost:litres*1.8,full,station:''});
test('fuel: partials accumulated between full fills, first fill excluded',()=>{const stats=fuelStats([fill(1000,50,true),fill(1200,10,false),fill(1500,20,true),fill(1600,10,false)]);assert.equal(stats.average,6);assert.equal(stats.totalKm,500);assert.equal(stats.totalLitres,90);});
test('fuel: partials before baseline excluded and weighted by distance',()=>{const stats=fuelStats([fill(100,20,false),fill(1000,50,true),fill(1100,10,true),fill(2000,45,true)]);assert.equal(stats.average,5.5);assert.equal(stats.totalKm,1000);assert.equal(stats.points.length,2);assert.equal(fuelStats([fill(1000,50,true)]).average,null);});
test('vault rejects impossible dates, orphan links, duplicate IDs, km regression',()=>{const v=demoVault();assert.equal(vaultSchema.safeParse(v).success,true);v.services[0].date='2026-02-31';assert.equal(vaultSchema.safeParse(v).success,false);const orphan=demoVault();orphan.parts[0].vehicleId='missing';assert.equal(vaultSchema.safeParse(orphan).success,false);const dupe=demoVault();dupe.vehicles.push(dupe.vehicles[0]);assert.equal(vaultSchema.safeParse(dupe).success,false);const km=demoVault();km.vehicles[0].odometer=0;assert.equal(vaultSchema.safeParse(km).success,false);});
test('AES-GCM roundtrip, fresh IV, wrong-password and tamper rejection',async()=>{const salt=crypto.getRandomValues(new Uint8Array(16)),key=await deriveKey('Une-phrase-de-test-123!',salt);const v=demoVault();v.vehicles[0].owner='Titulaire secret';const text=await encryptVault(v,key,salt);assert.equal(text.includes('Titulaire secret'),false);assert.deepEqual((await decryptVault(text,'Une-phrase-de-test-123!')).vault,v);const again=await encryptVault(v,key,salt);assert.notEqual(parseEnvelope(text).iv,parseEnvelope(again).iv);await assert.rejects(decryptVault(text,'Mauvais-mot-de-passe'));const e=parseEnvelope(text);e.data=(e.data[0]==='A'?'B':'A')+e.data.slice(1);await assert.rejects(decryptVault(JSON.stringify(e),'Une-phrase-de-test-123!'));assert.throws(()=>parseEnvelope(text.replace('600000','1')));});
test('password change produces new key and rejects old password',async()=>{const salt=crypto.getRandomValues(new Uint8Array(16));const key=await deriveKey('Nouveau-mot-de-passe-123',salt);const text=await encryptVault(emptyVault(),key,salt);await assert.rejects(decryptVault(text,'Ancien-mot-de-passe-123'));assert.deepEqual((await decryptVault(text,'Nouveau-mot-de-passe-123')).vault,emptyVault());});

test('GLB: bundled models self-contained, imported external URLs and corrupt lengths rejected',async()=>{const {validateGLB}=await import('../src/glb');const {readFile}=await import('node:fs/promises');for(const name of ['sedan','hatchback-sports','suv','suv-luxury','truck','van','sedan-sports','race','taxi']){validateGLB(new Uint8Array(await readFile(new URL('../public/models/'+name+'.glb',import.meta.url))));}assert.throws(()=>validateGLB(new Uint8Array([1,2,3])));const j=JSON.stringify({asset:{version:'2.0'},images:[{uri:'https://tracker.example/private'}]});const padded=j.padEnd(Math.ceil(j.length/4)*4,' ');const bytes=new Uint8Array(20+padded.length);const d=new DataView(bytes.buffer);d.setUint32(0,0x46546c67,true);d.setUint32(4,2,true);d.setUint32(8,bytes.length,true);d.setUint32(12,padded.length,true);d.setUint32(16,0x4e4f534a,true);bytes.set(new TextEncoder().encode(padded),20);assert.throws(()=>validateGLB(bytes),/sans ressource externe/);});

test('GLB: tiny file cannot declare unbounded decoded geometry',async()=>{
 const {validateGLB}=await import('../src/glb');
 const make=(count:number)=>{const json=JSON.stringify({asset:{version:'2.0'},accessors:[{componentType:5126,type:'VEC3',count}],meshes:[{primitives:[{attributes:{POSITION:0}}]}],nodes:[{mesh:0}],scenes:[{nodes:[0]}],scene:0});const padded=json.padEnd(Math.ceil(json.length/4)*4,' ');const bytes=new Uint8Array(20+padded.length);const view=new DataView(bytes.buffer);view.setUint32(0,0x46546c67,true);view.setUint32(4,2,true);view.setUint32(8,bytes.length,true);view.setUint32(12,padded.length,true);view.setUint32(16,0x4e4f534a,true);bytes.set(new TextEncoder().encode(padded),20);return bytes;};
 assert.throws(()=>validateGLB(make(10_000_000)),/Géométrie GLB/);
 assert.doesNotThrow(()=>validateGLB(make(100)));
});

test('older vaults without folders migrate; unknown folders and duplicate folders rejected',()=>{const old:any=demoVault();delete old.folders;delete old.vehicles[0].folderId;const parsed=vaultSchema.parse(old);assert.deepEqual(parsed.folders,[]);assert.equal(parsed.vehicles[0].folderId,'');const missing=demoVault();missing.vehicles[0].folderId='other';assert.equal(vaultSchema.safeParse(missing).success,false);const duplicate=demoVault();duplicate.folders.push({...duplicate.folders[0]});assert.equal(vaultSchema.safeParse(duplicate).success,false);});

test('historic catalogue spans 1980–2026 and Audi 8P body and engine families',async()=>{
 const {readFile}=await import('node:fs/promises');const data=JSON.parse(await readFile(new URL('../public/catalogue-history.json',import.meta.url),'utf8'));
 assert.equal(data.count,data.vehicles.length);assert.ok(data.count>49000);
 assert.equal(Math.min(...data.vehicles.map((v:{year:number})=>v.year)),1980);
 assert.equal(Math.max(...data.vehicles.map((v:{year:number})=>v.year)),2026);
 assert.equal(new Set(data.vehicles.map((v:{id:string})=>v.id)).size,data.count);
 const a3=data.vehicles.filter((v:{id:string})=>v.id.startsWith('audi-8p:'));
 for(const body of ['A3 3 portes','A3 Sportback','A3 Cabriolet','S3 3 portes','S3 Sportback','RS3 Sportback'])assert.ok(a3.some((v:{model:string})=>v.model.startsWith(body)));
 for(const engine of ['1.2 TFSI','1.4 TFSI','1.6 TDI','1.8 TFSI','2.0 TFSI','2.0 TDI','3.2 quattro','2.5 TFSI'])assert.ok(a3.some((v:{version:string})=>v.version.includes(engine)));
});

test('fleet report sorts urgent work and prevents CSV formula execution',()=>{
 const v=demoVault('2026-11-09');v.vehicles[0].registration='=HYPERLINK("https://bad.example")';
 const queue=fleetQueue(v,v.vehicles,'2026-11-09');assert.ok(queue.length>0);assert.equal(queue[0].due.status,'overdue');
 const csv=fleetCsv(v,v.vehicles,'2026-11-09');assert.ok(csv.includes("'=HYPERLINK"));assert.ok(csv.includes('Vidange & filtre à huile'));
});
import {maintenanceBookHtml} from '../src/report';
test('maintenance book: vehicle sheet, dated history, no sensitive data by default',()=>{const v=demoVault(),car=v.vehicles[0];car.owner='Jeanne Secrète';car.notes='NOTE-PRIVÉE';car.registration='AB-123-CD';car.vin='VF1SECRETVIN000001';const html=maintenanceBookHtml(v,car,{includeIdentifiers:false,now:'2026-12-03'});assert.match(html,/Carnet d’entretien/);assert.match(html,new RegExp(car.make));for(const secret of ['Jeanne Secrète','NOTE-PRIVÉE','AB-123-CD','VF1SECRETVIN000001'])assert.equal(html.includes(secret),false,secret);const withIds=maintenanceBookHtml(v,car,{includeIdentifiers:true});assert.match(withIds,/AB-123-CD/);assert.match(withIds,/VF1SECRETVIN000001/);assert.equal(withIds.includes('Jeanne Secrète'),false);const dates=[...html.matchAll(/<td>(\d{4}-\d{2}-\d{2})<\/td>/g)].map(m=>m[1]);assert.deepEqual(dates,[...dates].sort());});
test('maintenance book: empty history, escaping, accents, CJK, very long lists',()=>{const v=emptyVault();const car={...demoVault().vehicles[0],id:'c1',make:'Citroën',model:'<b>é</b>',version:'日本語の車'};v.vehicles.push(car);assert.match(maintenanceBookHtml(v,car,{includeIdentifiers:false}),/Aucune intervention enregistrée/);const base=demoVault().services[0];for(let i=0;i<1500;i++)v.services.push({...base,id:'s'+i,vehicleId:'c1',partId:'',title:i===0?'<script>alert(1)</script> 換油 Vidange é':'Révision '+i,garage:'ガレージ & Cie',notes:'x'.repeat(2000),attachments:[]});const html=maintenanceBookHtml(v,car,{includeIdentifiers:false});assert.equal(html.includes('<script>'),false);assert.equal(html.includes('<b>é</b>'),false);assert.match(html,/&lt;script&gt;alert\(1\)&lt;\/script&gt; 換油 Vidange é/);assert.match(html,/日本語の車/);assert.match(html,/ガレージ &amp; Cie/);assert.equal(html.match(/<tbody><tr>|<\/tr><tr>/g)!.length>=1500,true);});
test('maintenance book: second vehicle absent, labels translated but never user text, notes optional',()=>{
 const v=demoVault(),car=v.vehicles[0],other={...car,id:'autre',make:'AUTREMARQUE',model:'AUTREMODELE',vin:'VINAUTRE000000001'};v.vehicles.push(other);
 v.services.push({...v.services[0],id:'s-autre',vehicleId:'autre',title:'INTERVENTION-AUTRE-VEHICULE',garage:'x'});
 const mine=v.services.filter(s=>s.vehicleId===car.id);mine[0].garage='Garage';mine[0].notes='Version note';mine[0].title='Version';
 const html=maintenanceBookHtml(v,car,{includeIdentifiers:true});
 for(const x of ['AUTREMARQUE','AUTREMODELE','INTERVENTION-AUTRE-VEHICULE','VINAUTRE000000001'])assert.equal(html.includes(x),false,x);
 const tr=maintenanceBookHtml(v,car,{includeIdentifiers:false,label:s=>'«'+s+'»'});
 assert.match(tr,/«Carnet d’entretien»/);assert.match(tr,/«Version»<\/th>/);assert.match(tr,/<td>Garage<\/td>/);assert.match(tr,/<strong>Version<\/strong>/);assert.equal(tr.includes('<td>«Garage»'),false);assert.equal(tr.includes('«Version note»'),false);
 assert.match(html,/Version note/);const noNotes=maintenanceBookHtml(v,car,{includeIdentifiers:false,includeNotes:false});assert.equal(noNotes.includes('Version note'),false);assert.match(noNotes,/<strong>Version<\/strong>/);
});
import {migrateVault,vehicleSchema,type Diagnostic} from '../src/domain';
import {codeTimeline,parseDiagnosticCsv,vinStatus,extractCodes} from '../src/obd';
test('vault migration v1 -> v2 keeps data and adds diagnostics',()=>{
 const old:any={...demoVault('2026-11-09'),schema:1};delete old.diagnostics;delete old.clears;
 assert.throws(()=>vaultSchema.parse(old));
 const m=vaultSchema.parse(migrateVault(old));assert.equal(m.schema,2);assert.deepEqual(m.diagnostics,[]);assert.equal(m.vehicles.length,1);
 assert.equal(vaultSchema.parse(migrateVault(m)).schema,2);
});
test('vault v2 rejects diagnostics of unknown vehicles and bad codes',()=>{
 const v=demoVault('2026-11-09');const d:Diagnostic={id:'d1',vehicleId:'demo-car',at:'2026-11-01T10:00',km:1,adapter:'x',source:'manual',codes:[{code:'P0301',kind:'stored'}],mil:'on',freeze:[],vin:'',notes:''};
 v.diagnostics=[d];assert.ok(vaultSchema.parse(v));
 v.diagnostics=[{...d,vehicleId:'zz'}];assert.throws(()=>vaultSchema.parse(v));
 v.diagnostics=[{...d,codes:[{code:'X0301',kind:'stored'}]}];assert.throws(()=>vaultSchema.parse(v));
});
const rd=(id:string,at:string,codes:string[]):Diagnostic=>({id,vehicleId:'c',at,km:1,adapter:'',source:'obd',codes:codes.map(code=>({code,kind:'stored' as const})),mil:'off',freeze:[],vin:'',notes:''});
test('timeline: appearance, disappearance, recurrence',()=>{
 const t=codeTimeline([rd('3','2026-03-01T10:00',['P0301']),rd('1','2026-01-01T10:00',['P0301','P0420']),rd('2','2026-02-01T10:00',['P0420'])],[{id:'x',vehicleId:'c',at:'2026-02-15T10:00',km:1,adapter:'',codes:['P0420']}]);
 const a=t.find(x=>x.code==='P0301')!,b=t.find(x=>x.code==='P0420')!;
 assert.equal(a.episodes,2);assert.equal(a.recurrences,1);assert.ok(a.present);assert.equal(a.firstSeen,'2026-01-01T10:00');
 assert.ok(!b.present);assert.equal(b.clearedAt,'2026-02-15T10:00');
 assert.equal(codeTimeline([rd('1','2026-01-01T10:00',['P0420'])],[{id:'x',vehicleId:'c',at:'2026-02-15T10:00',km:1,adapter:'',codes:['P0420'],confirmed:false}])[0].clearedAt,null);
 const r=codeTimeline([rd('1','2026-01-01T10:00',['P0171']),rd('2','2026-02-01T10:00',[]),rd('3','2026-03-01T10:00',['P0171'])])[0];
 assert.equal(r.recurrences,1);assert.equal(r.episodes,2);
});
test('csv import: separators, dates, grouping, bad rows',()=>{
 let n=0;const out=parseDiagnosticCsv('﻿Date;Km;Code;Type\n15/03/2026 08:30;120 000;P0301;pending\n15/03/2026 08:30;120 000;"P0420, c0035";stored\nfoo;1;P0100;stored\n2026-03-20;120500;zzz;stored\n','v',()=>'id'+n++,0);
 assert.equal(out.readings.length,1);assert.equal(out.readings[0].at,'2026-03-15T08:30');assert.equal(out.readings[0].km,120000);
 assert.deepEqual(out.readings[0].codes.map(c=>c.code+c.kind),['P0301pending','P0420stored','C0035stored']);assert.equal(out.errors.length,2);
 assert.equal(parseDiagnosticCsv('a,b\n1,2','v',()=>'x',0).readings.length,0);
});
test('vin comparison and code extraction',()=>{
 assert.equal(vinStatus('vf3 abc','VF3ABC'),'match');assert.equal(vinStatus('VF3ABD','VF3ABC'),'mismatch');assert.equal(vinStatus('','x'),'none');assert.equal(vinStatus('VF3','' ),'unknown');
 assert.deepEqual(extractCodes('p0301, P0301 et u0100 B1234 X1234'),['P0301','U0100','B1234']);
});
import {buildMessages} from '../src/ai';
import {infoFromRow,type ObdexRow} from '../src/obdex';
const row:ObdexRow=['P0420',['Catalyst efficiency low','Katalysator Wirkungsgrad'],['Checks the catalyst.','Prüft den Kat.'],['Aged · Leak','Alt · Leck'],['MIL on · Test failed','MKL an · AU nicht bestanden'],[80,1800],3];
test('obdex rows: en/de native, other languages fall back to English',()=>{
 assert.equal(infoFromRow(row,'de').title,'Katalysator Wirkungsgrad');assert.equal(infoFromRow(row,'fr').title,'Catalyst efficiency low');
 assert.equal(infoFromRow(row,'fr').localized,false);assert.deepEqual(infoFromRow(row,'en').causes,['Aged','Leak']);assert.ok(infoFromRow(row,'en').mil&&infoFromRow(row,'en').emissions&&!infoFromRow(row,'en').limp);
});
test('AI context: vehicle, codes, history, language, truncation, no owner data',()=>{
 const v=demoVault('2026-11-09');v.vehicles[0].owner='Jeanne Secrète';v.vehicles[0].vin='VF3ABC';
 v.diagnostics=[{...rd('1','2026-10-01T10:00',['P0420']),vehicleId:'demo-car',vin:'VF3XYZ',freeze:[{name:'Régime',value:'800'}]}];
 const m=buildMessages({vault:v,vehicle:v.vehicles[0],codes:['P0420','P9999'],obdex:new Map([['P0420',row]]),language:'ja',question:'Pourquoi ?'});
 assert.equal(m.length,2);assert.match(m[0].content,/Answer in Japanese/);
 const u=m[1].content;assert.match(u,/Peugeot 308/);assert.match(u,/P0420: Catalyst efficiency low/);assert.match(u,/P9999: no reference data/);assert.match(u,/Remplacement du filtre habitacle/);assert.match(u,/P0420: 2026-10-01/);assert.match(u,/Régime=800/);assert.match(u,/VIN read from the car differs/);assert.match(u,/Question: Pourquoi \?/);
 assert.ok(!u.includes('Jeanne'));assert.ok(!u.includes('VF3ABC'));
 const big=demoVault('2026-11-09');for(let i=0;i<30;i++)big.diagnostics.push({...rd('d'+i,'2026-10-01T10:'+String(i).padStart(2,'0'),Array.from({length:20},(_,k)=>'P'+String(1000+i*20+k))),vehicleId:'demo-car'});
 assert.ok(buildMessages({vault:big,vehicle:big.vehicles[0],codes:[],obdex:new Map(),language:'xx'})[1].content.length<26000);
});
import {readFileSync} from 'node:fs';
import {gunzipSync} from 'node:zlib';
import {toTable} from '../src/obdex';
test('embedded OBDex is compact (<= 3 MiB) and P0420 reads correctly',()=>{
 const raw=readFileSync(new URL('../public/obdex.json.gz',import.meta.url));
 assert.ok(raw.length<=3*1024*1024,`size ${raw.length}`);
 const t=toTable(JSON.parse(gunzipSync(raw).toString('utf8')));
 assert.ok(t.size>9000);
 const en=infoFromRow(t.get('P0420')!,'en'),de=infoFromRow(t.get('P0420')!,'de');
 assert.equal(en.title,'Catalyst System Efficiency Below Threshold Bank 1');assert.match(de.title,/Katalysator/);
 assert.ok(en.description.length>20&&en.causes.length>0&&en.mil);
});
import {setLanguage,t} from '../src/i18n';
test('templated Rust error messages are translated, nested parts included',()=>{
 (globalThis as any).document={documentElement:{}};(globalThis as any).localStorage={setItem(){},getItem(){return null;}};
 setLanguage('en');
 assert.equal(t('Le serveur a refusé le téléchargement (404 Not Found).'),'The server refused the download (404 Not Found).');
 assert.equal(t("mode 0A : Erreur de l'adaptateur : commande 0A non comprise."),'mode 0A: Adapter error: command 0A not understood.');
 assert.equal(t('Espace disque insuffisant : 3000 Mo nécessaires, 100 Mo libres.'),'Not enough disk space: 3000 MB needed, 100 MB free.');
 setLanguage('ja');assert.match(t('Réseau indisponible.'),/ネットワーク/);
 setLanguage('fr');
});
