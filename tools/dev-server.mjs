// Servidor de desenvolvimento: faz o papel da nuvem sem MySQL. Entrega o site
// (web/) em /_m, uma API com dados inventados na memória e o túnel até um app do
// PC que se ligue a ele. Serve para mexer nas telas sem tocar na nuvem de verdade.
//
//   node tools/dev-server.mjs [porta]     código de pareamento: TEST-2345

import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { extname, join, normalize } from "node:path";
import { fileURLToPath } from "node:url";

const WEB = fileURLToPath(new URL("../web/", import.meta.url));
const PORT = Number(process.argv[2] || 8431);
const TOKEN = "tzg_dev";
const TYPES = { ".html": "text/html", ".css": "text/css", ".js": "text/javascript", ".png": "image/png", ".webmanifest": "application/manifest+json" };
const HEADERS = {
  "Cache-Control": "no-cache",
  "Content-Security-Policy": "default-src 'self'; img-src 'self' data:; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
  "X-Content-Type-Options": "nosniff",
  "Referrer-Policy": "no-referrer",
};

const day = (offset) => new Date(Date.now() + offset * 86400000).toLocaleDateString("sv-SE");
const stamp = "2026-12-01T12:00:00.000000+00:00";
let next = 0;
const row = (fields) => ({ id: `00000000-0000-4000-8000-${String(++next).padStart(12, "0")}`, created_at: stamp, updated_at: stamp, deleted_at: null, ...fields });

const projetos = [
  row({ name: "Site Clínica Aurora", client: "Clínica Aurora", status: "ativo", contract_value_cents: 480000, started_on: day(-40), notes: "Entrega em duas fases.\nFase 2 depende do conteúdo do cliente.", color: "blue", icon: null, tags: [], folder: null, folders: [], parent_id: null }),
  row({ name: "Automação de propostas", client: "Interno", status: "proposta", contract_value_cents: 0, started_on: null, notes: "", color: "purple", icon: null, tags: [], folder: null, folders: [], parent_id: null }),
  row({ name: "Loja Verde Vivo", client: "Verde Vivo", status: "pausado", contract_value_cents: 920000, started_on: day(-120), notes: "", color: "green", icon: null, tags: [], folder: null, folders: [], parent_id: null }),
];
projetos.push(row({ name: "Aurora: blog", client: "Clínica Aurora", status: "ativo", contract_value_cents: 120000, started_on: day(-5), notes: "", color: "blue", icon: null, tags: [], folder: null, folders: [], parent_id: projetos[0].id }));
const [aurora, , verde] = projetos;

const task = (title, fields = {}) => row({ title, status: "a_fazer", priority: null, assignee: null, due_on: null, due_time: null, project_id: null, parent_id: null, icon: null, tags: [], notes: "", ...fields });
const tarefas = [
  task("Enviar proposta revisada", { due_on: day(-2), priority: "alta", project_id: aurora.id, assignee: "eu" }),
  task("Cobrar segunda parcela", { due_on: day(-1), project_id: verde.id }),
  task("Publicar página de serviços", { due_on: day(0), due_time: "15:00", status: "em_andamento", project_id: aurora.id }),
  task("Responder contador", { due_on: day(0) }),
  task("Revisar textos do blog com um título bem comprido para ver como a linha quebra no celular", { due_on: day(3), assignee: "equipe", project_id: projetos[3].id }),
  task("Renovar domínio", { due_on: day(20), priority: "baixa" }),
  task("Ideia: calculadora de orçamento"),
  task("Configurar DNS", { status: "concluida", due_on: day(-6), project_id: aurora.id }),
];

const money = (description, kind, amount_cents, due_on, fields = {}) => row({ description, kind, status: "pendente", amount_cents, due_on, category: null, project_id: null, tags: [], notes: "", recurrence: null, series_id: null, source: "manual", external_id: null, icon: null, ...fields });
const lancamentos = [
  money("Aurora: entrada", "receita", 240000, day(-12), { status: "pago", category: "projeto", project_id: aurora.id }),
  money("Aurora: parcela final", "receita", 240000, day(6), { category: "projeto", project_id: aurora.id }),
  money("Verde Vivo: parcela 2", "receita", 306667, day(-1), { category: "projeto", project_id: verde.id }),
  money("Servidor", "despesa", 18990, day(-8), { status: "pago", category: "infraestrutura", recurrence: "mensal" }),
  money("Contador", "despesa", 35000, day(4), { category: "contabilidade" }),
  money("Assinatura de IA", "despesa", 110000, day(2), { category: "ferramentas" }),
  money("DAS", "despesa", 7590, day(-3), { category: "impostos" }),
];

