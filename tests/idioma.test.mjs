// O inglês do site do celular: todo texto tem tradução e todo aviso do push.rs é reconhecido.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import en from "../web/en.js";

const read = (path) => readFileSync(new URL(`../${path}`, import.meta.url), "utf8");
globalThis.self = globalThis;
new Function(read("web/aviso-idioma.js"))();
const say = globalThis.avisoEmIngles;

test("todo t(...) das telas tem inglês", () => {
  for (const file of ["web/app.js", "web/avisos.js", "web/widget.js"]) {
    const code = read(file);
    const plain = [...code.matchAll(/\bt\(("(?:[^"\\]|\\.)*")/g)].map((m) => JSON.parse(m[1]));
    const filled = [...code.matchAll(/\bt`([^`]*)`/g)].map((m) => {
      let i = 0;
      return m[1].replace(/\$\{(?:[^{}]|\{[^{}]*\})*\}/g, () => `{${i++}}`);
    });
    for (const key of [...plain, ...filled]) assert.ok(en[key], `${file}: ${key}`);
  }
});

test("o texto fixo das páginas tem inglês", () => {
  const same = new Set(["+", "Scriptable", "Gestão", "Parameter", "Tzolkin Gestão", "."]);
  for (const file of ["web/avisos.html", "web/widget.html"]) {
    const body = read(file).replace(/^[^]*<body>/, "").replace(/<noscript>[^]*$/, "");
    const texts = body.split(/<[^>]*>/).map((text) => text.trim()).filter((text) => text && !same.has(text) && /\p{L}/u.test(text));
    const labels = [...body.matchAll(/aria-label="([^"]*)"/g)].map((m) => m[1]);
    for (const key of [...texts, ...labels]) assert.ok(en[key], `${file}: ${key}`);
  }
});

test("a tradução guarda os mesmos pedaços", () => {
  const marks = (text) => [...text.matchAll(/\{\d\}/g)].map(String).sort().join();
  for (const [pt, text] of Object.entries(en)) assert.equal(marks(text), marks(pt), pt);
});

test("os avisos saem em inglês e o nome da tarefa fica como está", () => {
  const cases = {
    "Prazo agora": "Due now",
    "Tarefa em 30 min": "Task in 30 min",
    "Era para 15:00 · Mandar 2 tarefas": "Was due at 15:00 · Mandar 2 tarefas",
    "• 3 tarefas para hoje\ne mais 2": "• 3 tarefas para hoje\nand 2 more",
    "15:00 · Reunião agora": "15:00 · Reunião agora",
    "1 tarefa para hoje e 2 atrasadas\n1 conta a pagar: R$ 1.500,00\n2 recebimentos previstos: R$ 90,00\n09:00 · Daily\ne mais 4 reuniões":
      "1 task for today and 2 overdue\n1 bill to pay: R$ 1,500.00\n2 expected payments: R$ 90.00\n09:00 · Daily\nand 4 more meetings",
    "Fim do dia · amanhã é 18/12": "End of day · tomorrow is 18/12",
    "Ficou aberto: 4 tarefas\nAmanhã: 2 tarefas, 1 conta a pagar (R$ 1.500,00), 1 recebimento (R$ 5,00)\nAmanhã 09:00 · Daily":
      "Still open: 4 tasks\nTomorrow: 2 tasks, 1 bill to pay (R$ 1,500.00), 1 incoming payment (R$ 5.00)\nTomorrow 09:00 · Daily",
  };
  for (const [pt, text] of Object.entries(cases)) assert.equal(say(pt), text);
});

test("toda frase fixa do push.rs é reconhecida", () => {
  const code = read("crates/server/src/push.rs").split("#[cfg(test)]")[0];
  const from = code.indexOf("/// Uma tarefa com hora chegando");
  const found = [...code.slice(from).matchAll(/title: "([^"]+)"|"([^"\n]+)"\.into\(\)/g)].map((m) => m[1] || m[2]);
  const titles = found.filter((text) => /^[A-ZÀ-Ý]/.test(text) && !/[.]$/.test(text) && text !== "Tzolkin Gestão");
  assert.ok(titles.length >= 5, String(titles));
  for (const title of titles) assert.notEqual(say(title), title, title);
});

test("nenhum trecho das telas dá o nome t a outra coisa e chama a tradução dentro", () => {
  for (const file of ["web/app.js", "web/avisos.js", "web/widget.js"]) {
    for (const line of read(file).split("\n")) {
      assert.doesNotMatch(line, /\b(const|let|var) t =|function \w*\([^)]*\bt\b[^)]*\)/, `${file}: ${line.trim()}`);
      const arrow = line.match(/\(t\) => (?!.*=>)(.*)/);
      if (arrow) assert.doesNotMatch(arrow[1].split(/\)[,;.]/)[0], /\bt(\("|`)/, `${file}: ${line.trim()}`);
    }
  }
});

test("o idioma mora em Configurações, não solto no menu", () => {
  const code = read("web/app.js");
  const menu = code.slice(code.indexOf("function openDrawer()"), code.indexOf("function openDrawer()") + 1800);
  assert.match(menu, /#configuracoes/);
  assert.doesNotMatch(menu, /langButton|setLang/);
  assert.match(code.slice(code.indexOf("  configuracoes() {"), code.indexOf("  aparelhos() {")), /setLang\(code\)/);
});
