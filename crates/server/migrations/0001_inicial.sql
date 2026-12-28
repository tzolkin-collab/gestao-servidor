-- Tabelas espelhadas dos modelos do app (src/gestao/models). Sem chaves
-- estrangeiras de propósito: na sincronização uma tarefa pode chegar antes do
-- projeto dela. Datas e horas ficam em UTC.

CREATE TABLE projects (
    id CHAR(36) NOT NULL PRIMARY KEY,
    created_at DATETIME(6) NOT NULL,
    updated_at DATETIME(6) NOT NULL,
    deleted_at DATETIME(6) NULL,
    name VARCHAR(255) NOT NULL DEFAULT '',
    client VARCHAR(255) NOT NULL DEFAULT '',
    status VARCHAR(255) NOT NULL DEFAULT 'ativo',
    contract_value_cents BIGINT NOT NULL DEFAULT 0,
    started_on DATE NULL,
    notes MEDIUMTEXT NOT NULL,
    color VARCHAR(255) NULL,
    icon TEXT NULL,
    tags JSON NULL,
    folder TEXT NULL,
    folders JSON NULL,
    KEY ix_projects_updated (updated_at)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

CREATE TABLE tasks (
    id CHAR(36) NOT NULL PRIMARY KEY,
    created_at DATETIME(6) NOT NULL,
    updated_at DATETIME(6) NOT NULL,
    deleted_at DATETIME(6) NULL,
    title VARCHAR(255) NOT NULL DEFAULT '',
    status VARCHAR(255) NOT NULL DEFAULT 'a_fazer',
    priority VARCHAR(255) NULL,
    assignee VARCHAR(255) NULL,
    due_on DATE NULL,
    project_id CHAR(36) NULL,
    icon TEXT NULL,
    tags JSON NULL,
    notes MEDIUMTEXT NOT NULL,
    KEY ix_tasks_due (due_on),
    KEY ix_tasks_project (project_id),
    KEY ix_tasks_updated (updated_at)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

CREATE TABLE transactions (
    id CHAR(36) NOT NULL PRIMARY KEY,
    created_at DATETIME(6) NOT NULL,
    updated_at DATETIME(6) NOT NULL,
    deleted_at DATETIME(6) NULL,
    description VARCHAR(255) NOT NULL DEFAULT '',
    kind VARCHAR(255) NOT NULL DEFAULT 'receita',
    status VARCHAR(255) NOT NULL DEFAULT 'pendente',
    amount_cents BIGINT NOT NULL DEFAULT 0,
    due_on DATE NULL,
    category VARCHAR(255) NULL,
    project_id CHAR(36) NULL,
    tags JSON NULL,
    notes MEDIUMTEXT NOT NULL,
    recurrence VARCHAR(255) NULL,
    series_id CHAR(36) NULL,
    source VARCHAR(255) NOT NULL DEFAULT 'manual',
    external_id VARCHAR(255) NULL,
    UNIQUE KEY uq_transactions_external (external_id),
    KEY ix_transactions_due (due_on),
    KEY ix_transactions_series (series_id),
    KEY ix_transactions_project (project_id),
    KEY ix_transactions_updated (updated_at)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

CREATE TABLE goals (
    id CHAR(36) NOT NULL PRIMARY KEY,
    created_at DATETIME(6) NOT NULL,
    updated_at DATETIME(6) NOT NULL,
    deleted_at DATETIME(6) NULL,
    name VARCHAR(255) NOT NULL DEFAULT '',
    area VARCHAR(255) NULL,
    status VARCHAR(255) NULL,
    progress INT NULL,
    target_on DATE NULL,
    icon TEXT NULL,
    amount_cents BIGINT NOT NULL DEFAULT 0,
    notes MEDIUMTEXT NOT NULL,
    kind VARCHAR(255) NOT NULL DEFAULT 'vida',
    category VARCHAR(255) NULL,
    KEY ix_goals_updated (updated_at)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

CREATE TABLE contacts (
    id CHAR(36) NOT NULL PRIMARY KEY,
    created_at DATETIME(6) NOT NULL,
    updated_at DATETIME(6) NOT NULL,
    deleted_at DATETIME(6) NULL,
    name VARCHAR(255) NOT NULL DEFAULT '',
    role VARCHAR(255) NOT NULL DEFAULT '',
    company VARCHAR(255) NOT NULL DEFAULT '',
    email VARCHAR(255) NOT NULL DEFAULT '',
    phone VARCHAR(255) NOT NULL DEFAULT '',
    icon TEXT NULL,
    project_id CHAR(36) NULL,
    tags JSON NULL,
    notes MEDIUMTEXT NOT NULL,
    source VARCHAR(255) NOT NULL DEFAULT 'manual',
    external_id VARCHAR(255) NULL,
    UNIQUE KEY uq_contacts_external (external_id),
    KEY ix_contacts_project (project_id),
    KEY ix_contacts_updated (updated_at)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

CREATE TABLE meetings (
    id CHAR(36) NOT NULL PRIMARY KEY,
    created_at DATETIME(6) NOT NULL,
    updated_at DATETIME(6) NOT NULL,
    deleted_at DATETIME(6) NULL,
    title VARCHAR(255) NOT NULL DEFAULT '',
    day DATE NULL,
    time VARCHAR(5) NOT NULL DEFAULT '',
    status VARCHAR(255) NOT NULL DEFAULT 'agendada',
    project_id CHAR(36) NULL,
    attendees TEXT NOT NULL,
    link TEXT NOT NULL,
    notes_url TEXT NOT NULL,
    icon TEXT NULL,
    tags JSON NULL,
    notes MEDIUMTEXT NOT NULL,
    source VARCHAR(255) NOT NULL DEFAULT 'manual',
    external_id VARCHAR(255) NULL,
    UNIQUE KEY uq_meetings_external (external_id),
    KEY ix_meetings_day (day),
    KEY ix_meetings_project (project_id),
    KEY ix_meetings_updated (updated_at)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- Aparelhos que podem falar com a API. O token só existe na tela que o criou;
-- aqui fica o hash.
CREATE TABLE devices (
    id CHAR(36) NOT NULL PRIMARY KEY,
    name VARCHAR(255) NOT NULL,
    token_hash CHAR(64) NOT NULL,
    created_at DATETIME(6) NOT NULL,
    last_seen_at DATETIME(6) NULL,
    revoked_at DATETIME(6) NULL,
    UNIQUE KEY uq_devices_token (token_hash)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;

-- O feed que os aparelhos leem: cada mudança aceita, em ordem. Um aparelho
-- pede tudo depois do último seq que viu e recebe só o que veio de outros.
CREATE TABLE changes (
    seq BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY,
    entity VARCHAR(40) NOT NULL,
    entity_id CHAR(36) NOT NULL,
    op VARCHAR(10) NOT NULL,
    payload JSON NOT NULL,
    device_id CHAR(36) NULL,
    created_at DATETIME(6) NOT NULL,
    KEY ix_changes_entity (entity, entity_id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_ci;
