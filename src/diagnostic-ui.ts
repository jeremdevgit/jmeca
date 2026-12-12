import {Channel} from '@tauri-apps/api/core';
import {t,language} from './i18n';
import {uid,type Vault,type Vehicle,type Diagnostic} from './domain';
import {codeTimeline,extractCodes,kindLabels,nowStamp,parseDiagnosticCsv,systemOf,vinStatus,type DtcKind} from './obd';
import {infoFromRow,loadObdex} from './obdex';
import {buildMessages} from './ai';

export interface Ctx{
 vault():Vault;vehicle():Vehicle|undefined;native:boolean;demo():boolean;
 invoke<T>(cmd:string,args?:Record<string,unknown>):Promise<T>;
 mutate(fn:(v:Vault)=>void):Promise<void>;
 dialog(title:string,content:string,onSubmit:(d:FormData,form:HTMLFormElement)=>Promise<void>,submit?:string):HTMLDialogElement;
 confirm(title:string,detail:string,action:()=>Promise<void>):void;
 toast(message:string,error?:boolean):void;
 esc(x:unknown):string;n(x:number):string;date(x:string):string;
 field(label:string,name:string,value?:unknown,type?:string,attrs?:string):string;
 select(label:string,name:string,options:{value:string;label:string}[],value?:string):string;
 button(action:string,label:string,ic?:string,cls?:string,extra?:string):string;
 title(eyebrow:string,name:string,description:string,actions?:string):string;
 icon(name:string):string;rerender():void;translate(el:ParentNode):void;
}
interface Reading{adapter:string;protocol:string;mil:boolean|null;dtcs:{code:string;kind:DtcKind}[];vin:string;freeze:{name:string;value:string}[];notes:string[]}
interface AiStatus{installed:boolean;running:boolean;supported:boolean;model_size:number;engine_size:number;installing:boolean}
const gb=(b:number)=>(b/1e9).toFixed(2).replace('.',language()==='fr'||language()==='de'||language()==='es'||language()==='it'||language()==='pt'?',':'.');

