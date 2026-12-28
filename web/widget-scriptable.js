// Tzolkin Gestão: widget da tela inicial, para o app Scriptable (iPhone e iPad).
// Tamanhos: pequeno, médio, grande e os três da tela de bloqueio.
// A chave abaixo só lê o resumo do dia. Para desligar: Gestão → Aparelhos.

const URL_BASE = "__URL__";
const CHAVE = "__CHAVE__";
const VERSAO = 2;
const INGLES = "__IDIOMA__" === "en";
const t = (pt, en) => (INGLES ? en : pt);

// Parâmetro do widget (segure o widget → Editar Widget → Parameter):
//   vazio        resumo do dia
//   tarefas      só tarefas
//   reunioes     só reuniões
//   financeiro   só dinheiro
const PEDIDO = String(args.widgetParameter || "").trim().toLowerCase();
const MODO = { tasks: "tarefas", meetings: "reunioes", finance: "financeiro" }[PEDIDO] || PEDIDO;

// Claro e escuro acompanham o aparelho.
const par = (claro, escuro) => Color.dynamic(new Color(claro), new Color(escuro));
const COR = {
  fundo: par("#ffffff", "#0d0d0d"),
  cartao: par("#eef0f4", "#1c1d21"),
  texto: par("#111214", "#f2f2f2"),
  suave: par("#6b6f76", "#9a9ca3"),
  linha: par("#dfe2e7", "#2a2c31"),
  azul: par("#2f6fd0", "#6aa8f0"),
  verde: par("#1f8f55", "#5fc98b"),
  vermelho: par("#d0453a", "#f07a6a"),
};

const arquivos = FileManager.local();
const guardado = arquivos.joinPath(arquivos.documentsDirectory(), "tzolkin-gestao-widget.json");

async function carregar() {
  try {
    const pedido = new Request(URL_BASE + "/api/v1/widget");
    pedido.headers = { Authorization: "Bearer " + CHAVE };
    pedido.timeoutInterval = 15;
    const dados = await pedido.loadJSON();
    if (!dados || !dados.tasks) {
      const recusada = pedido.response && pedido.response.statusCode === 401;
      return { erro: recusada ? t("Chave desligada. Gere outra no Gestão.", "Key turned off. Create another in Gestão.") : t("A nuvem não respondeu.", "The cloud didn't answer.") };
    }
    arquivos.writeString(guardado, JSON.stringify(dados));
    return dados;
  } catch (falha) {
    // Sem internet: mostra o último resumo que chegou, se ainda é de hoje.
    const hoje = new Date(Date.now() - 3 * 60 * 60 * 1000).toISOString().slice(0, 10); // Brasília
    if (arquivos.fileExists(guardado)) {
      const antigo = JSON.parse(arquivos.readString(guardado));
      if (antigo.day === hoje) {
        antigo.antigo = true;
        return antigo;
      }
    }
    return { erro: t("Sem conexão.", "No connection.") };
  }
}

// -- peças -----------------------------------------------------------------------

function texto(onde, valor, tamanho, cor, peso) {
  const linha = onde.addText(String(valor));
  linha.font = peso === "forte" ? Font.semiboldSystemFont(tamanho)
    : peso === "numero" ? Font.boldRoundedSystemFont(tamanho)
      : Font.systemFont(tamanho);
  if (cor) linha.textColor = cor;
  linha.lineLimit = 1;
  linha.minimumScaleFactor = 0.7;
  return linha;
}

function icone(onde, nome, tamanho, cor) {
  const simbolo = SFSymbol.named(nome);
  simbolo.applyFont(Font.systemFont(tamanho));
  const imagem = onde.addImage(simbolo.image);
  imagem.imageSize = new Size(tamanho, tamanho);
  if (cor) imagem.tintColor = cor;
  return imagem;
}

function fileira(onde, espaco) {
  const pilha = onde.addStack();
  pilha.layoutHorizontally();
  pilha.centerAlignContent();
  if (espaco) pilha.spacing = espaco;
  return pilha;
}

function coluna(onde, espaco) {
  const pilha = onde.addStack();
  pilha.layoutVertically();
  if (espaco) pilha.spacing = espaco;
  return pilha;
}

function plural(n, um, muitos) {
  return n + " " + (n === 1 ? um : muitos);
}

// A hora da reunião neste aparelho (as horas do Gestão são de Brasília).
function quando(dados, reuniao) {
  if (!reuniao.time) return null;
  const data = new Date(dados.day + "T" + reuniao.time + ":00-03:00");
  return isNaN(data.getTime()) ? null : data;
}

