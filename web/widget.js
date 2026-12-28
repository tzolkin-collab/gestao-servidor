// Gera a chave do widget deste aparelho e entrega o script do Scriptable já
// com ela dentro (widget-scriptable.js). A chave só aparece aqui, uma vez.

import { lang, t } from "./idioma.js";

const stateBox = document.getElementById("state");
const copyButton = document.getElementById("copy");
const codeBox = document.getElementById("code");

function show(text, tone = "") {
  stateBox.textContent = text;
  stateBox.className = `avisos-state ${tone}`.trim();
}

async function build() {
  let made;
  try {
    made = await fetch("/api/v1/widget/key", { method: "POST" });
  } catch (error) {
    throw new Error(t("Sem conexão com a nuvem."));
  }
  if (made.status === 401) throw new Error(t("Este aparelho ainda não está conectado ao Gestão. Entre pelo app e volte aqui."));
  if (!made.ok) throw new Error(t("A nuvem não gerou a chave. Tente de novo."));
  const { key } = await made.json();
  const template = await fetch("/_m/widget-scriptable.js", { cache: "no-store" });
  if (!template.ok) throw new Error(t("Não deu para baixar o script. Tente de novo."));
  const script = (await template.text()).replace("__URL__", location.origin).replace("__CHAVE__", key).replace("__IDIOMA__", lang);
  return script;
}

async function copy() {
  copyButton.disabled = true;
  show(t("Gerando a chave…"));
  // O Safari só deixa copiar dentro do toque: a promessa vai direto para a área
  // de transferência e o texto chega quando a chave estiver pronta.
  const script = build();
  let copied = false;
  try {
    if (window.ClipboardItem && navigator.clipboard && navigator.clipboard.write) {
      const blob = script.then((text) => new Blob([text], { type: "text/plain" }));
      await navigator.clipboard.write([new ClipboardItem({ "text/plain": blob })]);
      copied = true;
    }
  } catch (error) {
    copied = false;
  }
  try {
    const text = await script;
    if (!copied) {
      try {
        await navigator.clipboard.writeText(text);
        copied = true;
      } catch (error) {
        copied = false;
      }
    }
    codeBox.value = text;
    codeBox.hidden = false;
    if (copied) {
      show(t("Script copiado. Agora abra o Scriptable, toque em + e cole."), "good");
    } else {
      show(t("O script está aqui embaixo. Toque nele, escolha Selecionar Tudo e Copiar."));
      codeBox.focus();
      codeBox.select();
    }
    copyButton.textContent = t("Gerar e copiar de novo");
  } catch (error) {
    show(error.message || t("Não deu certo. Tente de novo."), "bad");
  } finally {
    copyButton.disabled = false;
  }
}

copyButton.addEventListener("click", copy);
