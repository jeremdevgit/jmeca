import {due,today,type Vehicle,type Vault} from './domain';

export function fleetQueue(vault:Vault,vehicles:Vehicle[],now=today()){
 const ids=new Set(vehicles.map(v=>v.id));
 const cars=new Map(vehicles.map(v=>[v.id,v]));
 return vault.parts.filter(p=>ids.has(p.vehicleId)).map(part=>{
  const vehicle=cars.get(part.vehicleId)!;
  return {vehicle,part,due:due(part,vehicle.odometer,now,vault.settings.leadDays,vault.settings.leadKm)};
 }).filter(row=>row.due.status!=='ok').sort((a,b)=>{
  const rank=(s:string)=>s==='overdue'?0:1;
  return rank(a.due.status)-rank(b.due.status)||(a.due.days??Infinity)-(b.due.days??Infinity)||(a.due.km??Infinity)-(b.due.km??Infinity)||a.vehicle.make.localeCompare(b.vehicle.make);
 });
}

function cell(value:unknown){
 let text=String(value??'').replace(/\r\n?/g,'\n');
 // Spreadsheet programs may execute formulas from user-entered vehicle fields.
 if(/^[\s\u0000-\u001f]*[=+\-@]/u.test(text))text="'"+text;
 return '"'+text.replace(/"/g,'""')+'"';
}

export function fleetCsv(vault:Vault,vehicles:Vehicle[],now=today()){
 const folders=new Map(vault.folders.map(f=>[f.id,f.name]));
 const header=['Dossier','Marque','Modèle','Version','Année','Immatriculation','Kilométrage actuel','Pièce / opération','État','Date échéance','Kilomètres restants','Dernière intervention','Kilométrage dernière intervention','Source'];
 const rows:unknown[][]=[];
 for(const vehicle of vehicles){
  const prefix=[folders.get(vehicle.folderId)??'',vehicle.make,vehicle.model,vehicle.version,vehicle.year,vehicle.registration,vehicle.odometer];
  const parts=vault.parts.filter(p=>p.vehicleId===vehicle.id);
  if(!parts.length)rows.push([...prefix,'','','','','','','']);
  for(const part of parts){
   const status=due(part,vehicle.odometer,now,vault.settings.leadDays,vault.settings.leadKm);
   rows.push([...prefix,part.name,status.status,status.date??'',status.km??'',part.lastDate,part.lastKm,part.source]);
  }
 }
 return '\ufeff'+[header,...rows].map(row=>row.map(cell).join(';')).join('\r\n')+'\r\n';
}

export interface ReportFormat{date:(iso:string)=>string;n:(x:number)=>string;money:(x:number)=>string}
export interface BookOptions{includeIdentifiers:boolean;includeNotes?:boolean;now?:string;format?:ReportFormat;label?:(text:string)=>string}
const plain:ReportFormat={date:s=>s,n:x=>String(x),money:x=>x.toFixed(2)+' €'};
const escapeHtml=(x:unknown)=>String(x??'').replace(/[&<>"']/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]!));

/**
 * Printable maintenance book of one vehicle (to be saved as PDF, e.g. for a sale).
 * Never includes owner, notes, registration document or attachments; the plate
 * and VIN are included only when `includeIdentifiers` is true. All values are escaped.
 */
export function maintenanceBookHtml(vault:Vault,vehicle:Vehicle,options:BookOptions){
 const f=options.format??plain,now=options.now??today(),L=options.label??((x:string)=>x),notes=options.includeNotes!==false;
 const list=vault.services.filter(s=>s.vehicleId===vehicle.id).sort((a,b)=>a.date.localeCompare(b.date)||a.km-b.km);
 const total=list.reduce((sum,s)=>sum+s.cost,0);
 const rows:[string,string][]=[['Marque',vehicle.make],['Modèle',vehicle.model],['Version',vehicle.version],['Année',String(vehicle.year)],['Énergie',vehicle.energy],['Boîte de vitesses',vehicle.specs.transmission],['Première immatriculation',vehicle.registrationDate?f.date(vehicle.registrationDate):''],['Kilométrage actuel',f.n(vehicle.odometer)+' km']];
 if(options.includeIdentifiers)rows.push(['Immatriculation',vehicle.registration],['Numéro de série (VIN)',vehicle.vin]);
 const identity=rows.filter(([,v])=>v.trim()).map(([k,v])=>`<tr><th>${escapeHtml(L(k))}</th><td>${escapeHtml(v)}</td></tr>`).join('');
 const body=list.length?`<table class="report-table"><thead><tr>${['Date','Kilométrage','Intervention','Garage','Coût'].map(h=>`<th>${escapeHtml(L(h))}</th>`).join('')}</tr></thead><tbody>${list.map(s=>`<tr><td>${escapeHtml(f.date(s.date))}</td><td class="num">${escapeHtml(f.n(s.km))} km</td><td><strong>${escapeHtml(s.title)}</strong>${notes&&s.notes?`<div class="report-note">${escapeHtml(s.notes)}</div>`:''}</td><td>${escapeHtml(s.garage)}</td><td class="num">${escapeHtml(f.money(s.cost))}</td></tr>`).join('')}</tbody></table>`:`<p class="report-empty">${escapeHtml(L('Aucune intervention enregistrée.'))}</p>`;
 const summary=list.length?`<p class="report-summary"><strong>${list.length}</strong> ${escapeHtml(L('interventions'))} <span>·</span> <strong>${escapeHtml(f.money(total))}</strong> ${escapeHtml(L('d’entretien enregistré'))}</p>`:'';
 return `<article class="report"><header><h1>${escapeHtml(L('Carnet d’entretien'))}</h1><h2>${escapeHtml((vehicle.make+' '+vehicle.model+' '+vehicle.version).trim())} · ${vehicle.year}</h2></header><section><h3>${escapeHtml(L('Fiche du véhicule'))}</h3><table class="report-identity"><tbody>${identity}</tbody></table></section><section><h3>${escapeHtml(L('Historique d’entretien'))}</h3>${summary}${body}</section><footer><span>${escapeHtml(L('Édité le'))}</span> <time>${escapeHtml(f.date(now))}</time> · <span>${escapeHtml(L('Document généré par JMeca. Informations déclarées par le propriétaire.'))}</span></footer></article>`;
}