// A próxima reunião: a que ainda não começou, ou começou há menos de dez minutos.
function proximaReuniao(dados) {
  const limite = Date.now() - 10 * 60 * 1000;
  return dados.meetings.find((m) => {
    const data = quando(dados, m);
    return !data || data.getTime() >= limite;
  }) || null;
}

function resumoTarefas(dados) {
  const n = dados.tasks;
  if (n.today === 0 && n.late === 0) return t("Nada para hoje", "Nothing for today");
  if (n.late === 0) return plural(n.today, t("tarefa hoje", "task today"), t("tarefas hoje", "tasks today"));
  if (n.today === 0) return plural(n.late, t("atrasada", "overdue"), t("atrasadas", "overdue"));
  return n.today + t(" hoje · ", " today · ") + plural(n.late, t("atrasada", "overdue"), t("atrasadas", "overdue"));
}

function cabecalho(widget, dados, titulo) {
  const topo = fileira(widget);
  texto(topo, titulo, 11, COR.suave, "forte");
  topo.addSpacer();
  if (dados.script > VERSAO) texto(topo, t("script novo no Gestão", "new script in Gestão"), 10, COR.azul, "forte");
  else if (dados.antigo) texto(topo, t("sem conexão", "offline"), 10, COR.vermelho);
  else texto(topo, dados.updated, 10, COR.suave);
  widget.addSpacer(8);
}

function vazio(widget, frase) {
  const linha = fileira(widget, 6);
  icone(linha, "checkmark.circle", 14, COR.verde);
  texto(linha, frase, 13, COR.suave);
}

function linhaTarefa(widget, item, toque) {
  const linha = fileira(widget, 7);
  icone(linha, item.late ? "exclamationmark.circle.fill" : "circle", 12, item.late ? COR.vermelho : COR.suave);
  texto(linha, item.title, 13, COR.texto);
  linha.addSpacer();
  if (toque && item.id) linha.url = URL_BASE + "/c/tarefas?open=" + encodeURIComponent(item.id);
}

function blocoTarefas(widget, dados, quantas, toque) {
  const itens = dados.tasks.items.slice(0, quantas);
  if (itens.length === 0) return vazio(widget, t("Nada pendente para hoje", "Nothing pending for today"));
  itens.forEach((item, i) => {
    if (i > 0) widget.addSpacer(5);
    linhaTarefa(widget, item, toque);
  });
  const resto = dados.tasks.today + dados.tasks.late - itens.length;
  if (resto > 0) {
    widget.addSpacer(4);
    texto(widget, t("e mais ", "and more: ") + resto, 11, COR.suave);
  }
}

function linhaReuniao(widget, dados, reuniao, toque, destaque) {
  const linha = fileira(widget, 7);
  icone(linha, "calendar", 12, COR.azul);
  texto(linha, reuniao.time || t("hoje", "today"), 13, COR.azul, "forte");
  texto(linha, reuniao.title, 13, COR.texto);
  linha.addSpacer();
  // Faltando menos de uma hora, o próprio iPhone conta o tempo, sem esperar o widget atualizar.
  const data = quando(dados, reuniao);
  const falta = data ? data.getTime() - Date.now() : Infinity;
  if (destaque && falta > 0 && falta <= 60 * 60 * 1000) {
    const relogio = linha.addDate(data);
    relogio.applyRelativeStyle();
    relogio.font = Font.semiboldSystemFont(11);
    relogio.textColor = COR.vermelho;
    relogio.lineLimit = 1;
  }
  if (toque && reuniao.id) linha.url = URL_BASE + "/c/reunioes?open=" + encodeURIComponent(reuniao.id);
}

function blocoReunioes(widget, dados, quantas, toque) {
  const proxima = proximaReuniao(dados);
  const inicio = proxima ? dados.meetings.indexOf(proxima) : 0;
  const itens = dados.meetings.slice(inicio, inicio + quantas);
  if (itens.length === 0) return vazio(widget, dados.meetings.length ? t("Reuniões de hoje encerradas", "Today's meetings are over") : t("Nenhuma reunião hoje", "No meetings today"));
  itens.forEach((item, i) => {
    if (i > 0) widget.addSpacer(5);
    linhaReuniao(widget, dados, item, toque, item === proxima);
  });
}

function caixaDinheiro(onde, rotulo, valor, cor) {
  const caixa = coluna(onde, 2);
  caixa.backgroundColor = COR.cartao;
  caixa.cornerRadius = 10;
  caixa.setPadding(8, 10, 8, 10);
  texto(caixa, rotulo, 10, COR.suave, "forte");
  texto(caixa, valor, 13, cor, "forte");
  const fim = fileira(caixa);
  fim.addSpacer();
  return caixa;
}

