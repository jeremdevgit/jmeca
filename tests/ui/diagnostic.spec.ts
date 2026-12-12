import {test,expect} from '@playwright/test';
test('diagnostic: manual entry, CSV import, timeline, detail from the offline OBDex base',async({page})=>{
 const errors:string[]=[];page.on('pageerror',e=>errors.push(e.message));
 await page.goto('/');await page.getByRole('button',{name:'Explorer la démonstration'}).click();
 await page.locator('nav [data-page="diagnostic"]').click();
 await expect(page.getByRole('heading',{name:'Diagnostic'})).toBeVisible();
 await expect(page.locator('[data-action="diag-read"]')).toHaveCount(0); // desktop only
 await page.locator('[data-action="diag-manual"]').first().click();
 let d=page.getByRole('dialog');
 await d.locator('[name="at"]').fill('2026-10-01T10:00');await d.locator('[name="codes"]').fill('p0420, P0301 <b>x</b>');
 await d.locator('[type="submit"]').click();
 await expect(page.locator('.data-table tbody tr')).toHaveCount(2);
 await page.locator('[data-action="diag-csv"]').first().click();
 d=page.getByRole('dialog');
 await d.locator('input[type="file"]').setInputFiles({name:'x.csv',mimeType:'text/csv',buffer:Buffer.from('Date;Km;Code\n2026-11-01 09:00;128000;P0420\n')});
 await d.locator('[type="submit"]').click();
 const row=page.locator('.data-table tbody tr',{hasText:'P0420'});
 await expect(row).toContainText('Présent');await expect(row.locator('td').nth(4)).toHaveText('0');
 await expect(page.locator('.data-table tbody tr',{hasText:'P0301'})).toContainText('Disparu');
 await row.locator('[data-action="diag-detail"]').click();
 await expect(page.getByRole('dialog')).toContainText('Catalyst System Efficiency Below Threshold Bank 1');
 expect(errors).toEqual([]);
});
