-- Conector: um token que só fala com o MCP do app do PC, pelo túnel (o Claude,
-- pelo conector personalizado). Não sincroniza, não pareia, não lê as coleções.
-- kind: 'aparelho' (todos os que já existem) ou 'conector'.
-- scope: só vale para conector: 'leitura' ou 'gravacao'. A gravação ainda depende
-- da chave do PC (GESTAO_CONNECTOR_WRITE).
ALTER TABLE devices
    ADD COLUMN kind VARCHAR(16) NOT NULL DEFAULT 'aparelho',
    ADD COLUMN scope VARCHAR(16) NULL;
