// Liga, testa e desliga os avisos (Web Push) neste aparelho. A inscrição é do
// navegador; a nuvem só guarda o endereço e as chaves dela (push.rs).

import { server, t } from "./idioma.js";

const stateBox = document.getElementById("state");
const actions = document.getElementById("actions");

function show(text, tone = "") {
  stateBox.textContent = text;
  stateBox.className = `avisos-state ${tone}`.trim();
}

function setActions(...items) {
  actions.replaceChildren(...items);
}

function button(text, onclick, main = false) {
  const node = document.createElement("button");
  node.type = "button";
  node.textContent = text;
  if (main) node.className = "main";
  node.addEventListener("click", async () => {
    node.disabled = true;
    try {
      await onclick();
    } catch (error) {
      show(error.message || t("Não deu certo. Tente de novo."), "bad");
    } finally {
      node.disabled = false;
    }
  });
  return node;
}

function link(text, href) {
  const node = document.createElement("a");
  node.href = href;
  node.textContent = text;
  return node;
}

async function api(path, body) {
  let response;
  try {
    response = await fetch(path, {
      method: body === undefined ? "GET" : "POST",
      headers: body === undefined ? {} : { "Content-Type": "application/json" },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
  } catch (error) {
    throw new Error(t("Sem conexão com a nuvem."));
  }
  if (response.status === 401) throw Object.assign(new Error(t("Este aparelho ainda não está conectado ao Gestão.")), { signedOut: true });
  const data = await response.json().catch(() => ({}));
  if (!response.ok) throw new Error(server(data.detail) || t("A nuvem recusou o pedido."));
  return data;
}

function keyBytes(text) {
  const padded = (text + "=".repeat((4 - (text.length % 4)) % 4)).replace(/-/g, "+").replace(/_/g, "/");
  return Uint8Array.from(atob(padded), (char) => char.charCodeAt(0));
}

const isApple = /iPhone|iPad|iPod/.test(navigator.userAgent) || (navigator.platform === "MacIntel" && navigator.maxTouchPoints > 1);
const installed = window.matchMedia("(display-mode: standalone)").matches || navigator.standalone === true;
const supported = "serviceWorker" in navigator && "PushManager" in window && "Notification" in window;

async function registration() {
  await navigator.serviceWorker.register("/sw.js", { scope: "/" });
  return navigator.serviceWorker.ready;
}

async function turnOn() {
  const permission = await Notification.requestPermission();
  if (permission !== "granted") return refresh();
  const { key } = await api("/api/v1/push/status");
  const worker = await registration();
  let subscription = await worker.pushManager.getSubscription();
  // Inscrição feita com outra chave do servidor não serve mais: refaz.
  if (subscription && !sameKey(subscription, key)) {
    await subscription.unsubscribe();
    subscription = null;
  }
  subscription ||= await worker.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: keyBytes(key) });
  await api("/api/v1/push/subscribe", subscription.toJSON());
  await refresh();
}

function sameKey(subscription, key) {
  const current = subscription.options && subscription.options.applicationServerKey;
  if (!current) return true;
  const mine = keyBytes(key);
  const theirs = new Uint8Array(current);
  return mine.length === theirs.length && mine.every((byte, i) => byte === theirs[i]);
}

async function turnOff() {
  const worker = await registration();
  const subscription = await worker.pushManager.getSubscription();
  if (subscription) {
    await api("/api/v1/push/unsubscribe", { endpoint: subscription.endpoint });
    await subscription.unsubscribe();
  }
  await refresh();
}

async function sendTest() {
  const result = await api("/api/v1/push/test", {});
  if (result.delivered > 0) show(t("Teste enviado. Ele deve aparecer em alguns segundos.\nSe o app estiver aberto na tela, olhe a central de notificações."), "good");
  else if (result.gone > 0) {
    show(t("A inscrição deste aparelho tinha vencido. Ligue os avisos de novo."), "bad");
    setActions(button(t("Ligar avisos"), turnOn, true));
  } else show(t("O serviço de avisos recusou o teste. Tente de novo em um minuto."), "bad");
}

