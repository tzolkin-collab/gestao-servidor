-- Avisos no celular (Web Push): push.rs.

-- A chave do servidor (VAPID), criada na primeira vez. O navegador se inscreve
-- com a parte pública e só aceita avisos assinados por ela: trocar a chave
-- invalida todas as inscrições. Uma linha só.
CREATE TABLE push_keys (
    id TINYINT NOT NULL PRIMARY KEY,
    private_key VARBINARY(32) NOT NULL,
    created_at DATETIME(6) NOT NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- Cada navegador que aceitou receber avisos.
CREATE TABLE push_subscriptions (
    id CHAR(36) NOT NULL PRIMARY KEY,
    device_id CHAR(36) NOT NULL,
    -- O endereço do serviço de push (Apple, Google, Mozilla) para este navegador.
    endpoint TEXT NOT NULL,
    endpoint_hash CHAR(64) NOT NULL,
    p256dh VARCHAR(120) NOT NULL,
    auth VARCHAR(40) NOT NULL,
    created_at DATETIME(6) NOT NULL,
    last_ok_at DATETIME(6) NULL,
    failures INT NOT NULL DEFAULT 0,
    UNIQUE KEY ix_push_endpoint (endpoint_hash),
    KEY ix_push_device (device_id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- O que já foi avisado ("resumo:2026-12-17", "reuniao:<id>:<dia> <hora>"), para
-- nenhum aviso sair duas vezes, nem depois de um reinício.
CREATE TABLE push_sent (
    what VARCHAR(160) NOT NULL PRIMARY KEY,
    sent_at DATETIME(6) NOT NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
