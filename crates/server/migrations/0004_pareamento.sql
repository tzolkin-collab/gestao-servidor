-- Código de pareamento: um aparelho já logado pede, outro troca por um token.
-- Guarda só o SHA-256 do código; vale uma vez e por pouco tempo.

CREATE TABLE pairings (
    code_hash CHAR(64) NOT NULL PRIMARY KEY,
    created_by CHAR(36) NOT NULL,
    created_at DATETIME(6) NOT NULL,
    expires_at DATETIME(6) NOT NULL,
    claimed_at DATETIME(6) NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
