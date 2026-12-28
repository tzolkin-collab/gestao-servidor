// O site da nuvem do Tzolkin Gestão: a entrada (parear o aparelho) e o modo
// reduzido, para quando o PC está desligado. Com o PC ligado, a nuvem entrega o
// próprio app do PC e esta página nem aparece. Sem build: um módulo só. As
// coleções vêm de /api/v1/c/<slug> e são gravadas pelo caminho da sincronização
// (/api/v1/sync/push), com o registro inteiro.

import { lang, locale, server, setLang, t } from "./idioma.js";

const SLUGS = ["tarefas", "lancamentos", "projetos", "metas", "reunioes", "contatos"];
const TOKEN = "tzg.token";
const CACHE = "tzg.dados";
// Quem publica uma versão modificada aponta para o código dela.
const SOURCE = "https://github.com/tzolkin-collab/gestao-servidor";

// Opções iguais às do app do PC (domain/collections.py).
const OPTIONS = {
  task_status: [["a_fazer", t("A fazer"), "gray"], ["em_andamento", t("Em andamento"), "blue"], ["concluida", t("Concluída"), "green"]],
  priority: [["alta", t("Alta"), "red"], ["media", t("Média"), "yellow"], ["baixa", t("Baixa"), "gray"]],
  assignee: [["eu", t("Eu"), "blue"], ["equipe", t("Equipe"), "purple"]],
  kind: [["receita", t("Receita"), "green"], ["despesa", t("Despesa"), "red"]],
  pay_status: [["pendente", t("Pendente"), "yellow"], ["pago", t("Pago"), "green"]],
  category: [["projeto", t("Projeto"), "blue"], ["infraestrutura", t("Infraestrutura"), "purple"], ["ferramentas", t("Ferramentas"), "orange"], ["impostos", t("Impostos"), "brown"], ["contabilidade", t("Contabilidade"), "yellow"], ["pessoal", t("Pessoal"), "pink"], ["outros", t("Outros"), "gray"]],
  project_status: [["proposta", t("Proposta"), "gray"], ["ativo", t("Ativo"), "blue"], ["pausado", t("Pausado"), "yellow"], ["concluido", t("Concluído"), "green"]],
  goal_status: [["nao_iniciada", t("Não iniciada"), "gray"], ["em_andamento", t("Em andamento"), "blue"], ["pausada", t("Pausada"), "yellow"], ["concluida", t("Concluída"), "green"]],
  meeting_status: [["agendada", t("Agendada"), "blue"], ["realizada", t("Realizada"), "green"], ["cancelada", t("Cancelada"), "gray"]],
};

const ICONS = {
  menu: '<path d="M5 8h14M5 12h9M5 16h6"/>',
  home: '<path d="M4 11.500 12 4.500l8 7M6.500 10v9.500h11V10"/>',
  chat: '<path d="M12 4c4.7 0 8.5 3.2 8.5 7.2s-3.8 7.2-8.5 7.2c-.9 0-1.8-.1-2.6-.3L5 20l.8-3.5C4.400 15.200 3.500 13.300 3.500 11.200 3.500 7.200 7.300 4 12 4z"/>',
  tasks: '<path d="m4 7 1.600 1.600L8.500 5.500M12 7h8M12 17h8"/><circle cx="6" cy="17" r="2"/>',
  wallet: '<path d="M4 7.500A2.500 2.500 0 0 1 6.500 5H18v3"/><rect x="4" y="8" width="16" height="11" rx="2.500"/><path d="M16 13.500h.010"/>',
  note: '<path d="M13 4.500H7A2.500 2.500 0 0 0 4.500 7v10A2.500 2.500 0 0 0 7 19.500h10a2.500 2.500 0 0 0 2.500-2.500v-6"/><path d="m18 3.500 2.500 2.500-7.500 7.500-3 .500.500-3z"/>',
  laptop: '<rect x="5" y="5.500" width="14" height="9.500" rx="1.800"/><path d="M3 18.500h18"/>',
  code: '<path d="m9 8-4 4 4 4M15 8l4 4-4 4M13.500 6l-3 12"/>',
  plus: '<path d="M12 5v14M5 12h14"/>',
  up: '<path d="M12 19V5M6 11l6-6 6 6"/>',
  stop: '<rect x="7" y="7" width="10" height="10" rx="2" fill="currentColor"/>',
  close: '<path d="M6 6l12 12M18 6 6 18"/>',
  check: '<path d="m5 12.500 4.500 4.500L19 7.500"/>',
  refresh: '<path d="M19.500 12a7.500 7.500 0 1 1-2.200-5.300M19.500 4.500v4h-4"/>',
  back: '<path d="m14.500 5-7 7 7 7"/>',
  next: '<path d="m9.500 5 7 7-7 7"/>',
  search: '<circle cx="11" cy="11" r="6.500"/><path d="m16 16 4 4"/>',
  pencil: '<path d="m15.500 5.500 3 3L9 18l-4 1 1-4z"/>',
  terminal: '<path d="m5 8 4 4-4 4M12 16h7"/>',
  folder: '<path d="M3.500 7A2 2 0 0 1 5.500 5h4l2 2.500h7a2 2 0 0 1 2 2V17a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2z"/>',
  target: '<circle cx="12" cy="12" r="8.500"/><circle cx="12" cy="12" r="4.500"/><circle cx="12" cy="12" r="0.800"/>',
  calendar: '<rect x="3.500" y="5" width="17" height="15.500" rx="2.500"/><path d="M8 3v4M16 3v4M3.500 10h17"/>',
  people: '<circle cx="9" cy="8.500" r="3.500"/><path d="M2.500 20a6.500 6.500 0 0 1 13 0M16 5.500a3.500 3.500 0 0 1 0 6.500M18 14.500a6.500 6.500 0 0 1 3.500 5.500"/>',
  grid: '<rect x="3.500" y="3.500" width="7" height="7" rx="1.500"/><rect x="13.500" y="3.500" width="7" height="7" rx="1.500"/><rect x="3.500" y="13.500" width="17" height="7" rx="1.500"/>',
  bell: '<path d="M6 16.500V11a6 6 0 0 1 12 0v5.500l1.500 2h-15z"/><path d="M10 20.500a2 2 0 0 0 4 0"/>',
  globe: '<circle cx="12" cy="12" r="8.500"/><path d="M3.500 12h17M12 3.500c3 2.500 3 14.500 0 17M12 3.500c-3 2.500-3 14.500 0 17"/>',
  gear: '<path d="M4 7.500h9M19 7.500h1M4 16.500h1M11 16.500h9"/><circle cx="16" cy="7.500" r="2.500"/><circle cx="8" cy="16.500" r="2.500"/>',
  phone: '<rect x="6.500" y="2.500" width="11" height="19" rx="2.500"/><path d="M11 18.500h2"/>',
};

const svg = (name) =>
  `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${ICONS[name]}</svg>`;

/** Cria um elemento. Texto entra sempre como texto, nunca como HTML. */
function el(tag, props = {}, ...kids) {
  const node = document.createElement(tag);
  for (const [key, value] of Object.entries(props)) {
    if (value == null || value === false) continue;
    if (key === "class") node.className = value;
    else if (key === "icon") node.innerHTML = svg(value); // filhos entram depois do ícone
    else if (key.startsWith("on")) node.addEventListener(key.slice(2), value);
    else if (key in node && key !== "list" && key !== "form") node[key] = value;
    else node.setAttribute(key, value === true ? "" : value);
  }
  node.append(...kids.flat(Infinity).filter((kid) => kid != null && kid !== false));
  return node;
}

// -- datas e dinheiro --------------------------------------------------------

const pad = (n) => String(n).padStart(2, "0");
const isoDate = (d) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
const today = () => isoDate(new Date());
const parseDate = (iso) => new Date(`${iso}T12:00:00`);
const money = new Intl.NumberFormat(locale, { style: "currency", currency: "BRL" });
const brl = (cents) => money.format((cents || 0) / 100);
const dayMonth = new Intl.DateTimeFormat(locale, { day: "numeric", month: "short" });
const weekday = new Intl.DateTimeFormat(locale, { weekday: "short" });
const dateTime = new Intl.DateTimeFormat(locale, { dateStyle: "short", timeStyle: "short" });

