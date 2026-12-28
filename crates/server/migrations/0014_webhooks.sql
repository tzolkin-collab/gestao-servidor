-- Webhooks de entrada (hooks.rs). O PC diz quais endereços valem, só pelo resumo
-- (SHA-256) do token; o que chega espera aqui até ele buscar e confirmar.
CREATE TABLE hook_keys (
    hash CHAR(64) NOT NULL PRIMARY KEY,
    created_at DATETIME(6) NOT NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

CREATE TABLE hook_events (
    id BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY,
    hash CHAR(64) NOT NULL,
    content_type VARCHAR(200) NOT NULL,
    body MEDIUMTEXT NOT NULL,
    received_at DATETIME(6) NOT NULL,
    KEY hook_events_hash (hash)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
