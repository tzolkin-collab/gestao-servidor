# Como contribuir

Uma mudança por pull request, com teste. Antes de enviar:

```
cargo fmt --all --check
cargo clippy --all-targets -- -D warnings
cargo test
```

O teste do fluxo inteiro do OAuth só roda com `TEST_DATABASE_URL` apontando para um MySQL de teste; o CI sobe um. Nunca use dados reais em testes. Sua contribuição entra sob a AGPL-3.0.

## Idiomas

O português é a fonte. O inglês do site do celular fica em `web/en.js`, com o texto em português como chave: texto novo na tela entra com `t("...")` e ganha a linha dele lá. Os avisos ficam em `web/aviso-idioma.js`; se mudar uma frase em `push.rs`, mude a dela também. `node --test tests/*.test.mjs` acusa texto sem tradução.

English speakers are welcome: open the pull request in English.