async function refresh() {
  if (!supported) {
    if (isApple && !installed) {
      show(t("No iPhone, os avisos só funcionam com o Gestão instalado na tela inicial.\n\n1. Abra {0} no Safari.\n2. Toque em Compartilhar e em \"Adicionar à Tela de Início\".\n3. Abra o Gestão pelo ícone novo e volte a esta página.", location.host));
    } else if (isApple) {
      show(t("Este iPhone não oferece avisos para apps da tela inicial. É preciso o iOS 16.4 ou mais novo."), "bad");
    } else {
      show(t("Este navegador não recebe avisos."), "bad");
    }
    return setActions();
  }
  if (Notification.permission === "denied") {
    show(t("Os avisos do Gestão estão bloqueados neste aparelho.\nNo iPhone: Ajustes → Notificações → Gestão → Permitir Notificações."), "bad");
    return setActions(button(t("Conferir de novo"), refresh));
  }
  let status;
  try {
    status = await api("/api/v1/push/status");
  } catch (error) {
    show(error.message, "bad");
    return setActions(error.signedOut ? link(t("Conectar este aparelho"), "/") : button(t("Tentar de novo"), refresh));
  }
  const worker = await navigator.serviceWorker.getRegistration("/");
  const subscription = worker ? await worker.pushManager.getSubscription() : null;
  const on = Notification.permission === "granted" && subscription && sameKey(subscription, status.key);
  if (on) {
    // A nuvem pode ter perdido a inscrição (banco restaurado): manda de novo, sem perguntar nada.
    if (!status.subscribed) await api("/api/v1/push/subscribe", subscription.toJSON());
    show(t("Avisos ligados neste aparelho."), "good");
    return setActions(button(t("Mandar um aviso de teste"), sendTest, true), button(t("Desligar neste aparelho"), turnOff));
  }
  show(t("Os avisos estão desligados neste aparelho."));
  setActions(button(t("Ligar avisos"), turnOn, true));
}

// -- o que chega: os ajustes valem para todos os aparelhos (push.rs) ----------------

const settingsForm = document.getElementById("settings");
const savedBox = document.getElementById("saved");
const savedHint = savedBox.textContent;
const PAIRS = { digest: "digest_hour", meetings: "meeting_lead", tasks: "task_lead", evening: "evening_hour" };

function fillSettings(values) {
  for (const [name, value] of Object.entries(values)) {
    const field = settingsForm.elements[name];
    if (!field) continue;
    if (field.type === "checkbox") field.checked = Boolean(value);
    else field.value = String(value);
  }
  for (const [toggle, select] of Object.entries(PAIRS)) settingsForm.elements[select].disabled = !settingsForm.elements[toggle].checked;
}

function readSettings() {
  const values = {};
  for (const field of settingsForm.elements) {
    if (!field.name) continue;
    values[field.name] = field.type === "checkbox" ? field.checked : Number(field.value);
  }
  return values;
}

let lastSaved = null;
async function saveSettings() {
  const wanted = readSettings();
  fillSettings(wanted);
  try {
    lastSaved = await api("/api/v1/push/settings", wanted);
    savedBox.textContent = t("Salvo.");
    savedBox.className = "hint good";
    setTimeout(() => { savedBox.textContent = savedHint; savedBox.className = "hint"; }, 2500);
  } catch (error) {
    if (lastSaved) fillSettings(lastSaved);
    savedBox.textContent = t`Não salvou: ${error.message}`;
    savedBox.className = "hint bad";
  }
}

async function loadSettings() {
  try {
    lastSaved = await api("/api/v1/push/settings");
    fillSettings(lastSaved);
    settingsForm.hidden = false;
  } catch (error) {
    settingsForm.hidden = true; // aparelho não conectado: o aviso de cima já diz
  }
}

settingsForm.addEventListener("change", saveSettings);
settingsForm.addEventListener("submit", (event) => event.preventDefault());
loadSettings();

refresh().catch((error) => show(error.message || t("Não deu para conferir os avisos."), "bad"));
