// Traduz os avisos do celular dentro do service worker (routes.rs). O servidor
// escreve em português (push.rs); aqui só mudam as frases dele. O nome da tarefa
// ou da reunião fica como a pessoa escreveu.

const reais = (text) => text.replace(/[.,]/g, (mark) => (mark === "." ? "," : "."));
const many = (n, one, more) => `${n} ${n === "1" ? one : more}`;

const COUNTS = [
  [/(\d+) tarefas? para hoje/g, (_, n) => many(n, "task for today", "tasks for today")],
  [/(\d+) tarefas? atrasadas?/g, (_, n) => many(n, "overdue task", "overdue tasks")],
  [/ e (\d+) atrasadas?/g, (_, n) => ` and ${n} overdue`],
  [/(\d+) contas? a pagar/g, (_, n) => many(n, "bill to pay", "bills to pay")],
  [/(\d+) recebimentos? previstos?/g, (_, n) => many(n, "expected payment", "expected payments")],
  [/(\d+) recebimentos?/g, (_, n) => many(n, "incoming payment", "incoming payments")],
  [/(\d+) tarefas?/g, (_, n) => many(n, "task", "tasks")],
  [/R\$ ([\d.,]+)/g, (_, value) => `R$ ${reais(value)}`],
];
const counts = (text) => COUNTS.reduce((all, [from, to]) => all.replace(from, to), text);

const LINES = [
  [/^Prazo agora$/, () => "Due now"],
  [/^Tarefa em (\d+) min$/, (_, n) => `Task in ${n} min`],
  [/^Tarefa atrasou$/, () => "Task overdue"],
  [/^Era para (\d\d:\d\d) · ([^]*)$/, (_, time, title) => `Was due at ${time} · ${title}`],
  [/^Vence hoje$/, () => "Due today"],
  [/^(\d+) tarefas vencem hoje$/, (_, n) => `${n} tasks due today`],
  [/^Uma tarefa atrasou$/, () => "A task is overdue"],
  [/^(\d+) tarefas atrasaram$/, (_, n) => `${n} tasks are overdue`],
  [/^Reunião agora$/, () => "Meeting now"],
  [/^Reunião em (\d+) min$/, (_, n) => `Meeting in ${n} min`],
  [/^Reunião ([^]*)$/, (_, title) => `Meeting ${title}`],
  [/^Hoje, (\d\d\/\d\d)$/, (_, day) => `Today, ${day}`],
  [/^Fim do dia · amanhã é (\d\d\/\d\d)$/, (_, day) => `End of day · tomorrow is ${day}`],
  [/^Ficou aberto: (\d+ tarefas?)$/, (_, what) => `Still open: ${counts(what)}`],
  [/^Amanhã: (\d+ [^]*)$/, (_, what) => `Tomorrow: ${counts(what)}`],
  [/^Amanhã (\d\d:\d\d )?· ([^]*)$/, (_, time, title) => `Tomorrow ${time || ""}· ${title}`],
  [/^e mais (\d+) reuniões$/, (_, n) => `and ${n} more meetings`],
  [/^e mais (\d+)$/, (_, n) => `and ${n} more`],
  [/^\d+ (tarefas?|contas?|recebimentos?) (para hoje|atrasadas?|a pagar|previstos?)( e \d+ atrasadas?)?(: R\$ [\d.,]+)?$/, (all) => counts(all)],
  [/^Os avisos estão ligados neste aparelho\.$/, () => "Notifications are on for this device."],
];

/** Um título ou um corpo de aviso, linha por linha. */
self.avisoEmIngles = (text) => String(text || "").split("\n").map((line) => {
  const found = LINES.find(([from]) => from.test(line));
  return found ? line.replace(...found) : line;
}).join("\n");
