-- Chat "Gestão com Gemini" na nuvem (docs/agentes-gemini-e-nuvem.md no app).

-- A chave da API do Gemini, que o PC manda quando ela está paga. Fica cifrada
-- com SECRET_KEY, que mora só nas variáveis do servidor: quem lê o banco não lê
-- a chave. Uma linha só ("gemini").
CREATE TABLE ai_keys (
    provider VARCHAR(32) NOT NULL PRIMARY KEY,
    -- nonce (12 bytes) + texto cifrado com a etiqueta do ChaCha20-Poly1305.
    sealed VARBINARY(512) NOT NULL,
    -- Os 4 últimos caracteres, para a tela dizer qual chave está lá.
    ending VARCHAR(8) NOT NULL,
    model VARCHAR(100) NOT NULL,
    updated_by CHAR(36) NOT NULL,
    updated_at DATETIME(6) NOT NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- Conversas da nuvem: continuam com o PC desligado.
CREATE TABLE ai_chats (
    id CHAR(36) NOT NULL PRIMARY KEY,
    title VARCHAR(200) NOT NULL,
    created_by CHAR(36) NOT NULL,
    created_at DATETIME(6) NOT NULL,
    updated_at DATETIME(6) NOT NULL,
    KEY ix_ai_chats_updated (updated_at)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- Cada mensagem da conversa. `contents` guarda o turno inteiro no formato do
-- Gemini (a pergunta; ou as chamadas de ferramenta, as respostas delas e o texto
-- final), para a próxima pergunta levar o histórico como o modelo espera.
-- `text` é o que a tela mostra.
CREATE TABLE ai_messages (
    id BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY,
    chat_id CHAR(36) NOT NULL,
    -- "user" ou "model", como o Gemini chama.
    role VARCHAR(8) NOT NULL,
    text MEDIUMTEXT NOT NULL,
    contents JSON NOT NULL,
    model VARCHAR(100) NULL,
    tokens_in INT NOT NULL DEFAULT 0,
    tokens_out INT NOT NULL DEFAULT 0,
    created_at DATETIME(6) NOT NULL,
    KEY ix_ai_messages_chat (chat_id, id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