const metas = [
  row({ name: "Faturar 5 mil por mês", area: "dinheiro", status: "em_andamento", progress: 48, target_on: day(60), icon: null, amount_cents: 500000, notes: "", kind: "", category: null }),
  row({ name: "Correr 5 km", area: "saude", status: "nao_iniciada", progress: 0, target_on: null, icon: null, amount_cents: 0, notes: "", kind: "", category: null }),
];
const reunioes = [
  row({ title: "Alinhamento Aurora", day: day(1), time: "10:30", status: "agendada", project_id: aurora.id, attendees: "", link: "https://meet.google.com/abc-defg-hij", notes_url: "", icon: null, tags: [], notes: "", source: "manual", external_id: null, call_id: null, people: [], recording_url: "", transcript_url: "" }),
  row({ title: "Kickoff Verde Vivo", day: day(-30), time: "14:00", status: "realizada", project_id: verde.id, attendees: "", link: "", notes_url: "", icon: null, tags: [], notes: "", source: "manual", external_id: null, call_id: null, people: [], recording_url: "", transcript_url: "" }),
];
const contatos = [
  row({ name: "Marina Prado", role: "Sócia", company: "Clínica Aurora", email: "marina@example.com", phone: "+55 11 90000-0001", icon: null, project_id: null, tags: [], notes: "", source: "manual", external_id: null, parent_id: null, project_ids: [aurora.id], google_seen: null }),
  row({ name: "Caio Lima", role: "", company: "Verde Vivo", email: "", phone: "", icon: null, project_id: null, tags: [], notes: "", source: "manual", external_id: null, parent_id: null, project_ids: [], google_seen: null }),
];

const data = { tarefas, lancamentos, projetos, metas, reunioes, contatos };
const devices = [
  { id: "d-pc", name: "PC", created_at: stamp, last_seen_at: new Date().toISOString(), revoked: false },
  { id: "d-dev", name: "Navegador de teste", created_at: stamp, last_seen_at: null, revoked: false },
  { id: "d-old", name: "iPad antigo", created_at: stamp, last_seen_at: stamp, revoked: false },
];

// Um Gemini de mentira: as mesmas rotas do ai.rs, com resposta pronta.
const pushSettings = { digest: true, digest_hour: 8, meetings: true, meeting_lead: 15, evening: true, evening_hour: 18, ai: true };
const chats = [];
const chatView = (c) => ({ id: c.id, title: c.title, updated_at: c.updated_at });
async function answer(chat, text) {
  await new Promise((done) => setTimeout(done, 2500));
  const reply = { id: chat.messages.length + 2, role: "model", text: `Resposta de teste para **${text}**.\n\n- ${tarefas.length} tarefas\n- ${projetos.length} projetos` };
  chat.messages.push({ id: chat.messages.length + 1, role: "user", text }, reply);
  chat.updated_at = new Date().toISOString();
  return { id: chat.id, answer: reply };
}
async function ai(req, res, path) {
  if (path === "/api/v1/ai/status") return json(res, 200, { ready: true, reason: null, model: "gemini-teste" });
  if (path === "/api/v1/ai/chats" && req.method === "GET") return json(res, 200, [...chats].reverse().map(chatView));
  if (path === "/api/v1/ai/chats") {
    const { text } = await readBody(req);
    const chat = { id: `c${chats.length + 1}`, title: text.slice(0, 80), messages: [] };
    chats.push(chat);
    return json(res, 200, await answer(chat, text));
  }
  const match = path.match(/^\/api\/v1\/ai\/chats\/([^/]+)(\/messages)?$/);
  const chat = match && chats.find((c) => c.id === match[1]);
  if (!chat) return json(res, 404, { detail: "Conversa não encontrada." });
  if (match[2]) return json(res, 200, await answer(chat, (await readBody(req)).text));
  return json(res, 200, { ...chatView(chat), messages: chat.messages });
}

// O túnel: o mesmo protocolo do servidor de verdade (relay.rs e proxy.rs). Um
// app do PC de verdade pode se ligar aqui com o token HOST_TOKEN e aparecer no
// navegador pelo endereço deste servidor, como aparece no celular pela nuvem.
const HOST_TOKEN = "tzg_dev_pc";
const relay = { queue: [], waiting: new Map(), seen: 0, wake: null, next: 0 };
const pcOnline = () => Date.now() - relay.seen < 45000;

