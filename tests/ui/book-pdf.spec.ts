import {test,expect} from '@playwright/test';
const png=Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==','base64');
test('maintenance book prints to a PDF with the vehicle sheet, in Japanese too',async({page})=>{
 await page.goto('/');await page.getByRole('button',{name:'Explorer la démonstration'}).click();await page.locator('#language-select').selectOption('ja');
 await page.locator('nav [data-page="book"]').click();
 await page.evaluate(()=>{window.print=()=>{};});
 await page.locator('[data-action="book-pdf"]').first().click();
 await page.getByRole('dialog').locator('[type="submit"]').click();
 const root=page.locator('#print-root');await expect(root).toHaveCount(1);
 await expect(root.locator('h1')).toHaveText('整備記録');
 await expect(root.locator('.report-table tbody tr').first()). toBeAttached();
 await page.emulateMedia({media:'print'});
 await expect(page.locator('#app')).toBeHidden();await expect(root).toBeVisible();
 const pdf=await page.pdf({format:'A4'});expect(pdf.subarray(0,5).toString()).toBe('%PDF-');expect(pdf.length).toBeGreaterThan(2000);
});
test('invoice photo: attach, preview and delete',async({page})=>{
 const errors:string[]=[];page.on('pageerror',e=>errors.push(e.message));
 await page.goto('/');await page.getByRole('button',{name:'Explorer la démonstration'}).click();
 await page.locator('nav [data-page="book"]').click();
 await page.locator('[data-action="service"]').first().click();
 const d=page.getByRole('dialog');await d.locator('[name="title"]').fill('Facture é 日本');await d.locator('[name="date"]').fill('2026-01-10');
 await d.locator('[name="km"]').fill('50000');await d.locator('[name="cost"]').fill('120');
 await d.locator('input[type="file"]').setInputFiles({name:'facture.png',mimeType:'image/png',buffer:png});
 await d.getByRole('button',{name:'Enregistrer',exact:true}).click();
 const card=page.locator('.service-card',{hasText:'Facture é 日本'});await expect(card.locator('.attachment')).toContainText('facture.png');
 await card.locator('[data-action="attachment-preview"]').click();
 await expect(page.getByRole('dialog').locator('img.attachment-preview')).toBeVisible();
 await page.getByRole('dialog').getByRole('button',{name:'Fermer'}).last().click();
 await card.locator('[data-action="attachment-delete"]').click();
 await page.getByRole('dialog').locator('[name="confirm"]').check();await page.getByRole('dialog').locator('[type="submit"]').click();
 await expect(card.locator('.attachment')).toHaveCount(0);expect(errors).toEqual([]);
});
async function openBook(page:import('@playwright/test').Page){
 await page.goto('/');await page.getByRole('button',{name:'Explorer la démonstration'}).click();
 await page.getByRole('button',{name:'Fiche véhicule'}).first().click();
 const v=page.getByRole('dialog');await v.locator('[name="vin"]').fill('VF3VINSECRET00001');await v.locator('[type="submit"]').click();
 await page.locator('nav [data-page="book"]').click();
 await page.locator('[data-action="service"]').first().click();
 const d=page.getByRole('dialog');await d.locator('[name="title"]').fill('Révision');await d.locator('[name="date"]').fill('2026-01-10');
 await d.locator('[name="km"]').fill('50000');await d.locator('[name="cost"]').fill('120');await d.locator('[name="notes"]').fill('OBSERVATION-LIBRE');
 await d.getByRole('button',{name:'Enregistrer',exact:true}).click();
 await page.evaluate(()=>{window.print=()=>{};});
}
test('print media: app UI always hidden, only #print-root printable',async({page})=>{
 await openBook(page);await page.emulateMedia({media:'print'});
 await expect(page.locator('#app')).toBeHidden();
 expect(await page.evaluate(()=>[...document.body.children].filter(e=>getComputedStyle(e).display!=='none'&&!['SCRIPT','STYLE'].includes(e.tagName)).length)).toBe(0);
 await page.emulateMedia({media:'screen'});
 await page.locator('[data-action="book-pdf"]').first().click();await page.getByRole('dialog').locator('[type="submit"]').click();
 await page.emulateMedia({media:'print'});
 const root=page.locator('#print-root');await expect(root).toBeVisible();await expect(page.locator('#app')).toBeHidden();
 expect(await page.evaluate(()=>[...document.body.children].filter(e=>getComputedStyle(e).display!=='none'&&!['SCRIPT','STYLE'].includes(e.tagName)).map(e=>e.id))).toEqual(['print-root']);
});
test('book: VIN and notes excluded unless ticked; print-root removed on afterprint and on lock',async({page})=>{
 await openBook(page);
 const run=async(vin:boolean,notes:boolean)=>{
  await page.locator('[data-action="book-pdf"]').first().click();const d=page.getByRole('dialog');
  await expect(d.locator('[name="notes"]')).toBeChecked();
  if(vin)await d.locator('[name="ids"]').check();if(!notes)await d.locator('[name="notes"]').uncheck();
  await d.locator('[type="submit"]').click();return page.locator('#print-root');
 };
 let root=await run(false,true);await expect(root).toHaveCount(1);
  expect(await root.innerText()).toContain('OBSERVATION-LIBRE');expect(await root.innerText()).not.toContain('VF3VINSECRET00001');
 root=await run(true,false);expect(await root.innerText()).toContain('VF3VINSECRET00001');expect(await root.innerText()).not.toContain('OBSERVATION-LIBRE');await expect(root.locator('.report-note')).toHaveCount(0);
 await page.evaluate(()=>window.dispatchEvent(new Event('afterprint')));await expect(page.locator('#print-root')).toHaveCount(0);
 await run(false,true);await expect(page.locator('#print-root')).toHaveCount(1);
 await page.locator('[data-action="lock"]').first().click();await expect(page.locator('#print-root')).toHaveCount(0);
});