function shortDate(iso) {
  if (!iso) return "";
  const days = Math.round((parseDate(iso) - parseDate(today())) / 86400000);
  if (days === 0) return t("Hoje");
  if (days === 1) return t("Amanhã");
  if (days === -1) return t("Ontem");
  const text = dayMonth.format(parseDate(iso)).replace(".", "");
  if (days > 1 && days < 7) return `${weekday.format(parseDate(iso)).replace(".", "")}, ${text}`;
  return iso.slice(0, 4) === today().slice(0, 4) ? text : `${text} ${iso.slice(0, 4)}`;
}

function ago(iso) {
  const minutes = Math.round((Date.now() - new Date(iso)) / 60000);
  if (!Number.isFinite(minutes)) return "";
  if (minutes < 1) return t("agora");
  if (minutes < 60) return t`há ${minutes} min`;
  if (minutes < 60 * 24) return t`há ${Math.round(minutes / 60)} h`;
  const days = Math.round(minutes / 1440);
  return days === 1 ? t("ontem") : t`há ${days} dias`;
}

/** "1.234,56", "1234.56" e "1234" viram centavos; vazio ou inválido, null. */
function parseMoney(text) {
  let clean = String(text).replace(/[^0-9.,]/g, "");
  if (!clean) return null;
  // Em inglês a vírgula separa milhares, a não ser que só ela apareça antes dos centavos ("12,50").
  if (lang === "en" && !/^\d+,\d{1,2}$/.test(clean)) clean = clean.replace(/,/g, "");
  if (clean.includes(",")) clean = clean.replace(/[.]/g, "").replace(",", ".");
  const value = Number(clean);
  return Number.isFinite(value) ? Math.round(value * 100) : null;
}

const label = (options, value) => OPTIONS[options].find((o) => o[0] === value) || [value, value, "gray"];
const tag = (options, value) => {
  if (!value) return null;
  const [, text, color] = label(options, value);
  return el("span", { class: `tag tag-${color}` }, text);
};

// -- estado e API --------------------------------------------------------------

// O chat com o Gemini da nuvem. Nada dele vai para a cópia sem internet.
function emptyAi() {
  return { status: null, chats: null, open: {}, asking: null, loading: {} };
}

const state = {
  token: localStorage.getItem(TOKEN),
  data: null, // { tarefas: [...], ... }
  loadedAt: null,
  offline: false,
  loading: false,
  taskView: "abertas",
  month: today().slice(0, 7),
  pcOnline: null, // null enquanto não perguntou
  wake: { ready: null, since: 0, sending: false, late: false }, // ligar o PC pela Alexa (wake.rs)
  ai: emptyAi(),
};
const drafts = {}; // o que está digitado na caixa de cada tela

// O app completo passa para cá o que estava escrito quando o PC desligou (pc-away.js).
const carried = sessionStorage.getItem("tzg.draft");
if (carried) {
  drafts.ia = carried;
  sessionStorage.removeItem("tzg.draft");
}

async function api(path, options = {}) {
  const headers = { Authorization: `Bearer ${state.token}` };
  if (options.body) headers["Content-Type"] = "application/json";
  const response = await fetch(path, { ...options, headers });
  if (response.status === 401) {
    signOut();
    throw new Error(t("Este aparelho foi desconectado."));
  }
  const body = await response.json().catch(() => ({}));
  if (!response.ok) {
    const error = new Error(server(body.detail) || t`Erro ${response.status}.`);
    error.status = response.status;
    throw error;
  }
  return body;
}

// Com o PC ligado, a nuvem entrega o app dele no mesmo endereço: basta recarregar.
// `tzg.full` evita ficar recarregando se, por algum motivo, esta página voltar.
function openFullApp() {
  sessionStorage.setItem("tzg.full", "1");
  location.reload();
}

async function checkPc() {
  if (!state.token || document.visibilityState !== "visible") return;
  try {
    const before = state.pcOnline;
    state.pcOnline = (await api("/api/v1/pc/status")).online;
    if (!state.pcOnline) sessionStorage.removeItem("tzg.full");
    // Pedi para ligar e ele subiu: abre o app completo, como prometido no aviso.
    if (state.pcOnline && state.wake.since) return openFullApp();
    if (state.pcOnline && before === null && !sessionStorage.getItem("tzg.full")) return openFullApp();
    const couldWake = state.wake.ready;
    if (!state.pcOnline && !couldWake) state.wake.ready = (await api("/api/v1/pc/wake")).ready;
    const changed = state.pcOnline !== before || state.wake.ready !== couldWake;
    if (changed && !document.querySelector(".sheet")) render();
  } catch {
    /* sem internet: fica como estava */
  }
}

// -- ligar o PC (crates/server/src/wake.rs) -------------------------------------
const WAKE_LIMIT = 4 * 60 * 1000; // o Windows e o Gestão costumam subir em 1 ou 2 minutos
let wakeTimer;

async function wakePc() {
  const wake = state.wake;
  if (wake.sending || wake.since) return;
  Object.assign(wake, { sending: true, late: false });
  render();
  try {
    const answer = await api("/api/v1/pc/wake", { method: "POST" });
    if (answer.online) return openFullApp();
    wake.since = Date.now();
    clearInterval(wakeTimer);
    wakeTimer = setInterval(watchWake, 5000);
  } catch (error) {
    toast(error instanceof TypeError ? t("Sem conexão com a nuvem.") : error.message);
  } finally {
    wake.sending = false;
    if (!document.querySelector(".sheet")) render();
  }
}

/** Enquanto o PC sobe: pergunta a cada 5 s e desiste em 4 minutos. */
function watchWake() {
  if (Date.now() - state.wake.since < WAKE_LIMIT) return checkPc();
  clearInterval(wakeTimer);
  Object.assign(state.wake, { since: 0, late: true });
  if (!document.querySelector(".sheet")) render();
}

function pcBanner() {
  const wake = state.wake;
  const text = wake.since ? t("Ligando o PC. Costuma levar de 1 a 2 minutos; o app completo abre sozinho quando ele responder.")
    : wake.late ? t("O PC não respondeu em 4 minutos. Veja se a Echo está na internet e se o PC está na tomada.")
    : t("O computador está desligado: aqui ficam só IA, tarefas, financeiro e projetos.")
      + (wake.ready === false ? t(" Para ligar o PC daqui, configure em Integrações → Ambientes, quando ele estiver ligado.") : "");
  return el("div", { class: "banner", role: "status" }, el("p", {}, text),
    wake.ready && !wake.since && el("button", { class: "pill-btn light", type: "button", disabled: wake.sending, onclick: wakePc },
      wake.sending ? t("Pedindo…") : wake.late ? t("Tentar de novo") : t("Ligar o PC")));
}

/** O botão do computador na barra: vale em qualquer tela, até dentro da conversa. */
function pcButton() {
  const wake = state.wake;
  if (state.pcOnline) return openFullApp();
  if (wake.since) return toast(t("O PC está ligando. O app completo abre sozinho."));
  if (!wake.ready) return toast(t("O computador está desligado. Abra o Tzolkin Gestão no PC."));
  if (confirm(t("Ligar o computador agora?"))) wakePc();
}

function readCache() {
  try {
    const cached = JSON.parse(localStorage.getItem(CACHE));
    if (cached && cached.data) {
      state.data = cached.data;
      state.loadedAt = cached.at;
    }
  } catch {
    localStorage.removeItem(CACHE);
  }
}

function writeCache() {
  try {
    localStorage.setItem(CACHE, JSON.stringify({ data: state.data, at: state.loadedAt }));
  } catch {
    /* sem espaço: segue sem a cópia para uso sem internet */
  }
}