const json = (res, status, body, extra = {}) => { res.writeHead(status, { "Content-Type": "application/json", ...extra }); res.end(JSON.stringify(body)); };
const readBytes = async (req) => { const chunks = []; for await (const chunk of req) chunks.push(chunk); return Buffer.concat(chunks); };
const readBody = async (req) => { const bytes = await readBytes(req); return bytes.length ? JSON.parse(bytes.toString()) : {}; };
const cookieOf = (req, name) => (req.headers.cookie || "").split(";").map((pair) => pair.trim().split("=")).find(([key]) => key === name)?.[1];
const tokenOf = (req) => (req.headers.authorization || "").replace("Bearer ", "") || cookieOf(req, "tzg") || "";
const sessionCookie = (value, age) => ({ "Set-Cookie": `tzg=${value}; Path=/; Max-Age=${age}; HttpOnly; SameSite=Lax` });
const paired = (req) => tokenOf(req) === TOKEN && devices.some((d) => d.id === "d-dev" && !d.revoked);
const shell = async (res) => { res.writeHead(200, { ...HEADERS, "Cache-Control": "no-store", "Content-Type": "text/html" }); res.end(await readFile(join(WEB, "index.html"))); };

async function api(req, res, path) {
  if (path === "/api/v1/pair/claim" && req.method === "POST") {
    const { code = "" } = await readBody(req);
    if (code.replace(/[^a-z0-9]/gi, "").toUpperCase() !== "TEST2345") return json(res, 422, { detail: "Código errado, já usado ou vencido." });
    return json(res, 200, { token: TOKEN, device: { id: "d-dev", name: "Navegador de teste" } }, sessionCookie(TOKEN, 3600));
  }
  if (path === "/api/v1/session/end") return json(res, 200, { ok: true }, sessionCookie("", 0));

  if (tokenOf(req) === HOST_TOKEN) {
    if (path === "/api/v1/relay/next") {
      relay.seen = Date.now();
      if (!relay.queue.length) await new Promise((wake) => { relay.wake = wake; setTimeout(wake, 25000); });
      relay.seen = Date.now();
      return json(res, 200, { jobs: relay.queue.splice(0) });
    }
    const part = path.match(/^\/api\/v1\/relay\/part\/([^/]+)$/);
    if (part && req.method === "POST") {
      const done = new URL(req.url, "http://x").searchParams.get("done") === "1";
      const data = await readBytes(req);
      const entry = relay.waiting.get(part[1]);
      if (!entry || entry.res.destroyed) { relay.waiting.delete(part[1]); return json(res, 200, { delivered: false }); }
      if (req.headers["x-relay-head"]) {
        const head = JSON.parse(Buffer.from(req.headers["x-relay-head"], "base64").toString());
        const out = {};
        for (const [name, value] of head.headers) {
          const key = name.toLowerCase();
          if (["content-length", "transfer-encoding", "connection", "content-encoding", "server", "date"].includes(key)) continue;
          out[key] = key in out ? [].concat(out[key], value) : value;
        }
        if (entry.path.startsWith("/static/v") && head.status === 200) out["cache-control"] = "private, max-age=31536000, immutable";
        clearTimeout(entry.timer);
        entry.res.writeHead(head.status, out);
      }
      if (data.length) entry.res.write(data);
      if (done) { entry.res.end(); relay.waiting.delete(part[1]); }
      return json(res, 200, { delivered: true });
    }
    return json(res, 404, { detail: "Não encontrado." });
  }

  if (path === "/api/v1/widget") return req.headers.authorization !== "Bearer tzw_chave_de_teste" ? json(res, 401, { detail: "Chave do widget inválida ou desligada." }) : json(res, 200, { script: 2, day: new Date(Date.now() - 3 * 3600e3).toISOString().slice(0, 10), label: "16/12", updated: "09:40",
    tasks: { today: 3, late: 2, items: [{ id: "t1", title: "Fechar proposta da Aurora", late: false }, { id: "t2", title: "Revisar contrato", late: true }, { id: "t3", title: "Enviar nota fiscal", late: true }] },
    meetings: [{ id: "m1", time: "00:05", title: "Daily" }, { id: "m2", time: "23:58", title: "Kickoff Aurora" }],
    money: { pay_today: { count: 1, text: "R$ 1.500,00" }, pay_week: { count: 3, text: "R$ 4.200,00" }, receive_week: { count: 2, text: "R$ 9.000,00" } } });
  if (!paired(req)) return json(res, 401, { detail: "Token inválido ou revogado." });
  // Avisos (push.rs): uma chave pública P-256 qualquer e uma inscrição de mentira.
  if (path === "/api/v1/push/status") return json(res, 200, { key: "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4", subscribed: 0 });
  if (path === "/api/v1/push/subscribe" || path === "/api/v1/push/unsubscribe") return json(res, 200, { ok: true });
  if (path === "/api/v1/widget/key") return json(res, 200, { key: "tzw_chave_de_teste", name: "Widget · teste" });
  if (path === "/api/v1/push/settings") {
    if (req.method === "POST") Object.assign(pushSettings, JSON.parse((await readBytes(req)).toString() || "{}"));
    return json(res, 200, pushSettings);
  }
  if (path === "/api/v1/push/test") return json(res, 200, { delivered: 1, gone: 0, failed: 0 });
  if (path === "/api/v1/session") return json(res, 200, { ok: true }, sessionCookie(TOKEN, 3600));
  if (path === "/api/v1/me") return json(res, 200, { id: "d-dev", name: "Navegador de teste" });
  if (path === "/api/v1/pc/status") return json(res, 200, { online: pcOnline() });
  if (path === "/api/v1/devices") return json(res, 200, devices.filter((d) => !d.revoked).map((d) => ({ ...d, current: d.id === "d-dev" })));
  const revoke = path.match(/^\/api\/v1\/devices\/([^/]+)\/revoke$/);
  if (revoke && req.method === "POST") {
    const device = devices.find((d) => d.id === revoke[1] && !d.revoked);
    if (!device) return json(res, 404, { detail: "Aparelho não encontrado." });
    device.revoked = true;
    return json(res, 200, { ok: true });
  }
  if (path === "/api/v1/sync/push" && req.method === "POST") {
    const result = { applied: 0, stale: [], errors: [] };
    for (const change of (await readBody(req)).changes) {
      const list = data[change.entity];
      if (!list) { result.errors.push({ entity: change.entity, entity_id: change.entity_id, message: "Coleção desconhecida." }); continue; }
      const at = list.findIndex((r) => r.id === change.entity_id);
      if (at >= 0) list[at] = change.payload; else list.push(change.payload);
      result.applied += 1;
    }
    return json(res, 200, result);
  }
  if (path.startsWith("/api/v1/ai/")) return ai(req, res, path);
  const list = path.match(/^\/api\/v1\/c\/([a-z]+)$/);
  if (list && data[list[1]]) return json(res, 200, data[list[1]].filter((r) => !r.deleted_at));
  return json(res, 404, { detail: "Não encontrado." });
}

