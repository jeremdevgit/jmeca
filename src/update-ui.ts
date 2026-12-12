import { invoke } from '@tauri-apps/api/core';
import { t } from './i18n';
import { CHECK_EVERY_MS, FIRST_CHECK_MS, RELEASES_URL, applyProgress, autoCheckEnabled, bannerVisible, progressPercent, runCheck, type Available, type Progress } from './update';

type Handle = { version: string; body?: string | null; downloadAndInstall: (cb: (e: { event: string; data?: { contentLength?: number; chunkLength?: number } }) => void) => Promise<void> };

const PREF_KEY = 'jmeca.autoUpdate';
const desktop = (): boolean => typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
const esc = (s: string): string => s.replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]!);

export const updatesEnabled = (): boolean => {
  try { return autoCheckEnabled({ autoUpdate: localStorage.getItem(PREF_KEY) !== '0' }); } catch { return true; }
};
const setUpdatesEnabled = (v: boolean): void => { try { localStorage.setItem(PREF_KEY, v ? '1' : '0'); } catch { /* optional preference */ } };

let available: Available<Handle> | null = null;
let dismissed: string | null = null;
let phase: 'idle' | 'checking' | 'downloading' | 'installing' | 'error' = 'idle';
let percent: number | null = null;
let result: '' | 'none' | 'error' = '';
let kind = 'auto';

async function pluginCheck(): Promise<Handle | null> {
  const { check } = await import('@tauri-apps/plugin-updater');
  return (await check({ timeout: 15000 })) as Handle | null;
}

async function check(manual: boolean): Promise<void> {
  if (!desktop()) return;
  if (manual) { result = ''; phase = 'checking'; dismissed = null; renderAll(); }
  const r = await runCheck<Handle>({ check: pluginCheck, settings: { autoUpdate: updatesEnabled() }, manual });
  if (manual) { phase = 'idle'; result = r.status === 'none' || r.status === 'error' ? r.status : ''; }
  if (r.status === 'available') available = r.available;
  renderAll();
}

async function install(): Promise<void> {
  if (!available) return;
  let progress: Progress = { total: 0, done: 0 };
  phase = 'downloading'; percent = null; renderAll();
  try {
    await invoke('update_prepare').catch(() => {}); // stop the local AI server before the installer runs
    await available.handle.downloadAndInstall(ev => {
      progress = applyProgress(progress, ev);
      percent = progressPercent(progress);
      if (ev.event === 'Finished') phase = 'installing';
      renderAll();
    });
    phase = 'installing'; renderAll();
    const { relaunch } = await import('@tauri-apps/plugin-process');
    await relaunch();
  } catch {
    phase = 'error'; renderAll();
  }
}

function el(tag: string, text?: string, cls?: string): HTMLElement {
  const e = document.createElement(tag);
  if (text !== undefined) e.textContent = text; // always text, never HTML
  if (cls) e.className = cls;
  return e;
}

function renderBanner(): void {
  let box = document.querySelector<HTMLElement>('#update-banner');
  if (!box) {
    box = el('aside');
    box.id = 'update-banner';
    box.setAttribute('role', 'status');
    document.body.prepend(box);
  }
  box.replaceChildren();
  box.hidden = !(desktop() && bannerVisible(available, dismissed));
  if (box.hidden || !available) return;
  const busy = phase === 'downloading' || phase === 'installing';
  const text = el('div', undefined, 'update-text');
  text.append(el('strong', t('Version {v} disponible').replace('{v}', available.version)));
  if (available.notes) text.append(el('p', available.notes, 'update-notes'));
  if (phase === 'downloading') text.append(el('p', percent === null ? t('Téléchargement…') : t('Téléchargement… {p} %').replace('{p}', String(percent)), 'hint'));
  if (phase === 'installing') text.append(el('p', t('Installation : l’application va redémarrer.'), 'hint'));
  if (phase === 'error') text.append(el('p', t('La mise à jour a échoué. Réessayez plus tard.'), 'hint'));
  const actions = el('div', undefined, 'update-actions');
  const main = el('button', t(kind === 'auto' ? 'Installer' : 'Page de téléchargement'), 'btn primary') as HTMLButtonElement;
  main.type = 'button';
  main.disabled = busy && kind === 'auto';
  main.onclick = kind === 'auto' ? () => { void install(); } : () => { void import('@tauri-apps/plugin-opener').then(m => m.openUrl(RELEASES_URL)).catch(() => {}); };
  const later = el('button', t('Plus tard'), 'btn secondary') as HTMLButtonElement;
  later.type = 'button';
  later.disabled = busy;
  later.onclick = () => { dismissed = available!.version; renderAll(); };
  actions.append(main, later);
  box.append(text, actions);
}

function renderSettings(): void {
  const status = document.querySelector('#update-status');
  if (status) status.textContent = result === 'none' ? t('JMeca est à jour.') : result === 'error' ? t('Impossible de vérifier les mises à jour (connexion ?).') : '';
  const btn = document.querySelector<HTMLButtonElement>('#update-check');
  if (btn) { btn.disabled = phase === 'checking'; btn.textContent = t(phase === 'checking' ? 'Recherche de mises à jour…' : 'Rechercher maintenant'); }
}

function renderAll(): void { renderBanner(); renderSettings(); }

// Panel for the settings page (French keys, translated by translateDOM like the rest of the page).
export function updateSettingsPanel(): string {
  if (!desktop()) return '';
  return `<section class="panel"><h2>Mises à jour</h2><label class="update-toggle"><input id="update-auto" type="checkbox"${updatesEnabled() ? ' checked' : ''}> ${esc('Rechercher les mises à jour automatiquement')}</label><div class="stack-actions"><button class="btn secondary" id="update-check" type="button">Rechercher maintenant</button></div><p id="update-status" class="hint" role="status"></p><p class="hint">Seule connexion : GitHub. Aucune donnée personnelle n’est envoyée.</p></section>`;
}

export function startUpdater(): void {
  if (!desktop()) return;
  document.addEventListener('change', e => {
    const target = e.target as HTMLElement;
    if (target.id === 'update-auto') setUpdatesEnabled((target as HTMLInputElement).checked);
    if (target.id === 'language-select') setTimeout(renderAll, 0);
  });
  document.addEventListener('click', e => {
    if ((e.target as HTMLElement).closest('#update-check')) void check(true);
  });
  invoke<string>('update_install_kind').then(k => { kind = k; renderAll(); }).catch(() => { kind = 'manual'; });
  setTimeout(() => { void check(false); }, FIRST_CHECK_MS);
  setInterval(() => { void check(false); }, CHECK_EVERY_MS);
}