async function load() {
  if (state.loading) return;
  state.loading = true;
  render();
  try {
    const lists = await Promise.all(SLUGS.map((slug) => api(`/api/v1/c/${slug}`)));
    state.data = Object.fromEntries(SLUGS.map((slug, i) => [slug, lists[i]]));
    state.loadedAt = new Date().toISOString();
    state.offline = false;
    writeCache();
  } catch (error) {
    if (!state.token) return;
    state.offline = true;
    if (!state.data) toast(error.message);
  } finally {
    state.loading = false;
    render();
  }
}

/** Grava um registro: aplica na tela, manda para a nuvem e desfaz se a nuvem recusar. */
async function save(slug, record, op) {
  const list = state.data[slug];
  const index = list.findIndex((r) => r.id === record.id);
  const before = index >= 0 ? list[index] : null;
  const now = new Date().toISOString();
  const next = { ...record, updated_at: now };
  if (op === "delete") next.deleted_at = now;

  if (op === "delete") list.splice(index, 1);
  else if (index >= 0) list[index] = next;
  else list.push(next);
  render();

  try {
    const result = await api("/api/v1/sync/push", {
      method: "POST",
      body: JSON.stringify({ changes: [{ entity: slug, entity_id: next.id, op, payload: next }] }),
    });
    if (result.errors.length) throw new Error(server(result.errors[0].message));
    if (result.stale.length) {
      toast(t("Esse registro mudou em outro aparelho. Atualizei a lista."));
      await load();
      return false;
    }
    writeCache();
    return true;
  } catch (error) {
    const at = list.findIndex((r) => r.id === next.id);
    if (before && at >= 0) list[at] = before;
    else if (before) list.push(before);
    else if (at >= 0) list.splice(at, 1);
    render();
    toast(navigator.onLine ? t`Não gravou: ${error.message}` : t("Sem internet: a mudança não foi gravada."));
    return false;
  }
}

function signOut() {
  localStorage.removeItem(TOKEN);
  localStorage.removeItem(CACHE);
  fetch("/api/v1/session/end", { method: "POST" }).catch(() => {});
  Object.assign(state, { token: null, data: null, pcOnline: null, ai: emptyAi() });
  closeOverlay();
  render();
}

// -- o chat com o Gemini (crates/server/src/ai.rs) --------------------------------

/** Busca uma vez e redesenha. `key` evita pedir de novo enquanto está indo. */
async function aiFetch(key, path, keep) {
  const ai = state.ai;
  if (ai.loading[key]) return;
  ai.loading[key] = true;
  try {
    keep(ai, await api(path));
  } catch (error) {
    keep(ai, { failed: error.message });
  }
  delete ai.loading[key];
  if (ai === state.ai && state.token) render();
}

const loadAiStatus = () => aiFetch("status", "/api/v1/ai/status", (ai, body) => {
  ai.status = body.failed ? { ready: false, reason: body.failed } : body;
});
const loadAiChats = () => aiFetch("chats", "/api/v1/ai/chats", (ai, body) => { ai.chats = body; });
const loadAiChat = (id) => aiFetch(`chat:${id}`, `/api/v1/ai/chats/${id}`, (ai, body) => { ai.open[id] = body; });

/** Manda a pergunta. A resposta pode levar até 80 s; a tela mostra os pontinhos. */
async function ask(chat, text) {
  const ai = state.ai;
  ai.asking = { chat, text };
  render();
  try {
    const path = chat ? `/api/v1/ai/chats/${chat}/messages` : "/api/v1/ai/chats";
    const body = await api(path, { method: "POST", body: JSON.stringify({ text }) });
    const before = chat ? ai.open[chat]?.messages || [] : [];
    ai.open[body.id] = {
      id: body.id,
      title: (chat && ai.open[chat]?.title) || text.split("\n")[0].slice(0, 80),
      messages: [...before, { role: "user", text }, body.answer],
    };
    ai.asking = null;
    ai.chats = null; // a lista muda de ordem
    // Só leva à conversa nova quem continua na tela em que perguntou.
    if (!chat && state.ai === ai && location.hash === "#ia") location.hash = `#ia/${body.id}`;
    else render();
  } catch (error) {
    ai.asking = null;
    const key = chat ? `ia/${chat}` : "ia";
    if (!drafts[key]) drafts[key] = text;
    // A pergunta pode ter chegado mesmo sem a resposta voltar: relê o que ficou.
    if (chat) delete ai.open[chat];
    ai.chats = null;
    toast(error instanceof TypeError ? t("Sem conexão com o servidor.") : error.message);
    render();
  }
}

// -- peças de tela ---------------------------------------------------------------

let toastTimer;
function toast(message) {
  document.querySelector(".toast")?.remove();
  document.body.append(el("div", { class: "toast", role: "status" }, message));
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => document.querySelector(".toast")?.remove(), 4000);
}

function closeOverlay() {
  document.documentElement.classList.remove("locked");
  document.querySelector(".backdrop")?.remove();
  document.querySelector(".sheet")?.remove();
  document.querySelector(".drawer")?.remove();
}

function field(name, text, control) {
  control.name = name;
  return el("label", { class: "field" }, el("span", {}, text), control);
}

function select(options, value, empty) {
  const node = el("select", {},
    empty != null && el("option", { value: "" }, empty),
    options.map(([v, text]) => el("option", { value: v }, text)));
  node.value = value || "";
  return node;
}

/** Folha de formulário. `onSave(valores)` devolve o problema, ou nada se gravou. */
function openSheet({ title, fields, onSave, onDelete }) {
  closeOverlay();
  const submit = el("button", { type: "submit", class: "pill-btn light" }, t("Salvar"));
  const form = el("form", { class: "sheet", role: "dialog", "aria-label": title, novalidate: true },
    el("div", { class: "sheet-head" },
      el("button", { type: "button", class: "orb small", icon: "close", "aria-label": t("Cancelar"), onclick: closeOverlay }),
      el("h2", {}, title),
      submit),
    el("div", { class: "sheet-body" },
      fields,
      onDelete && el("div", { class: "danger-zone" },
        el("button", { type: "button", class: "text-btn danger", onclick: () => {
          if (confirm(t("Excluir? Dá para recuperar na lixeira do app no PC."))) { closeOverlay(); onDelete(); }
        } }, t("Excluir")))));
  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    const values = Object.fromEntries(new FormData(form));
    submit.disabled = true;
    const problem = await onSave(values);
    submit.disabled = false;
    if (problem) toast(problem);
    else closeOverlay();
  });
  // Com o teclado aberto, traz o campo tocado para o meio da folha.
  form.addEventListener("focusin", (event) => {
    setTimeout(() => event.target.scrollIntoView?.({ block: "center", behavior: "smooth" }), 320);
  });
  document.documentElement.classList.add("locked");
  document.body.append(el("div", { class: "backdrop", onclick: closeOverlay }), form);
}

const projectOptions = () =>
  [...state.data.projetos].sort((a, b) => a.name.localeCompare(b.name, locale)).map((p) => [p.id, p.name || t("Sem nome")]);
const projectName = (id) => state.data.projetos.find((p) => p.id === id)?.name;

const newTask = (title = "") => ({
  id: crypto.randomUUID(), created_at: new Date().toISOString(), deleted_at: null,
  title, status: "a_fazer", priority: null, assignee: null, due_on: null, due_time: null,
  project_id: null, parent_id: null, icon: null, tags: [], notes: "",
});

