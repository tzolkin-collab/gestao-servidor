-- A skill da própria pessoa na Alexa (alexa.rs): ligar o PC por voz e pelo celular,
-- sem skill de terceiros. Uma linha só.
CREATE TABLE alexa_skill (
    id TINYINT NOT NULL PRIMARY KEY,
    -- SHA-256 da chave que a função Lambda manda; a chave só aparece ao ser criada.
    key_hash CHAR(64) NOT NULL,
    -- Alexa Client ID e Secret da skill (página Permissions); o secret vai cifrado.
    client_id VARCHAR(200) NOT NULL,
    client_secret VARBINARY(1024) NOT NULL,
    -- Chega quando a pessoa ativa a skill no app da Alexa. Cifrado.
    refresh_token VARBINARY(6000) NULL,
    mac VARCHAR(17) NOT NULL,
    -- O nome que se diz à Alexa.
    name VARCHAR(60) NOT NULL,
    updated_by CHAR(36) NOT NULL,
    updated_at DATETIME(6) NOT NULL,
    linked_at DATETIME(6) NULL,
    asked_at DATETIME(6) NULL,
    asked_by VARCHAR(100) NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