export function createDiagnostic(c:Ctx){
 const {esc}=c;
 const stamp=(s:string)=>`${c.date(s.slice(0,10))} ${s.slice(11,16)}`;
 const desktopOnly=()=>`<p class="hint">${esc('Disponible dans l’application de bureau (Windows, macOS, Linux).')}</p>`;

 function page(v:Vehicle){
  const readings=c.vault().diagnostics.filter(d=>d.vehicleId===v.id).sort((a,b)=>b.at.localeCompare(a.at));
  const clears=c.vault().clears.filter(d=>d.vehicleId===v.id);
  const hist=codeTimeline(readings,clears);
  const last=readings[0];
  const vin=last?vinStatus(last.vin,v.vin):'none';
  const actions=`${c.native?c.button('diag-read','Lire le véhicule','wrench'):''}${c.button('diag-manual','Saisie manuelle','plus','secondary')}${c.button('diag-csv','Importer un CSV','file','secondary')}`;
  const alert=vin==='mismatch'?`<div class="notice warn" role="alert">${esc('Attention : le numéro VIN lu sur le véhicule diffère de celui de la fiche.')} <strong>${esc(last.vin)}</strong></div>`:vin==='unknown'?`<div class="notice">${esc('Le VIN lu n’est pas encore enregistré sur la fiche du véhicule :')} <strong>${esc(last.vin)}</strong></div>`:'';
  const rows=hist.map(h=>`<tr><td><button class="btn text small" data-action="diag-detail" data-id="${esc(h.code)}"><strong class="mono">${esc(h.code)}</strong></button></td><td><span class="badge ${h.present?'overdue':'ok'}">${esc(h.present?'Présent':'Disparu')}</span></td><td>${esc(stamp(h.firstSeen))}</td><td>${esc(stamp(h.lastSeen))}</td><td class="num">${h.recurrences}</td><td>${h.kinds.map(k=>esc(kindLabels[k])).join('<br>')}</td></tr>`).join('');
  const table=hist.length?`<div class="table-wrap"><table class="data-table"><thead><tr>${['Code','État','Apparu le','Dernière lecture','Récurrences','Type'].map(h=>`<th>${esc(h)}</th>`).join('')}</tr></thead><tbody>${rows}</tbody></table></div>`:`<p class="muted">${esc('Aucun code enregistré pour ce véhicule.')}</p>`;
  const list=readings.map(r=>`<article class="panel diag-reading"><div class="section-heading"><h3>${esc(stamp(r.at))} · ${esc(c.n(r.km))} km</h3><span class="muted">${esc(r.adapter)}</span></div><p>${r.codes.length?r.codes.map(x=>`<button class="btn text small mono" data-action="diag-detail" data-id="${esc(x.code)}" title="${esc(kindLabels[x.kind])}">${esc(x.code)}</button>`).join(' '):esc('Aucun code.')}</p><p class="hint">${esc('Voyant moteur')} : ${esc(r.mil==='on'?'allumé':r.mil==='off'?'éteint':'inconnu')}${r.vin?` · VIN ${esc(r.vin)}`:''}</p>${r.freeze.length?`<details><summary>${esc('Données figées')}</summary><ul>${r.freeze.map(f=>`<li>${esc(t(f.name))} : ${esc(f.value)}</li>`).join('')}</ul></details>`:''}${r.notes?`<p class="report-note">${esc(r.notes)}</p>`:''}<div class="card-actions">${c.button('diag-explain-reading','Expliquer avec l’assistant','search','text small',`data-id="${esc(r.id)}"`)}${c.button('diag-delete','Supprimer','close','text small danger',`data-id="${esc(r.id)}"`)}</div></article>`).join('');
  const clearLog=clears.length?`<section class="panel"><h3>${esc('Journal des effacements')}</h3><ul>${[...clears].sort((a,b)=>b.at.localeCompare(a.at)).map(x=>`<li>${esc(stamp(x.at))} · ${esc(c.n(x.km))} km · ${esc(x.adapter)} · <span class="mono">${esc(x.codes.join(', ')||'—')}</span>${x.confirmed===false?` · <strong>${esc('effacement non confirmé')}</strong>`:''}</li>`).join('')}</ul></section>`:'';
  const clearBtn=c.native?c.button('diag-clear','Effacer les codes (mode 04)','close','secondary danger'):'';
  return c.title('COMPRENDRE LES VOYANTS','Diagnostic','Relevés OBD, chronologie des codes et assistant d’explication, hors ligne.',actions)+alert+`<section class="panel"><div class="section-heading"><h2>${esc('Chronologie des codes')}</h2>${clearBtn}</div>${table}</section>${clearLog}<h2 class="section-title">${esc('Historique des relevés')}</h2>${list||`<p class="muted">${esc('Aucun relevé. Lisez le véhicule avec un adaptateur ELM327, saisissez un relevé ou importez un fichier CSV.')}</p>`}<p class="hint">${esc('Aide indicative : ne remplace pas un professionnel. Détail des codes : base OBDex (CC0).')}</p>`;
 }

 // ---- connection chooser (shared by read and clear) ----
 function connectionFields(){
  return `<fieldset class="full"><legend>${esc('Connexion à l’adaptateur')}</legend>
  <label class="checkbox"><input type="radio" name="transport" value="serial" checked>${esc('Port série (USB ou Bluetooth classique)')}</label>
  <label class="checkbox"><input type="radio" name="transport" value="tcp">${esc('Wi-Fi')}</label>
  <label class="checkbox"><input type="radio" name="transport" value="ble">${esc('Bluetooth Low Energy')}</label></fieldset>
  <div class="full" data-transport="serial"><label class="field">${esc('Port')}<select name="port"><option value="">…</option></select></label><button type="button" class="btn text small" data-refresh-ports>${esc('Actualiser')}</button><details class="hint"><summary>${esc('Guide d’appairage Bluetooth (ex. Ediag P02, clones ELM327)')}</summary><ul><li>${esc('Windows : Paramètres > Bluetooth et appareils > Ajouter un appareil (code 1234 ou 0000). Puis, dans « Autres paramètres Bluetooth > Ports COM », repérez le port COM sortant et choisissez-le ici.')}</li><li>${esc('macOS : Réglages Système > Bluetooth, connectez l’adaptateur (code 1234 ou 0000), puis choisissez ici le port /dev/cu.* portant son nom.')}</li><li>${esc('Les ports marqués ★ ressemblent à un adaptateur OBD.')}</li></ul></details></div>
  <div class="full form-grid" data-transport="tcp" hidden>${c.field('Adresse IP de l’adaptateur','host','192.168.0.10','text','maxlength="45"')}${c.field('Port','tcpport','35000','number','min="1" max="65535"')}<p class="hint full">${esc('Connectez d’abord cet ordinateur au réseau Wi-Fi de l’adaptateur.')}</p></div>
  <div class="full" data-transport="ble" hidden><button type="button" class="btn secondary" data-scan-ble>${esc('Rechercher les adaptateurs Bluetooth')}</button><label class="field">${esc('Adaptateur')}<select name="bleid"><option value="">—</option></select></label></div>`;
 }
 function bindConnection(el:HTMLElement){
  const show=()=>{const v=(el.querySelector<HTMLInputElement>('[name=transport]:checked')?.value)??'serial';el.querySelectorAll<HTMLElement>('[data-transport]').forEach(b=>{b.hidden=b.dataset.transport!==v;});};
  el.querySelectorAll('[name=transport]').forEach(r=>r.addEventListener('change',show));
  const ports=async()=>{const sel=el.querySelector<HTMLSelectElement>('[name=port]')!;try{const p=await c.invoke<{port:string;label:string}[]>('obd_list_serial');sel.innerHTML=p.length?p.map(x=>`<option value="${c.esc(x.port)}">${c.esc(x.label)}</option>`).join(''):`<option value="">${c.esc(t('Aucun port détecté'))}</option>`;}catch{sel.innerHTML='';}};
  el.querySelector('[data-refresh-ports]')?.addEventListener('click',()=>void ports());void ports();
  el.querySelector<HTMLButtonElement>('[data-scan-ble]')?.addEventListener('click',async e=>{const b=e.currentTarget as HTMLButtonElement;b.disabled=true;const old=b.textContent;b.textContent=t('Recherche en cours…');try{const l=await c.invoke<{id:string;name:string}[]>('obd_scan_ble',{seconds:6});el.querySelector<HTMLSelectElement>('[name=bleid]')!.innerHTML=l.length?l.map(x=>`<option value="${c.esc(x.id)}">${c.esc(x.name)}</option>`).join(''):`<option value="">${c.esc(t('Aucun appareil trouvé'))}</option>`;}catch(err){c.toast(String(err),true);}finally{b.disabled=false;b.textContent=old;}});
 }
 function connFrom(d:FormData):{conn:Record<string,unknown>;label:string}{
  const k=String(d.get('transport'));
  if(k==='tcp')return {conn:{kind:'tcp',host:String(d.get('host')).trim(),port:Number(d.get('tcpport'))},label:'Wi-Fi'};
  if(k==='ble'){const id=String(d.get('bleid'));if(!id)throw Error('Choisissez un adaptateur Bluetooth.');return {conn:{kind:'ble',id},label:'Bluetooth LE'};}
  const port=String(d.get('port'));if(!port)throw Error('Choisissez un port série.');return {conn:{kind:'serial',port},label:'Série'};
 }
 const toDiagnostic=(v:Vehicle,r:Reading,km:number,label:string):Diagnostic=>({id:uid(),vehicleId:v.id,at:nowStamp(),km,adapter:`${r.adapter.replace(/[^\x20-\x7e]/g,'').slice(0,60)||'ELM327'} · ${label}`,source:'obd',codes:r.dtcs.slice(0,300),mil:r.mil===null?'unknown':r.mil?'on':'off',freeze:r.freeze.slice(0,60),vin:r.vin.slice(0,40),notes:r.notes.map(n=>t(n)).join(' ; ').slice(0,2000)});

 function readDialog(){
  const v=c.vehicle();if(!v)return;
  const el=c.dialog('Lire le véhicule',`<p class="full hint">${esc('Branchez l’adaptateur sur la prise OBD, mettez le contact (moteur éteint ou au ralenti) puis lancez la lecture. Aucune donnée ne quitte l’ordinateur.')}</p>${c.field('Kilométrage actuel','km',v.odometer,'number','min="0" max="9999999" required')}${connectionFields()}`,async(d)=>{
   const {conn,label}=connFrom(d);const km=Number(d.get('km'));
   const r=await c.invoke<Reading>('obd_read',{conn});
   await c.mutate(s=>{s.diagnostics.push(toDiagnostic(v,r,km,label));});
   c.toast(r.dtcs.length?'Relevé enregistré.':'Relevé enregistré : aucun code.');
  },'Lire');
  bindConnection(el);
 }
 function manualDialog(){
  const v=c.vehicle();if(!v)return;
  c.dialog('Saisie manuelle',`${c.field('Date et heure','at',nowStamp(),'datetime-local','required')}${c.field('Kilométrage','km',v.odometer,'number','min="0" max="9999999" required')}<label class="field full">${esc('Codes défaut (ex. P0301, P0420)')}<textarea name="codes" rows="2" maxlength="3000" required></textarea></label>${c.select('Type','kind',(['stored','pending','permanent'] as DtcKind[]).map(k=>({value:k,label:kindLabels[k]})),'stored')}${c.select('Voyant moteur','mil',[{value:'unknown',label:'inconnu'},{value:'on',label:'allumé'},{value:'off',label:'éteint'}],'unknown')}${c.field('Outil utilisé','adapter','Saisie manuelle','text','maxlength="200"')}<label class="field full">${esc('Notes')}<textarea name="notes" rows="2" maxlength="2000"></textarea></label>`,async d=>{
   const codes=extractCodes(String(d.get('codes')));if(!codes.length)throw Error('Aucun code valide (format P0301, C0035, B1000 ou U0100).');
   const at=String(d.get('at')).slice(0,16);
   await c.mutate(s=>{s.diagnostics.push({id:uid(),vehicleId:v.id,at,km:Number(d.get('km')),adapter:String(d.get('adapter')).trim()||'Saisie manuelle',source:'manual',codes:codes.map(code=>({code,kind:String(d.get('kind')) as DtcKind})),mil:String(d.get('mil')) as 'on',freeze:[],vin:'',notes:String(d.get('notes')).trim()});});
   c.toast('Relevé enregistré.');
  });
 }
 function csvDialog(){
  const v=c.vehicle();if(!v)return;
  c.dialog('Importer un CSV',`<p class="full hint">${esc('Colonnes reconnues : date, code (obligatoires), km, type, voyant, adaptateur, VIN, notes. Séparateur virgule, point-virgule ou tabulation. Une ligne par code ou plusieurs codes séparés par des virgules.')}</p><label class="field full">${esc('Fichier CSV')}<input type="file" name="file" accept=".csv,text/csv,text/plain" required></label>`,async d=>{
   const f=d.get('file');if(!(f instanceof File)||!f.size)throw Error('Choisissez un fichier.');if(f.size>5*1024*1024)throw Error('Fichier trop volumineux (5 Mo maximum).');
   const {readings,errors}=parseDiagnosticCsv(await f.text(),v.id,uid,v.odometer);
   if(!readings.length)throw Error(errors[0]??'Aucun relevé exploitable.');
   await c.mutate(s=>{s.diagnostics.push(...readings);});
   c.toast(errors.length?'Import terminé, certaines lignes ont été ignorées.':'Import terminé.');
  },'Importer');
 }

 // ---- clearing: read & save first, then two confirmations, then journal ----
 function clearDialog(){
  const v=c.vehicle();if(!v)return;
  const el=c.dialog('Effacer les codes (mode 04)',`<div class="notice warn full" role="alert">${esc('L’effacement supprime les codes mémorisés, éteint le voyant et efface les données figées. Les moniteurs d’émissions sont remis à zéro (contrôle technique impossible avant plusieurs trajets). Le défaut réapparaîtra s’il n’est pas réparé.')}</div><p class="full hint">${esc('Un relevé complet sera d’abord enregistré dans l’historique.')}</p>${c.field('Kilométrage actuel','km',v.odometer,'number','min="0" max="9999999" required')}${connectionFields()}<label class="checkbox full"><input name="ack1" type="checkbox" required>${esc('J’ai compris que les données figées seront perdues.')}</label>`,async d=>{
   const {conn,label}=connFrom(d);const km=Number(d.get('km'));
   // Once the operation starts it cannot be cancelled from the UI: the close buttons are disabled
   // and an abandon flag is checked right before the destructive command.
   let busy=false;
   const last=c.dialog('Dernière confirmation',`<p class="full">${esc('Effacer définitivement les codes du véhicule maintenant ? Cette action est journalisée et irréversible.')}</p><label class="checkbox full"><input name="ack2" type="checkbox" required>${esc('Je confirme l’effacement définitif des codes.')}</label>`,async()=>{
    busy=true;
    last.querySelectorAll<HTMLButtonElement>('[data-close]').forEach(b=>{b.disabled=true;});
    const abandoned=()=>!last.isConnected;
    try{
    if(abandoned())throw Error('Effacement annulé.');
    const r=await c.invoke<Reading>('obd_read',{conn});
    const saved=toDiagnostic(v,r,km,label);
    await c.mutate(s=>{s.diagnostics.push(saved);});
    if(abandoned())throw Error('Effacement annulé.');
    const entry={id:uid(),vehicleId:v.id,at:nowStamp(),km,adapter:saved.adapter,codes:[...new Set(saved.codes.map(x=>x.code))]};
    // 04 really sent but not confirmed: keep a trace (the car may have been cleared) and tell the user.
    const outcome=await c.invoke<{confirmed:boolean;reason:string}>('obd_clear',{conn});
    if(!outcome.confirmed){await c.mutate(s=>{s.clears.push({...entry,confirmed:false});});throw Error(outcome.reason||'Effacement non confirmé.');}
    await c.mutate(s=>{s.clears.push(entry);});
    c.toast('Codes effacés et journalisés.');
    }finally{busy=false;last.querySelectorAll<HTMLButtonElement>('[data-close]').forEach(b=>{b.disabled=false;});}
   },'Effacer');
   last.addEventListener('cancel',e=>{if(busy)e.preventDefault();});
   last.addEventListener('click',e=>{if(busy&&e.target===last)e.stopImmediatePropagation();},true);
  },'Continuer');
  bindConnection(el);
 }

 // ---- code detail and assistant ----
 async function detailDialog(code:string){
  let body:string;
  try{
   const row=(await loadObdex()).get(code);
   if(!row)body=`<p class="full">${esc('Code absent de la base OBDex (code constructeur ?).')}</p>`;
   else{const i=infoFromRow(row,language());
    body=`<h3 class="full">${esc(i.title)}</h3><p class="full hint">${esc(systemOf(code))}${i.mil?' · '+esc('Voyant moteur'):''}${i.emissions?' · '+esc('Émissions'):''}${i.limp?' · '+esc('Mode dégradé possible'):''}</p><p class="full">${esc(i.description)}</p>${i.causes.length?`<h4 class="full">${esc('Causes fréquentes')}</h4><ul class="full">${i.causes.map(x=>`<li>${esc(x)}</li>`).join('')}</ul>`:''}${i.symptoms.length?`<h4 class="full">${esc('Symptômes')}</h4><ul class="full">${i.symptoms.map(x=>`<li>${esc(x)}</li>`).join('')}</ul>`:''}${i.cost?`<p class="full">${esc('Coût indicatif de réparation')} : ${c.n(i.cost[0])} – ${c.n(i.cost[1])} €</p>`:''}${i.localized?'':`<p class="full hint">${esc('Détail disponible en anglais ; l’assistant peut l’expliquer dans votre langue.')}</p>`}`;}
  }catch{body=`<p class="full">${esc('Base des codes indisponible.')}</p>`;}
  const el=c.dialog(code,`${body}<p class="full">${c.native?c.button('diag-explain','Expliquer avec l’assistant','search','secondary',`data-id="${esc(code)}"`):''}</p><p class="full hint">${esc('Source : OBDex (CC0). Aide indicative.')}</p>`,async()=>{},'Fermer');
  el.querySelector('[data-close]')?.addEventListener('click',()=>el.remove());
 }
 async function explain(codes:string[]){
  const v=c.vehicle();if(!v||!codes.length)return;
  const st=await c.invoke<AiStatus>('ai_status');
  if(!st.installed){c.dialog('Assistant IA',`<p class="full">${esc('L’assistant n’est pas installé. Vous pouvez le télécharger dans Paramètres & sauvegardes (téléchargement optionnel, environ 2,8 Go).')}</p>`,async()=>{},'Fermer');return;}
  const el=c.dialog('Assistant IA',`<p class="full hint" id="ai-state">${esc('Démarrage de l’assistant… la première réponse peut prendre une minute.')}</p><div class="full ai-answer" id="ai-answer" aria-live="polite"></div><p class="full notice warn">${esc('Aide indicative : ne remplace pas un professionnel. Vérifiez toujours avec un garage avant une réparation.')}</p>`,async()=>{},'Fermer');
  const requestId=uid();
  const stop=()=>void c.invoke('ai_cancel_ask',{requestId}).catch(()=>{});
  el.addEventListener('dismiss-replace',stop);
  el.addEventListener('click',e=>{if((e.target as HTMLElement).closest('[data-close]')||e.target===el)stop();});el.addEventListener('close',stop);
  const out=el.querySelector<HTMLElement>('#ai-answer')!,state=el.querySelector<HTMLElement>('#ai-state')!;
  try{
   const obdex=await loadObdex();
   const messages=buildMessages({vault:c.vault(),vehicle:v,codes,obdex,language:language()});
   const ch=new Channel<{event:string;text?:string}>();
   ch.onmessage=m=>{if(m.event==='delta'&&m.text){state.hidden=true;out.textContent=(out.textContent??'')+m.text;}};
   await c.invoke('ai_ask',{messages,requestId,onEvent:ch});
   state.hidden=true;
  }catch(e){state.textContent=t(typeof e==='string'?e:e instanceof Error?e.message:'Assistant indisponible.');}
 }

 // ---- settings: optional assistant download ----
 async function mountAiPanel(){
  const host=document.querySelector<HTMLElement>('#ai-panel');if(!host)return;
  if(!c.native){host.innerHTML=desktopOnly();c.translate(host);return;}
  let st:AiStatus;try{st=await c.invoke<AiStatus>('ai_status');}catch{host.textContent=t('Assistant indisponible.');return;}
  if(!st.supported){host.innerHTML=`<p class="hint">${esc('Assistant non pris en charge sur cette plateforme.')}</p>`;c.translate(host);return;}
  host.innerHTML=st.installed
   ?`<p>${esc('Assistant installé. Il fonctionne uniquement sur cet ordinateur.')}</p>${c.button('ai-remove','Supprimer l’assistant','close','secondary danger')}`
   :`<p>${esc('Un assistant d’explication des codes défaut, qui fonctionne entièrement sur votre ordinateur, sans compte ni envoi de données.')}</p><p class="hint">${esc('Téléchargement unique')} : ${gb(st.model_size+st.engine_size)} ${esc('Go')} · ${esc('mémoire conseillée')} : 8 ${esc('Go')} · ${esc('Modèle Qwen3.5-4B-Car-Diagnostics (Apache-2.0) et moteur llama.cpp (MIT), depuis huggingface.co et github.com.')}</p>${c.button('ai-install','Télécharger l’assistant','download','primary')}`;
  c.translate(host);
 }
 function installDialog(){
  const el=c.dialog('Télécharger l’assistant IA',`<p class="full">${esc('L’assistant est un petit modèle de langage spécialisé dans le diagnostic automobile. Il est téléchargé une seule fois, puis fonctionne hors ligne sur cet ordinateur.')}</p><ul class="full"><li>${esc('Taille : environ 2,8 Go (modèle) + 25 Mo (moteur).')}</li><li>${esc('Licences : modèle Apache-2.0, moteur llama.cpp MIT.')}</li><li>${esc('Mémoire conseillée : 8 Go de RAM.')}</li><li>${esc('Les fichiers sont vérifiés par empreinte SHA-256 ; le téléchargement peut être repris.')}</li><li>${esc('Vos données ne quittent jamais l’ordinateur : le moteur n’écoute que sur 127.0.0.1.')}</li></ul><div class="full" id="ai-progress" hidden><progress max="100" value="0"></progress> <span id="ai-progress-text"></span></div>`,async()=>{
   const bar=el.querySelector<HTMLProgressElement>('progress')!,txt=el.querySelector<HTMLElement>('#ai-progress-text')!;el.querySelector<HTMLElement>('#ai-progress')!.hidden=false;
   const ch=new Channel<{event:string;phase?:string;done?:number;total?:number}>();
   ch.onmessage=m=>{if(m.event==='progress'&&m.total){bar.value=Math.round((m.done??0)*100/m.total);txt.textContent=`${t(m.phase==='model'?'Modèle':m.phase==='engine'?'Moteur':'Vérification')} ${bar.value} %`;}};
   await c.invoke('ai_install',{onEvent:ch});c.toast('Assistant installé.');
  },'Télécharger');
  el.querySelector('[data-close]')?.addEventListener('click',()=>void c.invoke('ai_cancel_install').catch(()=>{}));
 }

 async function action(a:string,el:HTMLElement):Promise<boolean>{
  const id=el.dataset.id??'';
  switch(a){
   case 'diag-read':readDialog();return true;
   case 'diag-manual':manualDialog();return true;
   case 'diag-csv':csvDialog();return true;
   case 'diag-clear':clearDialog();return true;
   case 'diag-detail':await detailDialog(id);return true;
   case 'diag-explain':await explain([id]);return true;
   case 'diag-explain-reading':{const r=c.vault().diagnostics.find(x=>x.id===id);if(r)await explain([...new Set(r.codes.map(x=>x.code))]);return true;}
   case 'diag-delete':c.confirm('Supprimer ce relevé ?','Le relevé sera retiré de l’historique du véhicule.',async()=>{await c.mutate(s=>{s.diagnostics=s.diagnostics.filter(x=>x.id!==id);});});return true;
   case 'ai-install':installDialog();return true;
   case 'ai-remove':c.confirm('Supprimer l’assistant ?','Le modèle et le moteur seront supprimés de cet ordinateur. Vous pourrez les télécharger à nouveau.',async()=>{await c.invoke('ai_remove');});return true;
  }
  return false;
 }
 return {page,action,mountAiPanel};
}