function taskSheet(task) {
  const base = task || newTask();
  openSheet({
    title: task ? t("Tarefa") : t("Nova tarefa"),
    fields: [
      field("title", t("Tarefa"), el("input", { type: "text", value: base.title, autocomplete: "off", enterKeyHint: "done" })),
      el("div", { class: "pair" },
        field("status", t("Status"), select(OPTIONS.task_status, base.status)),
        field("priority", t("Prioridade"), select(OPTIONS.priority, base.priority, t("Sem prioridade")))),
      el("div", { class: "pair" },
        field("due_on", t("Prazo"), el("input", { type: "date", value: base.due_on || "" })),
        field("due_time", t("Hora"), el("input", { type: "time", value: base.due_time || "" }))),
      el("div", { class: "pair" },
        field("assignee", t("Responsável"), select(OPTIONS.assignee, base.assignee, t("Ninguém"))),
        field("project_id", t("Projeto"), select(projectOptions(), base.project_id, t("Sem projeto")))),
      field("notes", t("Anotações"), el("textarea", { value: base.notes || "" })),
    ],
    onSave: async (v) => {
      if (!v.title.trim()) return t("Dê um nome à tarefa.");
      const record = { ...base, title: v.title.trim(), status: v.status, priority: v.priority || null,
        assignee: v.assignee || null, due_on: v.due_on || null, due_time: v.due_time || null,
        project_id: v.project_id || null, notes: v.notes };
      await save("tarefas", record, task ? "update" : "create");
      return null;
    },
    onDelete: task && (() => save("tarefas", task, "delete")),
  });
}

function transactionSheet(item) {
  const base = item || {
    id: crypto.randomUUID(), created_at: new Date().toISOString(), deleted_at: null,
    description: "", kind: "despesa", status: "pendente", amount_cents: 0,
    due_on: state.month === today().slice(0, 7) ? today() : `${state.month}-01`,
    category: null, project_id: null, tags: [], notes: "", recurrence: null, series_id: null,
    source: "manual", external_id: null, icon: null,
  };
  const known = new Set(OPTIONS.category.map((o) => o[0]));
  const extra = [...new Set(state.data.lancamentos.map((t) => t.category).filter((c) => c && !known.has(c)))];
  const categories = [...OPTIONS.category, ...extra.map((c) => [c, c])];
  const amount = base.amount_cents ? (base.amount_cents / 100).toFixed(2).replace(".", lang === "en" ? "." : ",") : "";
  openSheet({
    title: item ? t("Lançamento") : t("Novo lançamento"),
    fields: [
      field("description", t("Descrição"), el("input", { type: "text", value: base.description, autocomplete: "off" })),
      el("div", { class: "pair" },
        field("kind", t("Tipo"), select(OPTIONS.kind, base.kind)),
        field("amount", t("Valor (R$)"), el("input", { type: "text", inputMode: "decimal", value: amount, placeholder: t("0,00"), autocomplete: "off" }))),
      el("div", { class: "pair" },
        field("status", t("Status"), select(OPTIONS.pay_status, base.status)),
        field("due_on", t("Data"), el("input", { type: "date", value: base.due_on || "" }))),
      el("div", { class: "pair" },
        field("category", t("Categoria"), select(categories, base.category, t("Sem categoria"))),
        field("project_id", t("Projeto"), select(projectOptions(), base.project_id, t("Sem projeto")))),
      field("notes", t("Anotações"), el("textarea", { value: base.notes || "" })),
    ],
    onSave: async (v) => {
      if (!v.description.trim()) return t("Descreva o lançamento.");
      const cents = parseMoney(v.amount);
      if (cents == null) return t("Informe o valor.");
      const record = { ...base, description: v.description.trim(), kind: v.kind, amount_cents: cents,
        status: v.status, due_on: v.due_on || null, category: v.category || null,
        project_id: v.project_id || null, notes: v.notes };
      await save("lancamentos", record, item ? "update" : "create");
      return null;
    },
    onDelete: item && (() => save("lancamentos", item, "delete")),
  });
}

const PRIORITY_ORDER = { alta: 0, media: 1, baixa: 2 };
const byDue = (a, b) =>
  (a.due_on || "9999").localeCompare(b.due_on || "9999") ||
  (PRIORITY_ORDER[a.priority] ?? 3) - (PRIORITY_ORDER[b.priority] ?? 3) ||
  a.title.localeCompare(b.title, locale);

function taskRow(task) {
  const done = task.status === "concluida";
  const late = !done && task.due_on && task.due_on < today();
  return el("li", {}, el("div", { class: `row has-lead${done ? " done" : ""}` },
    el("button", { class: "check", type: "button", icon: "check", "aria-pressed": String(done),
      "aria-label": done ? t("Reabrir tarefa") : t("Concluir tarefa"),
      onclick: () => save("tarefas", { ...task, status: done ? "a_fazer" : "concluida" }, "update") }),
    el("button", { class: "row-body", type: "button", onclick: () => taskSheet(task) },
      el("span", { class: "row-title" }, task.title || t("Sem título")),
      el("span", { class: "row-meta" },
        task.due_on && el("span", { class: late ? "late" : "" }, shortDate(task.due_on), task.due_time ? ` ${task.due_time}` : ""),
        task.status === "em_andamento" && tag("task_status", task.status),
        task.priority === "alta" && tag("priority", task.priority),
        projectName(task.project_id) && el("span", {}, projectName(task.project_id)),
        task.assignee && el("span", {}, label("assignee", task.assignee)[1])))));
}

function transactionRow(item) {
  const paid = item.status === "pago";
  const late = !paid && item.due_on && item.due_on < today();
  return el("li", {}, el("div", { class: "row has-lead" },
    el("button", { class: "check square", type: "button", icon: "check", "aria-pressed": String(paid),
      "aria-label": paid ? t("Marcar como pendente") : t("Marcar como pago"),
      onclick: () => save("lancamentos", { ...item, status: paid ? "pendente" : "pago" }, "update") }),
    el("button", { class: "row-body", type: "button", onclick: () => transactionSheet(item) },
      el("span", { class: "row-title" }, item.description || t("Sem descrição")),
      el("span", { class: "row-meta" },
        item.due_on && el("span", { class: late ? "late" : "" }, shortDate(item.due_on)),
        !paid && el("span", {}, late ? t("Atrasado") : t("Pendente")),
        item.category && el("span", {}, label("category", item.category)[1]),
        projectName(item.project_id) && el("span", {}, projectName(item.project_id)))),
    el("span", { class: `row-end amount ${item.kind}` }, `${item.kind === "despesa" ? "−" : "+"}${brl(item.amount_cents)}`)));
}

/** Um cartão de linhas com o rótulo em cima. Sem linhas e sem `empty`, some. */
function group(title, rows, { count = false, late = false, empty = null } = {}) {
  if (!rows.length && !empty) return null;
  return [
    title && el("h2", { class: `label${late ? " late" : ""}` }, title, count && rows.length ? el("span", { class: "count" }, rows.length) : null),
    rows.length ? el("ul", { class: "group" }, rows) : el("p", { class: "empty" }, empty),
  ];
}

const emptyBox = (title, text) => el("div", { class: "empty" }, el("strong", {}, title), text);
const linkRow = (href, icon, title, meta, end) => el("li", {}, el("a", { class: `row${icon ? " has-lead" : ""}`, href },
  icon && el("span", { class: "tile", icon }),
  el("span", { class: "row-body" }, el("span", { class: "row-title" }, title), meta && el("span", { class: "row-meta" }, meta)),
  end && el("span", { class: "row-end" }, end),
  el("span", { class: "chev", icon: "next" })));

function monthTotals(month) {
  const totals = { recebido: 0, a_receber: 0, pago: 0, a_pagar: 0 };
  for (const t of state.data.lancamentos) {
    if (!t.due_on || !t.due_on.startsWith(month)) continue;
    const key = t.kind === "receita" ? (t.status === "pago" ? "recebido" : "a_receber") : (t.status === "pago" ? "pago" : "a_pagar");
    totals[key] += t.amount_cents || 0;
  }
  return totals;
}

function figures(month) {
  const sums = monthTotals(month);
  const result = sums.recebido - sums.pago;
  const forecast = result + sums.a_receber - sums.a_pagar;
  return el("dl", { class: "figures" },
    el("div", {}, el("dt", {}, t("Recebido")), el("dd", {}, brl(sums.recebido)), el("dd", {}, el("small", {}, t`A receber ${brl(sums.a_receber)}`))),
    el("div", {}, el("dt", {}, t("Despesas pagas")), el("dd", {}, brl(sums.pago)), el("dd", {}, el("small", {}, t`A pagar ${brl(sums.a_pagar)}`))),
    el("div", { class: "wide" }, el("dt", {}, t("Resultado do mês até agora")),
      el("dd", { class: result < 0 ? "neg" : "pos" }, brl(result)),
      el("dd", {}, el("small", {}, t`Previsto com os pendentes: ${brl(forecast)}`))));
}

