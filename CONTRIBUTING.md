# Como contribuir

Uma mudança por pull request, com teste. Antes de enviar:

```
cargo fmt --all --check
cargo clippy --all-targets -- -D warnings
cargo test
```

O teste do fluxo inteiro do OAuth só roda com `TEST_DATABASE_URL` apontando para um MySQL de teste; o CI sobe um. Nunca use dados reais em testes. Sua contribuição entra sob a AGPL-3.0.
