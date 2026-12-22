// Tiny English/Spanish switch. Strings are written in English in the code and looked up here;
// anything missing falls back to English. The choice is shared with the guide (localStorage).

export const LANGS = { en: 'English', es: 'Español' };

// The menu bar app opens the pages with ?lang=es when a language was chosen there.
const url = new URL(location.href);
const asked = url.searchParams.get('lang');
if (asked !== null) {
  if (Object.hasOwn(LANGS, asked)) localStorage.setItem('lang', asked);
  url.searchParams.delete('lang');
  history.replaceState(history.state, '', url);
}

export let lang = localStorage.getItem('lang') || ((navigator.language || 'en').toLowerCase().startsWith('es') ? 'es' : 'en');

let dict = {};
export function setDictionary(es) {
  dict = es;
}

/** Translate an English template; {name} placeholders are filled from vars. */
export function t(en, vars = {}) {
  const s = lang === 'es' ? dict[en] ?? en : en;
  return s.replace(/\{(\w+)\}/g, (_, k) => (vars[k] ?? `{${k}}`));
}

export const locale = () => (lang === 'es' ? 'es-ES' : 'en-GB');

/** Elements with data-i18n get their English text translated; data-i18n-attr="placeholder,aria-label" for attributes. */
export function applyStatic(root = document) {
  document.documentElement.lang = lang;
  for (const el of root.querySelectorAll('[data-i18n]')) {
    if (!el.dataset.i18nEn) el.dataset.i18nEn = el.textContent.trim();
    el.textContent = t(el.dataset.i18nEn);
  }
  for (const el of root.querySelectorAll('[data-i18n-attr]')) {
    for (const a of el.dataset.i18nAttr.split(',')) {
      const key = `i18nEn${a.replace(/(^|-)(\w)/g, (_, __, c) => c.toUpperCase())}`;
      if (!el.dataset[key]) el.dataset[key] = el.getAttribute(a) || '';
      el.setAttribute(a, t(el.dataset[key]));
    }
  }
}

export function setLang(next) {
  lang = next;
  localStorage.setItem('lang', next);
}