// -- Markdown: respostas das IAs e notas -------------------------------------------

const INLINE = /(`[^`\n]+`)|(\*\*[^*\n]+\*\*)|(\[\[[^\]\n]+\]\])|(\[[^\]\n]+\]\(https?:\/\/[^)\s]+\))|(\*[^*\s][^*\n]*\*)/g;

function inline(text) {
  const parts = [];
  let last = 0;
  for (const found of text.matchAll(INLINE)) {
    if (found.index > last) parts.push(text.slice(last, found.index));
    const piece = found[0];
    if (found[1]) parts.push(el("code", {}, piece.slice(1, -1)));
    else if (found[2]) parts.push(el("strong", {}, piece.slice(2, -2)));
    else if (found[3]) parts.push(el("span", { class: "wiki" }, piece.slice(2, -2).split("|").pop()));
    else if (found[4]) {
      const [, name, href] = piece.match(/^\[([^\]]+)\]\((.+)\)$/);
      parts.push(el("a", { href, target: "_blank", rel: "noopener noreferrer" }, name));
    } else parts.push(el("em", {}, piece.slice(1, -1)));
    last = found.index + piece.length;
  }
  if (last < text.length) parts.push(text.slice(last));
  return parts;
}

function markdown(text) {
  const out = el("div", { class: "md" });
  const lines = String(text || "").replace(/\r/g, "").split("\n");
  let paragraph = [];
  const flush = () => {
    if (paragraph.length) out.append(el("p", {}, inline(paragraph.join("\n"))));
    paragraph = [];
  };
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    if (/^\s*```/.test(line)) {
      flush();
      const code = [];
      for (i++; i < lines.length && !/^\s*```/.test(lines[i]); i++) code.push(lines[i]);
      out.append(el("pre", {}, el("code", {}, code.join("\n"))));
    } else if (/^\s*\|.*\|\s*$/.test(line)) {
      flush();
      const table = [line];
      while (i + 1 < lines.length && /^\s*\|.*\|\s*$/.test(lines[i + 1])) table.push(lines[++i]);
      out.append(el("pre", {}, el("code", {}, table.join("\n"))));
    } else if (/^#{1,6}\s/.test(line)) {
      flush();
      const level = Math.min(line.match(/^#+/)[0].length, 3);
      out.append(el(`h${level}`, {}, inline(line.replace(/^#+\s+/, ""))));
    } else if (/^\s*([-*_])\s*\1\s*\1[-*_\s]*$/.test(line)) {
      flush();
      out.append(el("hr"));
    } else if (/^\s*>/.test(line)) {
      flush();
      const quote = [line.replace(/^\s*>\s?/, "")];
      while (i + 1 < lines.length && /^\s*>/.test(lines[i + 1])) quote.push(lines[++i].replace(/^\s*>\s?/, ""));
      out.append(el("blockquote", {}, inline(quote.join("\n"))));
    } else if (/^\s*([-*+]|\d+[.)])\s+/.test(line)) {
      flush();
      const ordered = /^\s*\d/.test(line);
      const list = el(ordered ? "ol" : "ul");
      for (; i < lines.length && /^\s*([-*+]|\d+[.)])\s+/.test(lines[i]); i++) {
        const item = lines[i].replace(/^\s*([-*+]|\d+[.)])\s+/, "");
        const box = item.match(/^\[([ xX])\]\s+(.*)$/);
        list.append(box
          ? el("li", { class: `box${box[1] === " " ? "" : " checked"}` }, el("span", {}, inline(box[2])))
          : el("li", {}, inline(item)));
      }
      i--;
      out.append(list);
    } else if (!line.trim()) flush();
    else paragraph.push(line);
  }
  flush();
  return out;
}

// -- telas -------------------------------------------------------------------------

const monthName = (month) =>
  new Intl.DateTimeFormat(locale, { month: "long", year: "numeric" }).format(parseDate(`${month}-01`));

function shiftMonth(month, delta) {
  const date = parseDate(`${month}-01`);
  date.setMonth(date.getMonth() + delta);
  return isoDate(date).slice(0, 7);
}

const screens = {
  inicio() {
    const open = state.data.tarefas.filter((t) => t.status !== "concluida");
    const late = open.filter((t) => t.due_on && t.due_on < today()).length;
    const now = open.filter((t) => t.due_on === today()).length;
    const incoming = monthTotals(today().slice(0, 7)).a_receber;
    const hour = new Date().getHours();
    return {
      body: [el("div", { class: "hello" },
        el("img", { src: "/_m/icons/icon-192.png", alt: "" }),
        el("h1", {}, hour < 5 ? t("Boa noite") : hour < 12 ? t("Bom dia") : hour < 18 ? t("Boa tarde") : t("Boa noite")),
        el("div", { class: "hello-chips" },
          late ? el("a", { href: "#tarefas", class: "late" }, el("strong", {}, late), late === 1 ? t(" atrasada") : t(" atrasadas")) : null,
          el("a", { href: "#tarefas" }, el("strong", {}, now), t(" para hoje")),
          incoming ? el("a", { href: "#financeiro" }, el("strong", {}, brl(incoming)), t(" a receber")) : null))],
    };
  },

  tarefas() {
    const done = state.taskView === "concluidas";
    const tasks = state.data.tarefas.filter((t) => (t.status === "concluida") === done);
    const chips = el("div", { class: "chips", role: "group", "aria-label": t("Quais tarefas") },
      [["abertas", t("Abertas")], ["concluidas", t("Concluídas")]].map(([id, text]) =>
        el("button", { type: "button", "aria-pressed": String(state.taskView === id),
          onclick: () => { state.taskView = id; render(); } }, text)));
    let groups;
    if (done) {
      const recent = tasks.sort((a, b) => (b.updated_at || "").localeCompare(a.updated_at || "")).slice(0, 60);
      groups = recent.length ? group("", recent.map(taskRow)) : emptyBox(t("Nenhuma tarefa concluída"), t("O que você concluir aparece aqui."));
    } else if (!tasks.length) {
      groups = emptyBox(t("Nenhuma tarefa em aberto"), t("Escreva na caixa abaixo para adicionar uma."));
    } else {
      tasks.sort(byDue);
      const week = isoDate(new Date(Date.now() + 7 * 86400000));
      const pick = (test) => tasks.filter(test).map(taskRow);
      groups = [
        group(t("Atrasadas"), pick((t) => t.due_on && t.due_on < today()), { late: true, count: true }),
        group(t("Hoje"), pick((t) => t.due_on === today()), { count: true }),
        group(t("Próximos 7 dias"), pick((t) => t.due_on > today() && t.due_on <= week), { count: true }),
        group(t("Depois"), pick((t) => t.due_on > week), { count: true }),
        group(t("Sem prazo"), pick((t) => !t.due_on), { count: true }),
      ];
    }
    return {
      heading: t("Tarefas"),
      body: [chips, groups],
      composer: { placeholder: t("Adicionar uma tarefa…"), icon: "plus", onSend: async (text) => {
        state.taskView = "abertas";
        await save("tarefas", newTask(text), "create");
      } },
    };
  },

  financeiro() {
    const items = state.data.lancamentos
      .filter((t) => t.due_on && t.due_on.startsWith(state.month))
      .sort((a, b) => a.due_on.localeCompare(b.due_on) || a.description.localeCompare(b.description, locale));
    const undated = state.data.lancamentos.filter((t) => !t.due_on);
    const step = (delta) => () => { state.month = shiftMonth(state.month, delta); render(); };
    return {
      heading: t("Financeiro"),
      body: [
        el("div", { class: "month" },
          el("button", { class: "orb small", type: "button", icon: "back", "aria-label": t("Mês anterior"), onclick: step(-1) }),
          el("strong", {}, monthName(state.month)),
          el("button", { class: "orb small", type: "button", icon: "next", "aria-label": t("Próximo mês"), onclick: step(1) })),
        figures(state.month),
        group(t("Lançamentos"), items.map(transactionRow), { count: true, empty: t("Nenhum lançamento neste mês.") }),
        group(t("Sem data"), undated.map(transactionRow)),
      ],
      cta: { text: t("Novo lançamento"), onclick: () => transactionSheet() },
    };
  },

  projetos() {
    const order = { ativo: 0, proposta: 1, pausado: 2, concluido: 3 };
    const projects = [...state.data.projetos].sort((a, b) =>
      (order[a.status] ?? 4) - (order[b.status] ?? 4) || a.name.localeCompare(b.name, locale));
    const rows = projects.map((p) => {
      const open = state.data.tarefas.filter((t) => t.project_id === p.id && t.status !== "concluida").length;
      return linkRow(`#projeto/${p.id}`, "folder", p.name || t("Sem nome"),
        [tag("project_status", p.status), p.client && el("span", {}, p.client), open ? el("span", {}, open === 1 ? t`${open} tarefa` : t`${open} tarefas`) : null]);
    });
    return { heading: t("Projetos"), back: "#inicio", body: rows.length ? el("ul", { class: "group" }, rows) : emptyBox(t("Nenhum projeto"), t("Os projetos do app do PC aparecem aqui.")) };
  },

  projeto(id) {
    const project = state.data.projetos.find((p) => p.id === id);
    if (!project) return { title: t("Projeto"), back: "#projetos", body: emptyBox(t("Projeto não encontrado"), t("Ele pode ter sido apagado.")) };
    const family = new Set([id]);
    for (let grew = true; grew;) {
      grew = false;
      for (const p of state.data.projetos) if (family.has(p.parent_id) && !family.has(p.id)) { family.add(p.id); grew = true; }
    }
    const entries = state.data.lancamentos.filter((t) => family.has(t.project_id));
    const sum = (test) => entries.filter(test).reduce((total, t) => total + (t.amount_cents || 0), 0);
    const tasks = state.data.tarefas.filter((t) => family.has(t.project_id) && t.status !== "concluida").sort(byDue);
    const children = state.data.projetos.filter((p) => p.parent_id === id);
    return {
      heading: project.name || t("Projeto"), back: "#projetos",
      body: [
        el("p", { class: "row-meta" }, tag("project_status", project.status), project.client && el("span", {}, project.client)),
        el("h2", { class: "label" }, t("Dinheiro")),
        el("dl", { class: "figures" },
          el("div", {}, el("dt", {}, t("Contratado")), el("dd", {}, brl(project.contract_value_cents))),
          el("div", {}, el("dt", {}, t("Recebido")), el("dd", {}, brl(sum((t) => t.kind === "receita" && t.status === "pago"))),
            el("dd", {}, el("small", {}, t`A receber ${brl(sum((t) => t.kind === "receita" && t.status === "pendente"))}`)))),
        group(t("Subprojetos"), children.map((p) => linkRow(`#projeto/${p.id}`, "folder", p.name, tag("project_status", p.status)))),
        group(t("Tarefas abertas"), tasks.map(taskRow), { count: true, empty: t("Nenhuma tarefa aberta.") }),
        group(t("Lançamentos"), entries.sort((a, b) => (b.due_on || "").localeCompare(a.due_on || "")).map(transactionRow)),
        project.notes && [el("h2", { class: "label" }, t("Anotações")), markdown(project.notes)],
      ],
    };
  },

  metas() {
    const rows = [...state.data.metas].sort((a, b) => (a.target_on || "9999").localeCompare(b.target_on || "9999")).map((g) =>
      el("li", {}, el("div", { class: "row" }, el("span", { class: "row-body" },
        el("span", { class: "row-title" }, g.name || t("Sem nome")),
        el("span", { class: "row-meta" }, tag("goal_status", g.status), g.target_on && el("span", {}, shortDate(g.target_on)),
          g.amount_cents ? el("span", {}, brl(g.amount_cents)) : null),
        g.progress != null && el("progress", { max: 100, value: g.progress, "aria-label": t`Progresso: ${g.progress}%` })),
      g.progress != null && el("span", { class: "row-end" }, `${g.progress}%`))));
    return { heading: t("Metas"), back: "#inicio", body: rows.length ? el("ul", { class: "group" }, rows) : emptyBox(t("Nenhuma meta"), t("As metas do app do PC aparecem aqui.")) };
  },

  reunioes() {
    const row = (m) => el("li", {}, el("div", { class: "row" }, el("span", { class: "row-body" },
      el("span", { class: "row-title" }, m.title || t("Sem título")),
      el("span", { class: "row-meta" }, m.day && el("span", {}, shortDate(m.day), m.time ? ` ${m.time}` : ""),
        tag("meeting_status", m.status), projectName(m.project_id) && el("span", {}, projectName(m.project_id)),
        /^https:\/\//.test(m.link || "") && el("a", { href: m.link, target: "_blank", rel: "noopener" }, t("Abrir sala"))))));
    const all = [...state.data.reunioes];
    const next = all.filter((m) => m.day && m.day >= today()).sort((a, b) => a.day.localeCompare(b.day) || (a.time || "").localeCompare(b.time || ""));
    const past = all.filter((m) => !m.day || m.day < today()).sort((a, b) => (b.day || "").localeCompare(a.day || "")).slice(0, 30);
    return { heading: t("Reuniões"), back: "#inicio", body: [
      group(t("Próximas"), next.map(row), { empty: t("Nenhuma reunião marcada.") }),
      group(t("Passadas"), past.map(row)),
    ] };
  },

  contatos() {
    const rows = [...state.data.contatos].sort((a, b) => a.name.localeCompare(b.name, locale)).map((c) =>
      el("li", {}, el("div", { class: "row" }, el("span", { class: "row-body" },
        el("span", { class: "row-title" }, c.name || c.email || t("Sem nome")),
        el("span", { class: "row-meta" }, c.role && el("span", {}, c.role), c.company && el("span", {}, c.company),
          c.phone && el("a", { href: `tel:${c.phone.replace(/[^0-9+]/g, "")}` }, c.phone),
          c.email && el("a", { href: `mailto:${c.email}` }, c.email))))));
    return { heading: t("Contatos"), back: "#inicio", body: rows.length ? el("ul", { class: "group" }, rows) : emptyBox(t("Nenhum contato"), t("Os contatos do app do PC aparecem aqui.")) };
  },

  ia(id) {
    const ai = state.ai;
    if (!ai.status) loadAiStatus();
    const asking = ai.asking;
    const here = asking && (asking.chat || "") === id;
    const off = ai.status && !ai.status.ready;
    const composer = {
      key: id ? `ia/${id}` : "ia",
      multiline: true,
      placeholder: t("Pergunte ou peça…"),
      disabled: Boolean(asking) || Boolean(off),
      onSend: (text) => { ask(id || null, text); },
    };
    const banner = off && el("p", { class: "banner", role: "status" }, server(ai.status.reason) || t("O chat na nuvem não está ligado."));
    const pending = here && [
      el("div", { class: "msg user" }, asking.text),
      el("div", { class: "msg working", role: "status" }, el("span", { class: "dots" }, el("i"), el("i"), el("i")), t("Pode levar um minuto")),
    ];

    if (id) {
      const chat = ai.open[id];
      if (!chat) loadAiChat(id);
      return {
        title: chat?.title || t("Conversa"),
        back: "#ia",
        toBottom: true,
        body: [banner, !chat ? el("p", { class: "hint" }, t("Carregando…"))
          : chat.failed ? emptyBox(t("Não abri a conversa"), chat.failed)
          : el("div", { class: "thread", "aria-live": "polite" },
            chat.messages.map((m) => m.role === "user"
              ? el("div", { class: "msg user" }, m.text)
              : el("div", { class: "msg" }, markdown(server(m.text)))),
            pending)],
        composer,
      };
    }

    if (!ai.chats) loadAiChats();
    const rows = Array.isArray(ai.chats)
      ? ai.chats.map((c) => linkRow(`#ia/${c.id}`, "chat", c.title || t("Sem título"), el("span", {}, ago(c.updated_at))))
      : [];
    return {
      heading: t("IA"),
      body: [
        banner,
        el("p", { class: "hint" }, t("Gemini na nuvem, com o PC desligado. Lê tarefas, finanças, projetos, metas, reuniões e contatos, e lê e escreve notas.")),
        here && el("div", { class: "thread" }, pending),
        ai.chats?.failed ? emptyBox(t("Não abri as conversas"), ai.chats.failed)
          : group(t("Conversas"), rows, { empty: ai.chats ? t("Nenhuma conversa ainda.") : t("Carregando…") }),
      ],
      composer,
    };
  },

  configuracoes() {
    const languages = [["pt", "pt-BR", "Português"], ["en", "en", "English"]].map(([code, tongue, name]) =>
      el("li", {}, el("label", { class: "row choice" },
        el("span", { class: "row-body" }, el("span", { class: "row-title", lang: tongue }, name)),
        el("input", { type: "radio", name: "idioma", value: code, checked: lang === code, onchange: () => setLang(code) }))));
    const link = (href, icon, title, note) => el("li", {}, el("a", { class: "row", href },
      el("span", { icon, class: "ico" }),
      el("span", { class: "row-body" }, el("span", { class: "row-title" }, title), el("span", { class: "row-meta" }, note)),
      el("span", { icon: "next", class: "ico" })));
    return { heading: t("Configurações"), back: "#inicio", body: [
      group(t("Idioma"), languages),
      group(t("Este aparelho"), [
        link("/_m/avisos.html", "bell", t("Avisos neste aparelho"), t("Quais chegam e a que horas")),
        link("/_m/widget.html", "grid", t("Widget na tela inicial"), t("O dia sem abrir o app, no iPhone")),
      ]),
      group(t("Conta"), [link("#aparelhos", "phone", t("Aparelhos conectados"), t("Ver e desconectar"))]),
    ] };
  },

  aparelhos() {
    const list = el("ul", { class: "group" }, el("li", {}, el("div", { class: "row" }, t("Carregando…"))));
    const fill = async () => {
      try {
        const devices = await api("/api/v1/devices");
        list.replaceChildren(...devices.map((d) => el("li", {}, el("div", { class: "row" },
          el("span", { class: "row-body" },
            el("span", { class: "row-title" }, d.name, d.current ? t(" (este)") : ""),
            el("span", { class: "row-meta" }, d.last_seen_at ? t`Visto em ${dateTime.format(new Date(d.last_seen_at))}` : t("Nunca usado"))),
          !d.current && el("button", { class: "text-btn danger", type: "button", onclick: async () => {
            if (!confirm(t`Desconectar "${d.name}"? Ele perde o acesso na hora.`)) return;
            try { await api(`/api/v1/devices/${d.id}/revoke`, { method: "POST" }); fill(); } catch (error) { toast(error.message); }
          } }, t("Desconectar"))))));
      } catch (error) {
        list.replaceChildren(el("li", {}, el("div", { class: "row" }, error.message)));
      }
    };
    fill();
    const synced = state.loadedAt ? dateTime.format(new Date(state.loadedAt)) : t("nunca");
    return { heading: t("Aparelhos"), back: "#configuracoes", body: [list,
      el("p", { class: "hint" }, t`Para conectar outro aparelho, gere um código no app do PC, em Integrações → Ambientes. Dados atualizados em ${synced}.`),
      el("div", { class: "danger-zone" }, el("button", { class: "text-btn danger", type: "button", onclick: async () => {
        if (!confirm(t("Desconectar este aparelho? Para voltar, gere um código novo no PC."))) return;
        try {
          const me = await api("/api/v1/me");
          await api(`/api/v1/devices/${me.id}/revoke`, { method: "POST" });
        } catch { /* sem internet: sai só daqui */ }
        signOut();
      } }, t("Desconectar este aparelho")))] };
  },
};

// -- casca: topo, rodapé, menu ----------------------------------------------------------

// Na entrada, antes de haver Configurações: o nome do outro idioma, escrito nele mesmo.
const langButton = () => el("button", { class: "lang", type: "button", lang: lang === "en" ? "pt-BR" : "en",
  onclick: () => setLang(lang === "en" ? "pt" : "en") },
  el("span", { icon: "globe", class: "ico" }), el("span", {}, lang === "en" ? "Português" : "English"));

function openDrawer() {
  closeOverlay();
  const item = (href, icon, text) => el("a", { href }, el("span", { icon, class: "ico" }), el("span", {}, text));
  const drawer = el("nav", { class: "drawer", "aria-label": t("Menu") },
    el("div", { class: "drawer-head" },
      el("img", { src: "/_m/icons/icon-192.png", alt: "" }),
      el("strong", {}, "Tzolkin"),
      el("button", { class: "orb small", type: "button", icon: "close", "aria-label": t("Fechar menu"), onclick: closeOverlay })),
    el("div", { class: "drawer-body" },
      el("p", { class: "label" }, t("Gestão")),
      item("#metas", "target", t("Metas")),
      item("#reunioes", "calendar", t("Reuniões")),
      item("#contatos", "people", t("Contatos")),
      el("p", { class: "label" }, t("Este aparelho")),
      item("#configuracoes", "gear", t("Configurações"))));
  // Crédito de autoria e o código desta versão: a licença pede os dois (NOTICE).
  drawer.querySelector(".drawer-body").append(el("a", { href: SOURCE, target: "_blank", rel: "noopener", class: "credit", title: t("Código-fonte desta versão") },
    el("img", { src: "/_m/icons/icon-192.png", alt: "", width: "22", height: "22" }), "Tzolkin"));
  drawer.addEventListener("click", (event) => { if (event.target.closest("a")) closeOverlay(); });
  document.documentElement.classList.add("locked");
  document.body.append(el("div", { class: "backdrop", onclick: closeOverlay }), drawer);
}

function composer(spec, key) {
  const name = spec.key || key;
  const input = el(spec.multiline ? "textarea" : "input", {
    rows: spec.multiline ? 1 : null, type: spec.multiline ? null : (spec.search ? "search" : "text"),
    placeholder: spec.placeholder, value: drafts[name] || "", disabled: spec.disabled,
    "aria-label": spec.placeholder, autocomplete: "off", enterKeyHint: spec.search ? "search" : (spec.multiline ? "enter" : "send"),
  });
  const grow = () => {
    if (!spec.multiline) return;
    input.style.height = "auto";
    input.style.height = `${Math.min(input.scrollHeight, 132)}px`;
  };
  const button = spec.search ? null : el("button", {
    class: `orb${spec.icon === "stop" ? "" : " light"}`, type: "submit", icon: spec.icon || "up", disabled: spec.disabled,
    "aria-label": spec.icon === "stop" ? t("Parar") : spec.icon === "plus" ? t("Adicionar") : t("Enviar"),
  });
  const form = el("form", { class: "composer", novalidate: true },
    spec.lead && el("span", { class: "composer-lead", icon: spec.lead }), input, button);
  input.addEventListener("input", () => { drafts[name] = input.value; grow(); spec.onInput?.(); });
  let busy = false;
  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    if (busy || spec.disabled) return;
    if (spec.onPress) { busy = true; try { await spec.onPress(); } catch (error) { toast(error.message); } busy = false; return; }
    const text = input.value.trim();
    if (!text) return;
    busy = true;
    if (button) button.disabled = true;
    if (!spec.search) { drafts[name] = ""; input.value = ""; grow(); }
    try {
      await spec.onSend(text);
    } catch (error) {
      if (!spec.search && !drafts[name]) { drafts[name] = text; input.value = text; grow(); }
      toast(error.message);
    }
    busy = false;
    if (button) button.disabled = false;
  });
  setTimeout(grow);
  return form;
}

function loginScreen() {
  const error = el("p", { class: "error", role: "alert", id: "erro" });
  const button = el("button", { class: "cta", type: "submit" }, t("Conectar"));
  const guess = /iPhone/.test(navigator.userAgent) ? "iPhone" : /iPad/.test(navigator.userAgent) ? "iPad" : /Android/.test(navigator.userAgent) ? t("Celular Android") : t("Navegador");
  const form = el("form", { class: "login", novalidate: true },
    el("img", { src: "/_m/icons/icon-192.png", alt: "" }),
    el("h1", {}, "Tzolkin Gestão"),
    el("p", {}, t("No app do PC, abra Integrações → Ambientes e toque em Conectar aparelho. Digite aqui o código que aparecer.")),
    el("label", { class: "field code" }, el("span", {}, t("Código")),
      el("input", { name: "code", type: "text", autocomplete: "one-time-code", autocapitalize: "characters", spellcheck: false, maxLength: 9, placeholder: "ABCD-2345", "aria-describedby": "erro" })),
    el("label", { class: "field" }, el("span", {}, t("Nome deste aparelho")), el("input", { name: "name", type: "text", value: guess, maxLength: 60 })),
    button, error, langButton());
  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    const values = Object.fromEntries(new FormData(form));
    if (values.code.replace(/[^a-z0-9]/gi, "").length < 8) { error.textContent = t("O código tem 8 letras e números."); return; }
    button.disabled = true;
    error.textContent = "";
    try {
      const response = await fetch("/api/v1/pair/claim", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(values) });
      const body = await response.json().catch(() => ({}));
      if (!response.ok) throw new Error(server(body.detail) || t`Erro ${response.status}.`);
      localStorage.setItem(TOKEN, body.token);
      state.token = body.token;
      location.hash = "#inicio";
      load();
      checkPc(); // com o PC ligado, já abre o app completo
    } catch (problem) {
      error.textContent = problem instanceof TypeError ? t("Sem conexão com o servidor.") : problem.message;
    } finally {
      button.disabled = false;
    }
  });
  return form;
}