// Todo endereço que não é da nuvem: vira um pedido ao PC, ou a página da nuvem.
async function tunnel(req, res) {
  const mode = req.headers["sec-fetch-mode"];
  const page = req.method === "GET" && (mode === "navigate" || (!mode && (req.headers.accept || "").includes("text/html")));
  if (!paired(req)) return page ? shell(res) : json(res, 401, { detail: "Falta o token do aparelho." });
  if (!pcOnline()) return page ? shell(res) : json(res, 503, { detail: "O computador não está conectado. Abra o Tzolkin Gestão no PC." });
  const stays = (name) => ["host", "authorization", "cookie", "content-length", "connection", "accept-encoding", "origin", "referer"].includes(name) || name.startsWith("sec-");
  const headers = Object.entries(req.headers).filter(([name]) => !stays(name)).map(([name, value]) => [name, String(value)]);
  const cookies = (req.headers.cookie || "").split(";").map((pair) => pair.trim()).filter((pair) => pair && !pair.startsWith("tzg="));
  if (cookies.length) headers.push(["cookie", cookies.join("; ")]);
  const body = await readBytes(req);
  const id = `r${++relay.next}`;
  const timer = setTimeout(() => { relay.waiting.delete(id); json(res, 504, { detail: "O computador demorou a responder." }); }, 60000);
  relay.waiting.set(id, { res, timer, path: req.url });
  relay.queue.push({ id, method: req.method, path: req.url, headers, body: body.toString("base64"), from: "Navegador de teste" });
  relay.wake?.();
}

createServer(async (req, res) => {
  const path = new URL(req.url, "http://x").pathname;
  try {
    if (path.startsWith("/api/v1/")) return await api(req, res, path);
    if (path === "/sw.js") { res.writeHead(200, { "Content-Type": "text/javascript", "Cache-Control": "no-store" }); return res.end("self.addEventListener('activate', () => self.registration.unregister());"); }
    if (path.startsWith("/_m/")) {
      const file = normalize(join(WEB, path.slice(4) || "index.html"));
      if (!file.startsWith(WEB) || !TYPES[extname(file)]) return json(res, 404, { detail: "Não encontrado." });
      const body = await readFile(file).catch(() => null);
      if (!body) return json(res, 404, { detail: "Não encontrado." });
      res.writeHead(200, { ...HEADERS, "Content-Type": TYPES[extname(file)] });
      return res.end(body);
    }
    return await tunnel(req, res);
  } catch (error) {
    if (!res.headersSent) json(res, 500, { detail: String(error) });
  }
}).listen(PORT, "127.0.0.1", () => console.log(`Site de desenvolvimento em http://127.0.0.1:${PORT} (código TEST-2345; PC: token ${HOST_TOKEN})`));
