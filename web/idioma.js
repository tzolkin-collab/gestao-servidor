// O idioma do site da nuvem. O português é a fonte: o texto do código é a chave, e
// en.js guarda a tradução. Texto da pessoa (tarefas, notas, conversas) nunca passa
// por aqui. Sem escolha gravada, vale o idioma do aparelho.

import en from "./en.js";

const KEY = "tzg.idioma";
const saved = localStorage.getItem(KEY);
export const lang = saved === "pt" || saved === "en" ? saved
  : (navigator.language || "pt").toLowerCase().startsWith("pt") ? "pt" : "en";
export const locale = lang === "en" ? "en-GB" : "pt-BR";

export function setLang(next) {
  localStorage.setItem(KEY, next);
  location.reload();
}

const fill = (text, values) => text.replace(/\{(\d+)\}/g, (all, i) => values[i] ?? all);

/** t("Salvar") ou t`há ${n} min`, que vira a chave "há {0} min". */
export function t(text, ...values) {
  const key = Array.isArray(text) ? text.reduce((all, part, i) => `${all}{${i - 1}}${part}`) : text;
  return fill((lang === "en" && en[key]) || key, values);
}

// As mensagens que o servidor manda prontas, algumas com um pedaço variável.
const patterns = Object.keys(en).filter((key) => key.includes("{0}")).map((key) => [
  new RegExp(`^${key.replace(/[.*+?^$()|[\]\\]/g, "\\$&").replace(/\{\d+\}/g, "([^]+?)")}$`), key,
]);

export function server(message) {
  if (lang !== "en" || !message) return message;
  if (en[message]) return en[message];
  for (const [pattern, key] of patterns) {
    const found = pattern.exec(message);
    if (found) return fill(en[key], found.slice(1).map(server));
  }
  return message;
}

// O texto fixo das páginas (avisos.html e widget.html).
function translatePage() {
  document.documentElement.lang = locale;
  document.title = t(document.title);
  const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  while (walker.nextNode()) {
    const node = walker.currentNode;
    const text = node.data.trim();
    if (en[text] && node.parentElement.translate) node.data = node.data.replace(text, () => en[text]);
  }
  for (const node of document.querySelectorAll("[aria-label]")) node.setAttribute("aria-label", t(node.getAttribute("aria-label")));
}
if (lang === "en") translatePage();

// O service worker não lê o localStorage: deixa a escolha onde ele alcança.
if ("caches" in window) {
  caches.open("tzg-idioma").then((box) => box.put("/_m/idioma", new Response(lang))).catch(() => {});
}