const TABS = [["inicio", "home", t("Início")], ["tarefas", "tasks", t("Tarefas")], ["ia", "chat", t("IA")], ["financeiro", "wallet", t("Financeiro")], ["projetos", "folder", t("Projetos")]];
const TAB_OF = { projeto: "projetos" };

function route() {
  // Um aviso aberto com o PC desligado chega pelo endereço do app completo:
  // cai na seção daqui que mais se parece.
  const path = location.pathname;
  const fromPath = path === "/ia" || path.startsWith("/ia/") ? "ia"
    : { "/financeiro": "financeiro", "/c/lancamentos": "financeiro" }[path]
      || (/^\/c\/(tarefas|reunioes|projetos|metas|contatos)$/.exec(path) || [])[1] || "inicio";
  const [name, ...rest] = (location.hash.slice(1) || fromPath).split("/");
  return screens[name] ? { name, arg: rest.join("/") } : { name: fromPath, arg: "" };
}

function render() {
  const root = document.getElementById("app");
  if (!state.token) { document.body.classList.remove("has-composer"); root.replaceChildren(loginScreen()); return; }
  if (!state.data) {
    root.replaceChildren(el("main", {}, el("div", { class: "hello" },
      el("img", { src: "/_m/icons/icon-192.png", alt: "" }),
      el("p", { class: "hint" }, state.loading ? t("Carregando…") : t("Sem conexão. Abra de novo quando tiver internet.")))));
    return;
  }
  const { name, arg } = route();
  const view = screens[name](arg);
  const typing = document.activeElement?.closest?.(".composer") ? document.activeElement : null;
  const caret = typing ? [typing.selectionStart, typing.selectionEnd] : null;
  const scroll = window.scrollY;
  const tab = TAB_OF[name] || name;

  const left = view.back
    ? (view.backAction
      ? el("button", { class: "orb", type: "button", icon: "back", "aria-label": t("Voltar"), onclick: view.backAction })
      : el("a", { class: "orb", href: view.back, icon: "back", "aria-label": t("Voltar") }))
    : el("button", { class: "orb", type: "button", icon: "menu", "aria-label": t("Menu"), onclick: openDrawer });
  const right = view.action || el("button", { class: `orb${state.loading ? " spin" : ""}`, type: "button", icon: "refresh", "aria-label": t("Atualizar"),
    onclick: () => { if (!state.ai.asking) state.ai = emptyAi(); load(); checkPc(); } });
  const bottom = view.composer ? composer(view.composer, name)
    : view.cta ? el("button", { class: "cta", type: "button", icon: "plus", onclick: view.cta.onclick }, view.cta.text) : null;

  document.body.classList.toggle("has-composer", Boolean(bottom));
  const parts = [
    el("header", { class: "bar" }, left, view.title ? el("h1", { class: "bar-title" }, view.title) : el("span", { class: "bar-space" }), right),
    el("main", {},
      state.offline && el("p", { class: "banner", role: "status" }, t("Sem conexão. Mostrando os dados da última vez que abriu.")),
      !state.offline && state.pcOnline === false && !view.toBottom && pcBanner(),
      state.pcOnline && el("button", { class: "cta", type: "button", onclick: openFullApp }, t("O computador voltou: abrir o app completo")),
      view.heading && el("h1", { class: "title" }, view.heading),
      view.body),
    el("div", { class: "dock" }, bottom,
      el("nav", { class: "nav", "aria-label": t("Seções") },
        el("div", { class: "nav-pill" }, TABS.map(([id, icon, text]) =>
          el("a", { href: `#${id}`, icon, "aria-label": text, "aria-current": tab === id ? "page" : null }))),
        el("button", { class: `orb pc-dot${state.pcOnline ? " on" : ""}`, type: "button", icon: "laptop",
          "aria-label": state.pcOnline ? t("Abrir o app completo") : state.wake.ready ? t("Ligar o computador") : t("Computador desligado"),
          onclick: pcButton }))),
  ];
  root.replaceChildren(...parts.filter(Boolean));
  if (typing) {
    const again = root.querySelector(".composer textarea, .composer input");
    if (again && !again.disabled) { again.focus(); try { again.setSelectionRange(...caret); } catch { /* campo de busca */ } }
  }
  // Mesma tela redesenhada (um registro mudou): mantém a rolagem. Tela nova: topo.
  // A conversa fica no fim, onde está a última mensagem.
  window.scrollTo(0, view.toBottom ? document.documentElement.scrollHeight : render.last === location.hash ? scroll : 0);
  render.last = location.hash;
}

