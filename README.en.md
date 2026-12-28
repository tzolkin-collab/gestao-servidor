# Tzolkin Gestão — Rust core

[Português](README.md)

The cloud server for Tzolkin Gestão. It keeps the data your devices share (PC, website, phone) in
MySQL and syncs with the local app, which keeps working offline.

The phone screens, notifications and widget are in English and Portuguese. They follow the
device's language, and you can switch in the menu. The code, its comments and the server's logs are in Portuguese.

## Install

You need a Linux server with 2 GB of memory, [Docker](https://docs.docker.com/engine/install/)
and a domain (a subdomain works) pointing to it.

1. In the PC app, open **Integrations** and go to the setup screen, then **Your cloud server**.
   Type the domain and copy the command.
2. Paste the command on the server, over SSH. It looks like this:

   ```sh
   git clone https://github.com/tzolkin-collab/gestao-servidor.git && cd gestao-servidor && IDIOMA=en ./instalar.sh gestao.yoursite.com <PC code>
   ```

3. Go back to the app and press **Test and connect**.

`instalar.sh` starts MySQL, the server and Caddy, which takes care of https. The passwords are
created on the server, in this folder's `.env` file: keep a copy of it. `IDIOMA=en` makes the
installer speak English and is remembered for next time.

| To | Run in this folder |
|---|---|
| Update | `git pull && ./instalar.sh` |
| Connect another PC | `./instalar.sh gestao.yoursite.com <the other PC's code>` |
| Back up the database | `./copia.sh` |
| See what is going on | `docker compose logs --tail 40` |
| Turn off | `docker compose down` (the data stays) |

**Already using Easypanel, Coolify or another panel?** Create a service from the `Dockerfile` and a
MySQL 8, and fill in the variables in [Deploy by hand](#deploy-by-hand).

## Routes

| Route | What it does |
|---|---|
| `GET /health` | State of the server and database, and whether the PC is on the tunnel (no sign-in) |
| `GET /api/v1/me` | The token's device |
| `POST /api/v1/sync/push` | Receives a device's change log; the newest `updated_at` wins |
| `GET /api/v1/sync/pull?since=<seq>` | Changes from other devices after `seq` |
| `GET /api/v1/c/{slug}` and `/api/v1/c/{slug}/{id}` | Reads the collections, in the app's own format |
| `POST /api/v1/pair/start` | Creates a pairing code (8 letters, 10 minutes, single use) |
| `POST /api/v1/pair/claim` | No sign-in: trades the code for a new device's token and sets the session cookie |
| `POST /api/v1/session`, `POST /api/v1/session/end` | Trades the token for the pages' session cookie; deletes the cookie |
| `GET /api/v1/devices`, `POST /api/v1/devices/{id}/revoke` | Connected devices and disconnecting them |
| `GET /api/v1/pc/status` | Whether the PC is on the tunnel |
| `GET /api/v1/relay/next`, `POST /api/v1/relay/part/{id}` | PC only: fetches the devices' requests and returns the answers in parts |
| `/_m/...` | The cloud website (`web/`, folder `WEB_DIR`): sign-in and the reduced mode |
| any other path | The PC app, delivered through the tunnel to the paired device |

All of them, except `/health`, `pair/claim` and the website, need the device's token: in the `Authorization: Bearer <token>` header or in the session cookie.

## The PC app on your phone

The PC accepts no connections from outside. It keeps asking the cloud whether there are requests (`relay/next`), runs each one in its own app and returns the answer (`relay/part`). To the paired device, the cloud is the PC app: same screens, same API, same address. Nothing that goes through the tunnel is stored.

Without a paired device, or with the PC off, pages fall back to the cloud website: the pairing screen and a reduced mode (AI, tasks, finance and projects, read from the cloud database). `tools/dev-server.mjs` plays the cloud's part so you can test all this without MySQL.

## Run it for development

```sh
DATABASE_URL=mysql://user:password@host:3306/gestao cargo run -p gestao-server
cargo run -p gestao-server -- token "Office PC"   # creates a token
```

The database and tables are created at startup if they are missing.

## Deploy by hand

The `Dockerfile` builds the server. It needs a MySQL 8 and these variables:

| Variable | What for |
|---|---|
| `DATABASE_URL` | the database |
| `PORT` | default 8080 |
| `PUBLIC_URL` | your server's `https://` address. **Required outside your own machine**: it is what the connector's sign-in announces |
| `CORS_ORIGINS` | the sites allowed to call the API; usually the same address |
| `WEB_DIR` | the `web/` folder, if it isn't next to the program |
| `DEVICES` | devices created at startup |
| `SECRET_KEY` | 64 hex characters (`openssl rand -hex 32`). Encrypts the AI key stored on the server; without it the phone's AI doesn't answer with the PC off. If it changes, you have to add the AI key again |

`DEVICES` creates devices at startup without the token going through the server:
`name=<sha256 of the token>;other=<sha256>`. The token is created on the device (in the local
app, `python -m gestao.sync token`), which shows only the SHA-256.

`gestao-server conector <name> [gravacao]` creates a connector token: it only reaches
`POST /api/mcp` in the PC app, through the tunnel, and is refused on the cloud's routes. `gravacao` allows writing.

Claude signs in through OAuth (`src/oauth.rs`). `gestao-server cliente-oauth Claude` creates
the client, with Claude's return addresses, and shows the client ID and secret once.
`PUBLIC_URL` (default `http://localhost:8080`) is the address discovery announces. The test of
the whole flow runs when `TEST_DATABASE_URL` points to a test MySQL; CI starts one.

## Licence

[AGPL-3.0](LICENSE), with the terms in [NOTICE](NOTICE). The local app is in the [gestao](https://github.com/tzolkin-collab/gestao) repository. Security issue: [SECURITY.md](SECURITY.md); please don't open a public issue.