function blocoDinheiro(widget, dados, emLinhas) {
  const d = dados.money;
  const itens = [
    [t("PAGAR HOJE", "PAY TODAY"), d.pay_today.count ? d.pay_today.text : t("nada", "nothing"), d.pay_today.count ? COR.vermelho : COR.suave],
    [t("PAGAR 7 DIAS", "PAY, 7 DAYS"), d.pay_week.count ? d.pay_week.text : t("nada", "nothing"), COR.texto],
    [t("RECEBER 7 DIAS", "RECEIVE, 7 DAYS"), d.receive_week.count ? d.receive_week.text : t("nada", "nothing"), d.receive_week.count ? COR.verde : COR.suave],
  ];
  if (emLinhas) {
    itens.forEach(([rotulo, valor, cor], i) => {
      if (i > 0) widget.addSpacer(5);
      const linha = fileira(widget);
      texto(linha, rotulo, 10, COR.suave, "forte");
      linha.addSpacer();
      texto(linha, valor, 13, cor, "forte");
    });
    return;
  }
  const linha = fileira(widget, 8);
  linha.url = URL_BASE + "/financeiro";
  for (const [rotulo, valor, cor] of itens) caixaDinheiro(linha, rotulo, valor, cor);
}

function divisor(widget) {
  widget.addSpacer(9);
  const linha = fileira(widget);
  linha.backgroundColor = COR.linha;
  linha.size = new Size(0, 1);
  linha.addSpacer();
  widget.addSpacer(9);
}

// -- tamanhos --------------------------------------------------------------------

function numeroDoDia(onde, dados, tamanho) {
  const total = dados.tasks.today + dados.tasks.late;
  const linha = fileira(onde, 6);
  linha.bottomAlignContent();
  texto(linha, total, tamanho, dados.tasks.late ? COR.vermelho : COR.texto, "numero");
  if (total === 0) icone(linha, "checkmark.circle.fill", tamanho * 0.5, COR.verde);
  texto(onde, resumoTarefas(dados), 12, COR.suave);
}

function pequeno(widget, dados) {
  if (MODO === "reunioes") {
    cabecalho(widget, dados, t("REUNIÕES", "MEETINGS"));
    blocoReunioes(widget, dados, 4, false);
    return widget.addSpacer();
  }
  if (MODO === "financeiro") {
    cabecalho(widget, dados, t("DINHEIRO", "MONEY"));
    blocoDinheiro(widget, dados, true);
    return widget.addSpacer();
  }
  if (MODO === "tarefas") {
    cabecalho(widget, dados, t("TAREFAS", "TASKS"));
    blocoTarefas(widget, dados, 4, false);
    return widget.addSpacer();
  }
  cabecalho(widget, dados, t("HOJE ", "TODAY ") + dados.label);
  numeroDoDia(widget, dados, 38);
  widget.addSpacer();
  const reuniao = proximaReuniao(dados);
  if (reuniao) linhaReuniao(widget, dados, reuniao, false, false);
  else if (dados.money.pay_today.count) {
    const linha = fileira(widget, 6);
    icone(linha, "creditcard", 12, COR.vermelho);
    texto(linha, dados.money.pay_today.text, 13, COR.vermelho, "forte");
  }
}

function medio(widget, dados) {
  if (MODO === "tarefas") {
    cabecalho(widget, dados, t("TAREFAS · ", "TASKS · ") + resumoTarefas(dados).toUpperCase());
    blocoTarefas(widget, dados, 4, true);
    return widget.addSpacer();
  }
  if (MODO === "reunioes") {
    cabecalho(widget, dados, t("REUNIÕES DE HOJE", "TODAY'S MEETINGS"));
    blocoReunioes(widget, dados, 4, true);
    return widget.addSpacer();
  }
  if (MODO === "financeiro") {
    cabecalho(widget, dados, t("DINHEIRO", "MONEY"));
    blocoDinheiro(widget, dados, false);
    return widget.addSpacer();
  }
  cabecalho(widget, dados, t("HOJE ", "TODAY ") + dados.label);
  const corpo = widget.addStack();
  corpo.layoutHorizontally();
  corpo.topAlignContent();
  const esquerda = coluna(corpo);
  esquerda.size = new Size(92, 0);
  numeroDoDia(esquerda, dados, 40);
  corpo.addSpacer(12);
  const direita = coluna(corpo);
  blocoTarefas(direita, dados, 2, true);
  direita.addSpacer(7);
  blocoReunioes(direita, dados, 1, true);
  widget.addSpacer();
}