function onRoute() {
  closeOverlay();
  render();
}

window.addEventListener("hashchange", onRoute);
document.addEventListener("visibilitychange", () => {
  if (document.visibilityState !== "visible" || !state.token) return;
  checkPc();
  if (!document.querySelector(".sheet, .drawer") && !document.activeElement?.closest?.(".composer")) load();
});
window.addEventListener("online", () => state.token && load());
document.addEventListener("keydown", (event) => { if (event.key === "Escape") closeOverlay(); });
setInterval(checkPc, 30000);

// O iPhone não encolhe a página quando o teclado abre: mede a área visível e
// avisa o CSS, para a folha e a caixa de escrever ficarem acima do teclado.
function fitViewport() {
  const view = window.visualViewport;
  const keyboard = Math.max(0, window.innerHeight - view.height - view.offsetTop);
  const open = keyboard > 60;
  const style = document.documentElement.style;
  style.setProperty("--kb", `${open ? Math.round(keyboard) : 0}px`);
  style.setProperty("--vvh", `${Math.round(view.height)}px`);
  document.documentElement.classList.toggle("kb-open", open);
}
if (window.visualViewport) {
  window.visualViewport.addEventListener("resize", fitViewport);
  window.visualViewport.addEventListener("scroll", fitViewport);
  fitViewport();
}

readCache();
onRoute();
if (state.token) {
  // O aparelho pareado antes do túnel só tem o token guardado aqui: troca pelo
  // cookie que as páginas do app do PC usam, e só então pergunta pelo computador.
  api("/api/v1/session", { method: "POST" }).catch(() => {}).then(checkPc);
  load();
}
