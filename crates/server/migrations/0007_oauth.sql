-- Login OAuth do conector (o Claude). Um cliente só, criado pelo comando
-- `gestao-server cliente-oauth`; sem registro dinâmico. Cada aprovação vira um
-- conector em `devices`, revogável na lista de aparelhos como qualquer outro.
-- O banco guarda só o SHA-256 de segredos, códigos e tokens.

CREATE TABLE oauth_clients (
    client_id VARCHAR(64) NOT NULL PRIMARY KEY,
    secret_hash CHAR(64) NOT NULL,
    name VARCHAR(100) NOT NULL,
    -- Endereços de retorno aceitos, separados por espaço; comparação exata.
    redirect_uris TEXT NOT NULL,
    created_at DATETIME(6) NOT NULL,
    revoked_at DATETIME(6) NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- Código de autorização: vale cinco minutos e uma vez só.
CREATE TABLE oauth_codes (
    code_hash CHAR(64) NOT NULL PRIMARY KEY,
    client_id VARCHAR(64) NOT NULL,
    redirect_uri VARCHAR(500) NOT NULL,
    -- PKCE S256: o SHA-256 do verificador, em base64url.
    challenge VARCHAR(128) NOT NULL,
    scope VARCHAR(16) NOT NULL,
    -- O aparelho pareado que aprovou.
    approved_by CHAR(36) NOT NULL,
    created_at DATETIME(6) NOT NULL,
    expires_at DATETIME(6) NOT NULL,
    used_at DATETIME(6) NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- O conector que nasce do OAuth: token de acesso que vence (expires_at) e token
-- de renovação que troca a cada uso. Aparelhos comuns deixam tudo NULL.
ALTER TABLE devices
    ADD COLUMN client_id VARCHAR(64) NULL,
    ADD COLUMN expires_at DATETIME(6) NULL,
    ADD COLUMN refresh_hash CHAR(64) NULL,
    ADD COLUMN refresh_expires_at DATETIME(6) NULL,
    ADD UNIQUE KEY uq_devices_refresh (refresh_hash);