function grande(widget, dados) {
  if (MODO === "tarefas") {
    cabecalho(widget, dados, t("TAREFAS · ", "TASKS · ") + resumoTarefas(dados).toUpperCase());
    blocoTarefas(widget, dados, 8, true);
    return widget.addSpacer();
  }
  if (MODO === "reunioes") {
    cabecalho(widget, dados, t("REUNIÕES DE HOJE", "TODAY'S MEETINGS"));
    blocoReunioes(widget, dados, 10, true);
    return widget.addSpacer();
  }
  if (MODO === "financeiro") {
    cabecalho(widget, dados, t("DINHEIRO", "MONEY"));
    blocoDinheiro(widget, dados, true);
    return widget.addSpacer();
  }
  cabecalho(widget, dados, t("HOJE ", "TODAY ") + dados.label + " · " + resumoTarefas(dados).toUpperCase());
  blocoTarefas(widget, dados, 5, true);
  divisor(widget);
  blocoReunioes(widget, dados, 3, true);
  widget.addSpacer();
  blocoDinheiro(widget, dados, false);
}

function bloqueio(widget, dados, tamanho) {
  const reuniao = proximaReuniao(dados);
  const total = dados.tasks.today + dados.tasks.late;
  if (tamanho === "accessoryInline") {
    const partes = [plural(total, t("tarefa", "task"), t("tarefas", "tasks"))];
    if (reuniao) partes.push((reuniao.time ? reuniao.time + " " : "") + reuniao.title);
    return texto(widget, partes.join(" · "), 12);
  }
  if (tamanho === "accessoryCircular") {
    const centro = coluna(widget);
    centro.centerAlignContent();
    const numero = texto(centro, total, 22, null, "numero");
    numero.centerAlignText();
    const rotulo = texto(centro, dados.tasks.late ? t("atras.", "overdue") : t("hoje", "today"), 9);
    rotulo.centerAlignText();
    return null;
  }
  texto(widget, resumoTarefas(dados), 13, null, "forte");
  if (reuniao) texto(widget, (reuniao.time ? reuniao.time + " " : "") + reuniao.title, 12);
  if (dados.money.pay_today.count) texto(widget, t("Pagar ", "Pay ") + dados.money.pay_today.text, 12);
  return null;
}

// O iPhone decide a hora exata; isto diz a partir de quando vale atualizar:
// a cada 15 minutos, ou antes, logo que a próxima reunião começa.
function proximaAtualizacao(dados) {
  let espera = 15 * 60 * 1000;
  const reuniao = dados.meetings ? proximaReuniao(dados) : null;
  const data = reuniao ? quando(dados, reuniao) : null;
  if (data) {
    const ate = data.getTime() - Date.now() + 60 * 1000;
    if (ate > 0 && ate < espera) espera = ate;
  }
  return new Date(Date.now() + espera);
}

async function montar(tamanho) {
  const dados = await carregar();
  const widget = new ListWidget();
  const naTelaDeBloqueio = tamanho.startsWith("accessory");
  if (!naTelaDeBloqueio) {
    widget.backgroundColor = COR.fundo;
    widget.setPadding(14, 15, 14, 15);
  }
  widget.url = URL_BASE + "/";
  if (dados.erro) {
    texto(widget, "Tzolkin Gestão", 12, naTelaDeBloqueio ? null : COR.suave, "forte");
    widget.addSpacer(6);
    const aviso = texto(widget, dados.erro, 13, naTelaDeBloqueio ? null : COR.vermelho);
    aviso.lineLimit = 3;
    widget.refreshAfterDate = new Date(Date.now() + 15 * 60 * 1000);
    return widget;
  }
  widget.refreshAfterDate = proximaAtualizacao(dados);
  if (naTelaDeBloqueio) bloqueio(widget, dados, tamanho);
  else if (tamanho === "small") pequeno(widget, dados);
  else if (tamanho === "medium") medio(widget, dados);
  else grande(widget, dados);
  return widget;
}

if (config.runsInWidget || config.runsInAccessoryWidget) {
  Script.setWidget(await montar(config.widgetFamily || "medium"));
} else {
  // Aberto dentro do Scriptable: escolhe um tamanho para ver como fica.
  const pergunta = new Alert();
  pergunta.title = "Tzolkin Gestão";
  pergunta.message = t("Qual tamanho você quer ver?", "Which size do you want to see?");
  for (const nome of [t("Pequeno", "Small"), t("Médio", "Medium"), t("Grande", "Large")]) pergunta.addAction(nome);
  pergunta.addCancelAction(t("Fechar", "Close"));
  const escolha = await pergunta.presentSheet();
  if (escolha === 0) await (await montar("small")).presentSmall();
  if (escolha === 1) await (await montar("medium")).presentMedium();
  if (escolha === 2) await (await montar("large")).presentLarge();
}
Script.complete();
