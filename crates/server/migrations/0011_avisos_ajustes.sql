-- O que o dono escolheu receber e quando (push.rs). Uma linha só; sem linha,
-- valem os padrões do código.
CREATE TABLE push_settings (
    id TINYINT NOT NULL PRIMARY KEY,
    digest BOOLEAN NOT NULL,
    digest_hour TINYINT UNSIGNED NOT NULL,
    meetings BOOLEAN NOT NULL,
    meeting_lead SMALLINT UNSIGNED NOT NULL,
    evening BOOLEAN NOT NULL,
    evening_hour TINYINT UNSIGNED NOT NULL,
    ai BOOLEAN NOT NULL,
    updated_at DATETIME(6) NOT NULL
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
