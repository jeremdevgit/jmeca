import {type Vault,type Vehicle} from './domain';
import {codeTimeline,vinStatus} from './obd';
import {infoFromRow,type ObdexRow} from './obdex';
export interface ChatMessage{role:'system'|'user'|'assistant';content:string}
export const LANGUAGE_NAMES:Record<string,string>={fr:'French',en:'English',es:'Spanish',de:'German',it:'Italian',pt:'Portuguese','zh-CN':'Simplified Chinese',ja:'Japanese'};
const MAX_CONTEXT=24000;
/** Builds the prompt. Pure: no network, nothing leaves the computer except to the local server. */
export function buildMessages(o:{vault:Vault;vehicle:Vehicle;codes:string[];obdex:Map<string,ObdexRow>;language:string;question?:string}):ChatMessage[]{
 const {vault,vehicle:v,codes}=o,lang=LANGUAGE_NAMES[o.language]??'English';
 const sys=`You are a careful car diagnostic assistant. Answer in ${lang}. Use the context given (vehicle, trouble codes with reference data, maintenance and diagnostic history). Explain likely causes in order of probability, what to check first, whether the car can still be driven, and rough costs when known. Never invent facts about the vehicle; say when you are unsure. Remind the user that your answer is indicative and does not replace a professional.`;
 const lines:string[]=[];
 lines.push(`Vehicle: ${[v.make,v.model,v.version].filter(Boolean).join(' ')}, year ${v.year}, energy ${v.energy}, ${v.odometer} km${v.specs.transmission?`, transmission ${v.specs.transmission}`:''}.`);
 lines.push('Trouble codes:');
 for(const c of codes){const row=o.obdex.get(c);if(!row){lines.push(`- ${c}: no reference data.`);continue;}const i=infoFromRow(row,'en');lines.push(`- ${c}: ${i.title}. ${i.description}${i.causes.length?` Common causes: ${i.causes.join('; ')}.`:''}${i.symptoms.length?` Symptoms: ${i.symptoms.join('; ')}.`:''}${i.cost?` Typical repair cost: ${i.cost[0]}-${i.cost[1]} EUR.`:''}`);}
 const services=vault.services.filter(s=>s.vehicleId===v.id).sort((a,b)=>b.date.localeCompare(a.date)).slice(0,10);
 if(services.length){lines.push('Recent maintenance:');for(const s of services)lines.push(`- ${s.date}, ${s.km} km: ${s.title}`);}
 const readings=vault.diagnostics.filter(d=>d.vehicleId===v.id);
 if(readings.length){
  lines.push('Diagnostic history (code: first seen, last seen, present now, recurrences):');
  for(const h of codeTimeline(readings,vault.clears.filter(c=>c.vehicleId===v.id)).slice(0,25))lines.push(`- ${h.code}: ${h.firstSeen.slice(0,10)}, ${h.lastSeen.slice(0,10)}, ${h.present?'yes':'no'}, ${h.recurrences}`);
  const last=[...readings].sort((a,b)=>b.at.localeCompare(a.at))[0];
  if(last.freeze.length)lines.push('Latest freeze frame: '+last.freeze.map(f=>`${f.name}=${f.value}`).join(', ')+'.');
  if(vinStatus(last.vin,v.vin)==='mismatch')lines.push('Note: the VIN read from the car differs from the VIN on file.');
 }
 let context=lines.join('\n');if(context.length>MAX_CONTEXT)context=context.slice(0,MAX_CONTEXT)+'\n[context truncated]';
 const q=o.question?.trim()||`Explain these trouble codes (${codes.join(', ')}) and what I should do.`;
 return [{role:'system',content:sys},{role:'user',content:`${context}\n\nQuestion: ${q.slice(0,1000)}`}];
}
