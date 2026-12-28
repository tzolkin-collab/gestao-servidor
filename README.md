# Tzolkin Gestão — núcleo em Rust

[English](README.en.md)

Servidor em nuvem do Tzolkin Gestão. Guarda os dados compartilhados entre os
aparelhos (PC, site, celular) num MySQL e faz a sincronização com o app local,
que continua funcionando sem internet.

## Instalar

Você precisa de um servidor Linux com 2 GB de memória, [Docker](https://docs.docker.com/engine/install/)
e um domínio (pode ser um subdomínio) apontando para ele.

1. No app do PC, abra **Integrações › Ver o que falta configurar › Seu servidor na nuvem**,
   escreva o domínio e copie o comando.
2. Cole o comando no servidor, por SSH. Ele é assim:

   ```sh
   git clone https://github.com/tzolkin-collab/gestao-servidor.git && cd gestao-servidor && ./instalar.sh gestao.seusite.com <código do PC>
   ```

3. Volte ao app e toque em **Testar e ligar**.

O `instalar.sh` sobe o MySQL, o servidor e o Caddy, que cuida do https. As senhas nascem no
servidor, no arquivo `.env` desta pasta: guarde uma cópia dele.

| Para | Rode nesta pasta |
|---|---|
| Atualizar | `git pull && ./instalar.sh` |
| Ligar outro PC | `./instalar.sh gestao.seusite.com <código do outro PC>` |
| Copiar o banco | `./copia.sh` |
| Ver o que está acontecendo | `docker compose logs --tail 40` |
| Desligar | `docker compose down` (os dados ficam) |

**Já usa Easypanel, Coolify ou outro painel?** Crie um serviço a partir do `Dockerfile` e um
MySQL 8, e preencha as variáveis de [Pôr no ar à mão](#pôr-no-ar-à-mão).

## Rotas

| Rota | O que faz |
|---|---|
| `GET /health` | Estado do servidor e do banco, e se o PC está ligado ao túnel (sem login) |
| `GET /api/v1/me` | O aparelho do token |
| `POST /api/v1/sync/push` | Recebe o log de mudanças de um aparelho; vence o `updated_at` mais novo |
| `GET /api/v1/sync/pull?since=<seq>` | Mudanças de outros aparelhos depois de `seq` |
| `GET /api/v1/c/{slug}` e `/api/v1/c/{slug}/{id}` | Leitura das coleções, no mesmo formato do app |
| `POST /api/v1/pair/start` | Gera um código de pareamento (8 letras, 10 minutos, uso único) |
| `POST /api/v1/pair/claim` | Sem login: troca o código pelo token de um aparelho novo e grava o cookie de sessão |
| `POST /api/v1/session`, `POST /api/v1/session/end` | Troca o token pelo cookie de sessão das páginas; apaga o cookie |
| `GET /api/v1/devices`, `POST /api/v1/devices/{id}/revoke` | Aparelhos conectados e desconexão |
| `GET /api/v1/pc/status` | Se o PC está ligado ao túnel |
| `GET /api/v1/relay/next`, `POST /api/v1/relay/part/{id}` | Só o PC: busca os pedidos dos aparelhos e devolve as respostas em partes |
| `/_m/...` | O site da nuvem (`web/`, pasta `WEB_DIR`): a entrada e o modo reduzido |
| qualquer outro caminho | O app do PC, entregue pelo túnel ao aparelho pareado |

Todas, menos `/health`, `pair/claim` e o site, pedem o token do aparelho: no cabeçalho `Authorization: Bearer <token>` ou no cookie de sessão.

## O app do PC no celular

O PC não aceita conexões de fora. Ele fica perguntando à nuvem se há pedidos (`relay/next`), faz cada um no próprio app e devolve a resposta (`relay/part`). Para o aparelho pareado, a nuvem é o app do PC: mesmas telas, mesma API, no mesmo endereço. Nada do que passa pelo túnel é gravado.

Sem aparelho pareado, ou com o PC desligado, as páginas caem no site da nuvem: a tela de parear e um modo reduzido (tarefas, financeiro e projetos, lidos do banco da nuvem). `tools/dev-server.mjs` faz o papel da nuvem para testar tudo isso sem MySQL.

## Rodar para programar

```sh
DATABASE_URL=mysql://usuario:senha@host:3306/gestao cargo run -p gestao-server
cargo run -p gestao-server -- token "PC do escritório"   # cria um token
```

O banco e as tabelas são criados ao subir, se faltarem.

## Pôr no ar à mão

O `Dockerfile` compila o servidor. Ele precisa de um MySQL 8 e destas variáveis:

| Variável | Para quê |
|---|---|
| `DATABASE_URL` | o banco |
| `PORT` | padrão 8080 |
| `PUBLIC_URL` | o endereço `https://` do seu servidor. **Obrigatória fora da sua máquina**: é o que o login do conector anuncia |
| `CORS_ORIGINS` | os sites que podem chamar a API; o normal é o mesmo endereço |
| `WEB_DIR` | a pasta `web/`, se não estiver ao lado do programa |
| `DEVICES` | aparelhos criados ao subir |
| `SECRET_KEY` | 64 letras e números (`openssl rand -hex 32`). Cifra a chave de IA guardada no servidor; sem ela a IA do celular não responde com o PC desligado. Se mudar, é preciso cadastrar a chave de IA de novo |

`DEVICES` cria aparelhos ao subir, sem o token passar pelo servidor:
`nome=<sha256 do token>;outro=<sha256>`. O token nasce no aparelho (no app
local, `python -m gestao.sync token`), que mostra só o SHA-256.

`gestao-server conector <nome> [gravacao]` cria um token de conector: ele só chega a
`POST /api/mcp` no app do PC, pelo túnel, e é recusado nas rotas da nuvem.

O Claude entra pelo OAuth (`src/oauth.rs`). `gestao-server cliente-oauth Claude` cria
o cliente, com os retornos do Claude, e mostra o client ID e o secret uma vez.
`PUBLIC_URL` (padrão `http://localhost:8080`) é o endereço que a descoberta
anuncia. O teste do fluxo inteiro roda quando `TEST_DATABASE_URL` aponta para um MySQL
de teste; no CI ele sobe junto.

## Licença

[AGPL-3.0](LICENSE), com os termos de [NOTICE](NOTICE). O app local fica no repositório [gestao](https://github.com/tzolkin-collab/gestao). Falha de segurança: [SECURITY.md](SECURITY.md).
