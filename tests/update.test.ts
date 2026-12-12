import {test} from 'node:test';
import assert from 'node:assert/strict';
import {MAX_NOTES,applyProgress,autoCheckEnabled,bannerVisible,notesText,progressPercent,runCheck} from '../src/update';
import {readFileSync} from 'node:fs';
import {resolve} from 'node:path';
// @ts-expect-error plain .mjs script without type declarations
import {buildLatest} from '../scripts/make-latest-json.mjs';

const found={version:'0.3.2',body:'Nouveautés'};
test('update setting is on by default and only off when explicitly disabled',()=>{
  assert.equal(autoCheckEnabled(undefined),true);assert.equal(autoCheckEnabled({}),true);assert.equal(autoCheckEnabled({autoUpdate:false}),false);
});
test('a disabled setting skips the check unless the user asks',async()=>{
  let calls=0;const check=async()=>{calls++;return found;};
  assert.deepEqual(await runCheck({check,settings:{autoUpdate:false}}),{status:'skipped'});
  assert.equal(calls,0);
  assert.equal((await runCheck({check,settings:{autoUpdate:false},manual:true})).status,'available');
});
test('runCheck reports available, none and error',async()=>{
  const r=await runCheck({check:async()=>found,settings:{}});
  assert.equal(r.status,'available');
  if(r.status==='available'){assert.equal(r.available.version,'0.3.2');assert.equal(r.available.notes,'Nouveautés');}
  assert.equal((await runCheck({check:async()=>null,settings:{}})).status,'none');
  assert.equal((await runCheck({check:async()=>{throw new Error('offline');},settings:{}})).status,'error');
});
test('banner shows for an available version unless dismissed ("Plus tard")',()=>{
  assert.equal(bannerVisible(null,null),false);
  assert.equal(bannerVisible({version:'1.0.0'},null),true);
  assert.equal(bannerVisible({version:'1.0.0'},'1.0.0'),false);
  assert.equal(bannerVisible({version:'1.0.1'},'1.0.0'),true);
});
test('release notes are plain, bounded text',()=>{
  assert.equal(notesText('a'.repeat(MAX_NOTES+50)).length,MAX_NOTES+1);
  assert.equal(notesText('x\u0000y\u001b[31m'),'xy[31m');
  assert.equal(notesText('<img src=x onerror=alert(1)>'),'<img src=x onerror=alert(1)>');
  assert.equal(notesText(undefined),'');
});
test('download progress accumulates and handles an unknown size',()=>{
  let s=applyProgress({total:0,done:0},{event:'Started',data:{contentLength:200}});
  s=applyProgress(s,{event:'Progress',data:{chunkLength:50}});
  assert.equal(progressPercent(s),25);
  s=applyProgress(s,{event:'Progress',data:{chunkLength:500}});
  assert.equal(progressPercent(s),100);
  assert.equal(progressPercent(applyProgress({total:0,done:0},{event:'Started',data:{}})),null);
});
test('update strings are translated in the 7 locales',()=>{
  const keys=['Mises à jour','Version {v} disponible','Installer','Plus tard','Page de téléchargement','Téléchargement… {p} %','Téléchargement…','Installation : l’application va redémarrer.','La mise à jour a échoué. Réessayez plus tard.','Rechercher les mises à jour automatiquement','Rechercher maintenant','Recherche de mises à jour…','JMeca est à jour.','Impossible de vérifier les mises à jour (connexion ?).','Seule connexion : GitHub. Aucune donnée personnelle n’est envoyée.'];
  for(const l of ['en','es','de','it','pt','zh-CN','ja']){
    const d=JSON.parse(readFileSync(resolve(import.meta.dirname,`../src/locales/${l}.json`),'utf8'));
    for(const k of keys)assert.ok(d[k]&&d[k]!==k,`${l}: ${k}`);
  }
});

const names=['JMeca_0.3.2_x64-setup.exe','JMeca_0.3.2_x64-setup.exe.sig','JMeca_0.3.2_universal.app.tar.gz','JMeca_0.3.2_universal.app.tar.gz.sig','JMeca_0.3.2_amd64.AppImage','JMeca_0.3.2_amd64.AppImage.sig','JMeca_0.3.2_amd64.deb'];
const build=(extra={})=>buildLatest({names,readSig:(n:string)=>`sig-of-${n}\n`,repo:'jeremdevgit/jmeca',tag:'v0.3.2-beta.1',version:'0.3.2',notes:'N',date:new Date('2026-12-11T00:00:00Z'),...extra});
test('latest.json lists every platform; the announced version is the app version, URLs use the tag',()=>{
  const j=build();
  assert.equal(j.version,'0.3.2');
  assert.deepEqual(Object.keys(j.platforms).sort(),['darwin-aarch64','darwin-x86_64','linux-x86_64','windows-x86_64']);
  assert.equal(j.platforms['windows-x86_64'].url,'https://github.com/jeremdevgit/jmeca/releases/download/v0.3.2-beta.1/JMeca_0.3.2_x64-setup.exe');
  assert.equal(j.platforms['windows-x86_64'].signature,'sig-of-JMeca_0.3.2_x64-setup.exe.sig');
});
test('latest.json fails on a missing signature, a missing artifact or an odd tag',()=>{
  assert.throws(()=>build({names:names.filter(n=>n!=='JMeca_0.3.2_amd64.AppImage.sig')}),/missing signature/);
  assert.throws(()=>build({names:names.filter(n=>!n.includes('app.tar.gz'))}),/exactly one/);
  assert.throws(()=>build({tag:'latest'}),/invalid tag/);
});
